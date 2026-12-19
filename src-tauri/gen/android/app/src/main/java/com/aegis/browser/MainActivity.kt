// Design notes: src-tauri/DESIGN-NOTES.md § gen/android/app/src/main/java/com/aegis/browser/MainActivity.kt
package com.aegis.browser

import android.Manifest
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.PermissionRequest
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.io.ByteArrayInputStream
import java.util.concurrent.ConcurrentHashMap
import org.json.JSONObject

class MainActivity : TauriActivity(), GestureContainer.GestureHost {
  internal var contentWebView: WebView? = null

  @Volatile private var chromeWebView: WebView? = null

  internal val tabWebViews = HashMap<Int, WebView>()
  private val downloads = ContentDownloads(this)
  private val chromeClients = HashMap<Int, WebChromeClient>()
  private val popupTemps = HashSet<WebView>()
  internal val tabZoom = ConcurrentHashMap<Int, Int>()
  internal val privateTabs = HashSet<Int>()
  internal var activeTabId = -1
  internal val pageUrls = java.util.concurrent.ConcurrentHashMap<Int, String>()
  private val sessionBlocked = java.util.concurrent.atomic.AtomicInteger(0)
  private val pageBlocked = java.util.concurrent.ConcurrentHashMap<Int, Int>()
  internal var gestureContainer: GestureContainer? = null

  internal var hasPage = false
  internal var overlayHidden = false

  @Volatile internal var backInterceptActive = false

  @Volatile private var statusTop = 0
  @Volatile private var navBottom = 0
  @Volatile private var sideLeft = 0
  @Volatile private var sideRight = 0

  private var topChromePx = 0
  private var bottomBarPx = 0

  @Volatile internal var bottomBarHidden = false
  @Volatile internal var fullscreen = false

  @Volatile internal var currentFindQuery = ""

  internal val pendingPermissions = HashMap<Int, PendingPermission>()
  private var nextPermissionId = 1

  internal class PendingPermission(
    val tab: Int,
    val origin: String,
    val permission: String,
    val answer: (allow: Boolean) -> Unit,
  )

  private val pushLock = Any()
  private val pendingNavJs = LinkedHashMap<Int, String>()
  private val pendingBlockedJs = LinkedHashMap<Int, String>()
  private var flushQueued = false
  private val pushHandler = Handler(Looper.getMainLooper())

  internal fun updateContentVisibility() {
    contentWebView?.visibility = if (hasPage && !overlayHidden) View.VISIBLE else View.GONE
  }

  internal fun applyContentMargins() {
    val gc = gestureContainer ?: return
    (gc.layoutParams as? FrameLayout.LayoutParams)?.let { p ->
      p.topMargin = (if (fullscreen) 0 else topChromePx) + statusTop
      p.bottomMargin = (if (fullscreen || bottomBarHidden) 0 else bottomBarPx) + navBottom
      p.leftMargin = if (fullscreen) 0 else sideLeft
      p.rightMargin = if (fullscreen) 0 else sideRight
      gc.layoutParams = p
    }
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    try {
      NativeSyncKeystore.provideClass(AegisKeystore::class.java)
    } catch (t: Throwable) {
      Log.w("AegisSync", "could not provide the Keystore class to native", t)
    }
    AegisPublicDownloads.attach(this)
    try {
      NativeDataExport.provideClass(AegisPublicDownloads::class.java)
    } catch (t: Throwable) {
      Log.w("AegisExport", "could not provide the export class to native", t)
    }
    super.onCreate(savedInstanceState)
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
      window.attributes = window.attributes.apply {
        layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
      }
    } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
      window.attributes = window.attributes.apply {
        layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
      }
    }
    downloads.registerDownloadReceiver()
    installBackCallback()
  }

  override fun onPause() {
    super.onPause()
    for (wv in tabWebViews.values) wv.onPause()
    for (wv in popupTemps) wv.onPause()
    chromeWebView?.pauseTimers()
  }

  override fun onResume() {
    super.onResume()
    for (wv in tabWebViews.values) wv.onResume()
    for (wv in popupTemps) wv.onResume()
    chromeWebView?.resumeTimers()
  }

  override fun onDestroy() {
    chromeWebView?.resumeTimers()
    for (client in chromeClients.values) {
      try {
        client.onHideCustomView()
      } catch (t: Throwable) {
        Log.w("AegisLifecycle", "hide custom view on destroy failed", t)
      }
    }
    chromeClients.clear()
    val temps = popupTemps.toList()
    popupTemps.clear()
    for (wv in temps) destroyWebView(wv)
    for (wv in tabWebViews.values) {
      destroyWebView(wv, gestureContainer)
    }
    tabWebViews.clear()
    tabZoom.clear()
    privateTabs.clear()
    syncCookieAcceptance()
    pageUrls.clear()
    pageBlocked.clear()
    gestureContainer = null
    contentWebView = null
    chromeWebView = null
    activeTabId = -1
    pushHandler.removeCallbacksAndMessages(null)
    synchronized(pushLock) {
      pendingNavJs.clear()
      pendingBlockedJs.clear()
    }
    downloads.unregisterDownloadReceiver()
    super.onDestroy()
  }

  private fun destroyWebView(wv: WebView, parent: ViewGroup? = null) {
    try {
      wv.stopLoading()
      wv.webChromeClient = null
      wv.webViewClient = WebViewClient()
      parent?.removeView(wv)
      wv.destroy()
    } catch (t: Throwable) {
      Log.w("AegisLifecycle", "webview teardown failed", t)
    }
  }

  @Deprecated("Back press precedence: close an open chrome sheet, else page-back, else default")
  override fun onBackPressed() {
    if (!handleBackPress()) {
      @Suppress("DEPRECATION")
      super.onBackPressed()
    }
  }

  private fun handleBackPress(): Boolean = when {
    backInterceptActive -> {
      chromeWebView?.evaluateJavascript(
        "window.__aegisMobileBack && window.__aegisMobileBack()", null,
      )
      true
    }
    contentWebView?.canGoBack() == true -> {
      contentWebView?.goBack()
      true
    }
    else -> false
  }

  private fun installBackCallback() {
    onBackPressedDispatcher.addCallback(
      this,
      object : OnBackPressedCallback(true) {
        override fun handleOnBackPressed() {
          if (!handleBackPress()) {
            isEnabled = false
            onBackPressedDispatcher.onBackPressed()
            isEnabled = true
          }
        }
      },
    )
  }

  private fun noteBlocked(id: Int) {
    val session = sessionBlocked.incrementAndGet()
    val page = pageBlocked.merge(id, 1, Integer::sum) ?: 1
    pushBlockedCount(id, page, session)
  }

  private fun resetPageBlocked(id: Int) {
    pageBlocked[id] = 0
    pushBlockedCount(id, 0, sessionBlocked.get())
  }

  private fun pushBlockedCount(id: Int, page: Int, session: Int) {
    val obj = JSONObject()
      .put("viewId", id)
      .put("page", page)
      .put("session", session)
    queuePush(pendingBlockedJs, id, "window.__aegisBlockedCount && window.__aegisBlockedCount($obj)")
  }

  private fun queuePush(pending: MutableMap<Int, String>, id: Int, js: String) {
    val schedule = synchronized(pushLock) {
      pending[id] = js
      if (flushQueued) false else { flushQueued = true; true }
    }
    if (schedule) pushHandler.postDelayed({ flushPushes() }, PUSH_FLUSH_MS)
  }

  private fun drainPendingPushes(): List<String> = synchronized(pushLock) {
    flushQueued = false
    val out = ArrayList<String>(pendingNavJs.size + pendingBlockedJs.size)
    out.addAll(pendingNavJs.values)
    out.addAll(pendingBlockedJs.values)
    pendingNavJs.clear()
    pendingBlockedJs.clear()
    out
  }

  private fun flushPushes() {
    val payloads = drainPendingPushes()
    if (payloads.isEmpty()) return
    val chrome = chromeWebView ?: return
    try {
      payloads.forEach { chrome.evaluateJavascript(it, null) }
    } catch (t: Throwable) {
      Log.w("AegisPush", "chrome push failed", t)
    }
  }

  private fun makeContentClient(id: Int): WebViewClient = object : WebViewClient() {
    override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
      pageUrls[id] = url
      resetPageBlocked(id)
      pushNavState(id, url, true, view)
    }

    override fun onPageFinished(view: WebView, url: String) {
      pushNavState(id, url, false, view)
      try {
        NativeHistory.recordVisit(id, url, view.title ?: "")
      } catch (t: Throwable) {
        Log.w("AegisHistory", "recordVisit failed for $url", t)
      }
      gestureContainer?.stopRefresh(id)
    }

    override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) {
      pageUrls[id] = url
      pushNavState(id, url, view.progress < 100, view)
    }

    override fun shouldInterceptRequest(
      view: WebView,
      request: WebResourceRequest,
    ): WebResourceResponse? {
      val url = request.url?.toString() ?: return null
      if (!url.startsWith("http")) return null
      return try {
        val host = request.url?.host
        val firstParty =
          if (request.isForMainFrame) url else (pageUrls[id] ?: "")
        when {
          host != null && NativeSafety.isMalwareHost(host) -> {
            Log.i("AegisSafety", "BLOCK malware $url")
            blockedResponse()
          }
          NativeAdblock.shouldBlock(url, firstParty, requestType(url, request)) -> {
            Log.i("AegisAdblock", "BLOCK $url")
            noteBlocked(id)
            blockedResponse()
          }
          else -> null
        }
      } catch (t: Throwable) {
        Log.w("AegisGuard", "intercept failed for $url", t)
        null
      }
    }

    override fun shouldOverrideUrlLoading(
      view: WebView,
      request: WebResourceRequest,
    ): Boolean {
      val raw = request.url?.toString() ?: return true
      if (!isLoadableUrl(raw)) {
        Log.i("AegisNav", "refused $raw: $SCHEME_REASON")
        showMalwareWarning(id, view, raw, SCHEME_REASON)
        return true
      }

      if (overlayHidden) {
        Log.i("AegisNav", "refused $raw: a chrome overlay covers the page")
        return true
      }

      val current = pageUrls[id] ?: ""
      val scripted = !request.hasGesture()
      if (current.isNotEmpty() && redirectBlocked(current, raw, scripted, request.isForMainFrame)) {
        Log.i("AegisRedirect", "BLOCK $raw (from $current)")
        showRedirectBlocked(id, current, raw)
        return true
      }

      return when (val target = secureUrl(raw)) {
        null -> {
          showMalwareWarning(id, view, raw, MALWARE_REASON)
          true
        }
        raw -> false
        else -> {
          view.loadUrl(target)
          true
        }
      }
    }
  }

  private fun makeChromeClient(id: Int): WebChromeClient = object : WebChromeClient() {
    private var customView: View? = null
    private var customCallback: WebChromeClient.CustomViewCallback? = null

    override fun onReceivedTitle(view: WebView, title: String?) {
      super.onReceivedTitle(view, title)
      pushNavState(id, view.url ?: "", false, view)
    }

    override fun onShowCustomView(view: View, callback: WebChromeClient.CustomViewCallback) {
      if (customView != null) onHideCustomView()
      customView = view
      customCallback = callback
      view.setBackgroundColor(Color.BLACK)
      (window.decorView as ViewGroup).addView(
        view,
        FrameLayout.LayoutParams(
          FrameLayout.LayoutParams.MATCH_PARENT,
          FrameLayout.LayoutParams.MATCH_PARENT,
        ),
      )
      WindowInsetsControllerCompat(window, window.decorView).apply {
        systemBarsBehavior =
          WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        hide(WindowInsetsCompat.Type.systemBars())
      }
    }

    override fun onHideCustomView() {
      val v = customView ?: return
      (window.decorView as ViewGroup).removeView(v)
      customView = null
      WindowInsetsControllerCompat(window, window.decorView)
        .show(WindowInsetsCompat.Type.systemBars())
      customCallback?.onCustomViewHidden()
      customCallback = null
    }

    override fun onPermissionRequest(request: PermissionRequest) {
      val resources = request.resources
      val permission = permissionFor(resources)
      if (permission == null) {
        request.deny()
        return
      }
      val origin = request.origin?.toString() ?: ""
      askUser(id, origin, permission) { allow ->
        if (allow) {
          request.grant(resources)
          requestAndroidPermissionFor(permission)
        } else {
          request.deny()
        }
      }
    }

    override fun onGeolocationPermissionsShowPrompt(
      origin: String,
      callback: GeolocationPermissions.Callback,
    ) {
      askUser(id, origin, "geolocation") { allow ->
        callback.invoke(origin, allow, false)
        if (allow) requestAndroidPermissionFor("geolocation")
      }
    }

    override fun onCreateWindow(
      view: WebView,
      isDialog: Boolean,
      isUserGesture: Boolean,
      resultMsg: android.os.Message,
    ): Boolean {
      val transport = resultMsg.obj as? WebView.WebViewTransport ?: return false
      if (!isUserGesture) return false
      val temp = WebView(this@MainActivity)
      hardenContentWebView(temp.settings)
      temp.settings.userAgentString = CHROME_UA
      popupTemps.add(temp)
      temp.postDelayed({ destroyPopupTemp(temp) }, POPUP_TEMP_TTL_MS)
      temp.webViewClient = object : WebViewClient() {
        override fun shouldOverrideUrlLoading(v: WebView, req: WebResourceRequest): Boolean {
          val url = req.url?.toString() ?: return true
          val lower = url.trim().lowercase()
          val opener = pageUrls[id] ?: ""
          val drop = try {
            lower.isEmpty() || lower.startsWith("about:") || lower.startsWith("javascript:") ||
              NativeAdblock.shouldBlock(url, opener, "document")
          } catch (t: Throwable) {
            Log.w("AegisAdblock", "popup check failed for $url", t)
            false
          }
          if (drop) {
            temp.post { destroyPopupTemp(temp) }
            return true
          }
          chromeWebView?.evaluateJavascript(
            "window.__aegisOpenTab && window.__aegisOpenTab(${JSONObject.quote(url)}, " +
              "${privateTabs.contains(id)})",
            null,
          )
          temp.post { destroyPopupTemp(temp) }
          return true
        }
      }
      temp.webChromeClient = object : WebChromeClient() {
        override fun onCloseWindow(closed: WebView) {
          closed.post { destroyPopupTemp(closed) }
        }
      }
      transport.webView = temp
      resultMsg.sendToTarget()
      return true
    }
  }

  private fun destroyPopupTemp(wv: WebView) {
    if (!popupTemps.remove(wv)) return
    try {
      wv.stopLoading()
      wv.destroy()
    } catch (t: Throwable) {
      Log.w("AegisPopup", "popup teardown failed", t)
    }
  }

  private val MAX_DOCUMENT_START_CACHE_ENTRIES = 32

  private val documentStartScriptLock = Any()

  private val documentStartScriptCache =
    java.util.LinkedHashMap<String, String>(MAX_DOCUMENT_START_CACHE_ENTRIES, 0.75f, true)

  private fun documentStartScript(host: String): String {
    val key = (if (adblockEnabled()) "on" else "off") + "\u0000" + host
    synchronized(documentStartScriptLock) {
      documentStartScriptCache[key]?.let { return it }
    }
    val script = try {
      NativeInject.documentStartScript(host)
    } catch (t: Throwable) {
      Log.w("AegisInject", "document-start script unavailable; injection disabled", t)
      ""
    }
    if (script.isNotEmpty()) synchronized(documentStartScriptLock) {
      val eldest = documentStartScriptCache.entries.iterator()
      while (documentStartScriptCache.size >= MAX_DOCUMENT_START_CACHE_ENTRIES &&
        eldest.hasNext()
      ) {
        eldest.next()
        eldest.remove()
      }
      documentStartScriptCache[key] = script
    }
    return script
  }

  private fun adblockEnabled(): Boolean = try {
    NativeAdblock.enabled()
  } catch (_: Throwable) {
    true
  }

  @Suppress("DEPRECATION")
  private fun hardenContentWebView(s: WebSettings) {
    s.setAllowFileAccess(false)
    s.setAllowContentAccess(false)
    s.setAllowFileAccessFromFileURLs(false)
    s.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW)
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) s.safeBrowsingEnabled = true
  }

  internal fun createTabWebView(id: Int, url: String, isPrivate: Boolean = false): WebView {
    val wv = WebView(this)
    wv.settings.javaScriptEnabled = true
    wv.settings.domStorageEnabled = !isPrivate
    wv.settings.databaseEnabled = !isPrivate
    wv.settings.saveFormData = !isPrivate
    hardenContentWebView(wv.settings)
    wv.settings.userAgentString = CHROME_UA
    tabZoom[id]?.let { wv.settings.textZoom = it }
    if (isPrivate) {
      wv.settings.cacheMode = WebSettings.LOAD_NO_CACHE
      CookieManager.getInstance().setAcceptThirdPartyCookies(wv, false)
    }
    wv.settings.setSupportMultipleWindows(true)
    wv.settings.javaScriptCanOpenWindowsAutomatically = true
    wv.webChromeClient = makeChromeClient(id).also { chromeClients[id] = it }
    wv.webViewClient = makeContentClient(id)
    wv.setFindListener { activeOrdinal, numberOfMatches, isDoneCounting ->
      if (isDoneCounting && id == activeTabId) {
        pushFindState(id, numberOfMatches, if (numberOfMatches > 0) activeOrdinal + 1 else 0)
      }
    }
    val contentHost = try {
      Uri.parse(url).host ?: ""
    } catch (t: Throwable) {
      Log.w("AegisInject", "could not read the tab host", t)
      ""
    }
    val inject = documentStartScript(contentHost)
    if (inject.isNotEmpty() &&
      WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)
    ) {
      try {
        WebViewCompat.addDocumentStartJavaScript(wv, inject, setOf("*"))
      } catch (t: Throwable) {
        Log.w("AegisInject", "document-start inject failed", t)
      }
    }
    if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
      val webrtc = try {
        NativeWebrtc.shimScript(contentHost)
      } catch (t: Throwable) {
        Log.w("AegisWebrtc", "webrtc shim unavailable", t)
        ""
      }
      if (webrtc.isNotEmpty()) {
        try {
          WebViewCompat.addDocumentStartJavaScript(wv, webrtc, setOf("*"))
        } catch (t: Throwable) {
          Log.w("AegisWebrtc", "webrtc shim inject failed", t)
        }
      }
    }
    if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
      val farble = try {
        NativeFarble.farbleScript(contentHost)
      } catch (t: Throwable) {
        Log.w("AegisFarble", "farble shim unavailable", t)
        ""
      }
      if (farble.isNotEmpty()) {
        try {
          WebViewCompat.addDocumentStartJavaScript(wv, farble, setOf("*"))
        } catch (t: Throwable) {
          Log.w("AegisFarble", "farble shim inject failed", t)
        }
      }
    }
    if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
      val vaultScript = try {
        NativeFormDetect.formDetectionScript()
      } catch (t: Throwable) {
        Log.w("AegisVaultInject", "vault script unavailable", t)
        ""
      }
      if (vaultScript.isNotEmpty()) {
        try {
          WebViewCompat.addDocumentStartJavaScript(wv, vaultScript, setOf("*"))
        } catch (t: Throwable) {
          Log.w("AegisVaultInject", "vault inject failed", t)
        }
      }
    }
    downloads.wireDownloadListener(wv, id, isPrivate)
    val lp = FrameLayout.LayoutParams(
      FrameLayout.LayoutParams.MATCH_PARENT,
      FrameLayout.LayoutParams.MATCH_PARENT,
    )
    wv.visibility = View.GONE
    gestureContainer?.addView(wv, lp)
    val start = loadableUrl(url)
    pageUrls[id] = start
    wv.loadUrl(start)
    return wv
  }

  override fun onWebViewCreate(webView: WebView) {
    chromeWebView = webView
    webView.post {
      val parent = (webView.parent as? ViewGroup) ?: findViewById(android.R.id.content)
      val density = resources.displayMetrics.density
      val top = (84 * density).toInt()
      val bottomBar = (56 * density).toInt()
      topChromePx = top
      bottomBarPx = bottomBar
      val gc = GestureContainer(this, this)
      val gcLp = FrameLayout.LayoutParams(
        FrameLayout.LayoutParams.MATCH_PARENT,
        FrameLayout.LayoutParams.MATCH_PARENT,
      )
      gcLp.topMargin = top
      gcLp.bottomMargin = bottomBar
      parent.addView(gc, gcLp)
      gestureContainer = gc
      ViewCompat.setOnApplyWindowInsetsListener(parent) { _, insets ->
        val bars = insets.getInsets(
          WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout(),
        )
        statusTop = bars.top
        navBottom = bars.bottom
        sideLeft = bars.left
        sideRight = bars.right
        applyContentMargins()
        val js =
          "document.documentElement.style.setProperty('--aegis-inset-top','${bars.top / density}px');" +
          "document.documentElement.style.setProperty('--aegis-inset-bottom','${bars.bottom / density}px');" +
          "document.documentElement.style.setProperty('--aegis-inset-left','${bars.left / density}px');" +
          "document.documentElement.style.setProperty('--aegis-inset-right','${bars.right / density}px');"
        webView.evaluateJavascript(js, null)
        insets
      }
      ViewCompat.requestApplyInsets(parent)
      webView.addJavascriptInterface(ChromeBridge(this), "AegisAndroid")
      BootProxy.applyBootProxy()
      Thread {
        try {
          NativeAdblock.shouldBlock("https://aegis.invalid/", "https://aegis.invalid/", "other")
        } catch (t: Throwable) {
          Log.w("AegisAdblock", "engine warm-up failed", t)
        }
        try {
          documentStartScript("")
        } catch (t: Throwable) {
          Log.w("AegisInject", "script warm-up failed", t)
        }
      }.start()
    }
  }

  private fun requestType(url: String, req: WebResourceRequest): String {
    if (req.isForMainFrame) return "document"
    val accept = req.requestHeaders?.get("Accept").orEmpty()
    val path = url.substringBefore('?').substringBefore('#')
    return when {
      accept.contains("text/css") || path.endsWith(".css") -> "stylesheet"
      accept.startsWith("image/") || IMAGE_EXT.containsMatchIn(path) -> "image"
      accept.contains("javascript") || path.endsWith(".js") -> "script"
      accept.contains("text/html") -> "sub_frame"
      FONT_EXT.containsMatchIn(path) -> "font"
      else -> "other"
    }
  }

  private fun isMalwareHost(host: String): Boolean = try {
    NativeSafety.isMalwareHost(host)
  } catch (t: Throwable) {
    Log.w("AegisSafety", "isMalwareHost($host) failed; allowing", t)
    false
  }

  private fun redirectBlocked(current: String, target: String, scripted: Boolean, mainFrame: Boolean): Boolean = try {
    NativeRedirectGuard.shouldBlock(current, target, scripted, mainFrame)
  } catch (t: Throwable) {
    Log.w("AegisRedirect", "shouldBlock($target) failed; allowing", t)
    false
  }

  private fun isLoadableUrl(raw: String): Boolean {
    val uri = try {
      Uri.parse(raw)
    } catch (_: Throwable) {
      return false
    }
    val scheme = uri.scheme?.lowercase() ?: return false
    if (scheme == "http" || scheme == "https") return true
    return scheme == "about" && uri.path == "blank"
  }

  internal fun isExternallyOpenableUrl(raw: String): Boolean {
    val scheme = try {
      Uri.parse(raw).scheme?.lowercase()
    } catch (_: Throwable) {
      return false
    }
    return scheme == "http" || scheme == "https"
  }

  internal fun secureUrl(raw: String): String? {
    val uri = try {
      Uri.parse(raw)
    } catch (_: Throwable) {
      return raw
    }
    val rawScheme = uri.scheme ?: return raw
    val host = uri.host ?: return raw
    if (isMalwareHost(host)) return null
    val localhost = host == "localhost" || host == "127.0.0.1" || host == "::1"
    if (rawScheme.equals("http", ignoreCase = true) && !localhost && NativeSettings.httpsOnlyOrDefault()) {
      return "https://" + raw.substring(rawScheme.length + "://".length)
    }
    return raw
  }

  internal fun loadableUrl(raw: String): String =
    secureUrl(raw)?.takeIf { isLoadableUrl(it) } ?: ABOUT_BLANK

  internal fun blockReason(raw: String): String? = when {
    !isLoadableUrl(raw) -> SCHEME_REASON
    secureUrl(raw) == null -> MALWARE_REASON
    else -> null
  }

  internal fun showMalwareWarning(id: Int, view: WebView, url: String, reason: String) {
    val host = (try {
      Uri.parse(url).host
    } catch (_: Throwable) {
      null
    }) ?: url
    val safeHost = host.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
    val html = """
      <!doctype html><html><head><meta name="viewport" content="width=device-width,initial-scale=1">
      <style>body{background:#1a0b0b;color:#fecaca;font-family:sans-serif;padding:24px;line-height:1.5}
      h1{color:#fca5a5}code{color:#fcd34d;word-break:break-all}</style></head>
      <body><h1>&#9888; Dangerous site blocked</h1>
      <p>Aegis blocked <code>$safeHost</code> — $reason</p>
      <p>For your safety, the page was not loaded.</p></body></html>
    """.trimIndent()
    try {
      view.stopLoading()
    } catch (t: Throwable) {
      Log.w("AegisSafety", "stopLoading before interstitial failed", t)
    }
    if (id == activeTabId) {
      hasPage = true
      updateContentVisibility()
    }
    view.setBackgroundColor(Color.BLACK)
    view.loadDataWithBaseURL(null, html, "text/html", "utf-8", null)
    pushNavState(id, url, false, view)
  }

  private fun blockedResponse(): WebResourceResponse =
    WebResourceResponse("text/plain", "utf-8", ByteArrayInputStream(ByteArray(0)))

  internal fun pushNavState(id: Int, url: String, loading: Boolean, wv: WebView? = contentWebView) {
    val c = wv
    val obj = JSONObject()
      .put("viewId", id)
      .put("url", url)
      .put("title", c?.title ?: "")
      .put("canGoBack", c?.canGoBack() ?: false)
      .put("canGoForward", c?.canGoForward() ?: false)
      .put("isLoading", loading)
      .put("crashed", false)
    queuePush(pendingNavJs, id, "window.__aegisNavState && window.__aegisNavState($obj)")
    if (id == activeTabId) gestureContainer?.updateGestureExclusion()
  }

  internal fun pushFindState(id: Int, matchCount: Int, activeIndex: Int) {
    val obj = JSONObject()
      .put("viewId", id)
      .put("query", currentFindQuery)
      .put("matchCount", matchCount)
      .put("activeMatchIndex", if (matchCount > 0) activeIndex else 0)
    val js = "window.__aegisFindState && window.__aegisFindState($obj)"
    chromeWebView?.post { chromeWebView?.evaluateJavascript(js, null) }
  }

  private fun permissionFor(resources: Array<String>): String? = when {
    resources.contains(PermissionRequest.RESOURCE_VIDEO_CAPTURE) &&
      resources.contains(PermissionRequest.RESOURCE_AUDIO_CAPTURE) -> "camera-microphone"
    resources.contains(PermissionRequest.RESOURCE_VIDEO_CAPTURE) -> "camera"
    resources.contains(PermissionRequest.RESOURCE_AUDIO_CAPTURE) -> "microphone"
    else -> null
  }

  private fun askUser(
    tab: Int,
    origin: String,
    permission: String,
    onDecision: (allow: Boolean) -> Unit,
  ) {
    val key = try {
      NativePermissions.normalizeOrigin(origin)
    } catch (t: Throwable) {
      Log.w("AegisPerm", "normalizeOrigin failed for $origin", t)
      origin
    }
    if (key.isEmpty()) {
      onDecision(false)
      return
    }
    val remembered = try {
      NativePermissions.decision(key, permission)
    } catch (t: Throwable) {
      Log.w("AegisPerm", "decision failed for $key $permission", t)
      ""
    }
    if (remembered == "allow" || remembered == "deny") {
      onDecision(remembered == "allow")
      return
    }
    val requestId = nextPermissionId++
    pendingPermissions[requestId] = PendingPermission(tab, key, permission, onDecision)
    pushPermissionPrompt(requestId, tab, key, permission)
  }

  private fun pushPermissionPrompt(requestId: Int, tab: Int, origin: String, permission: String) {
    val obj = JSONObject()
      .put("requestId", requestId)
      .put("viewId", tab)
      .put("origin", origin)
      .put("permission", permission)
    val js = "window.__aegisPermissionPrompt && window.__aegisPermissionPrompt($obj)"
    chromeWebView?.post { chromeWebView?.evaluateJavascript(js, null) }
  }

  private fun requestAndroidPermissionFor(permission: String) {
    val needed = when (permission) {
      "camera" -> arrayOf(Manifest.permission.CAMERA)
      "microphone" -> arrayOf(Manifest.permission.RECORD_AUDIO)
      "camera-microphone" -> arrayOf(Manifest.permission.CAMERA, Manifest.permission.RECORD_AUDIO)
      "geolocation" -> arrayOf(Manifest.permission.ACCESS_FINE_LOCATION)
      else -> return
    }
    val missing = needed.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
    if (missing.isEmpty()) return
    try {
      requestPermissions(missing.toTypedArray(), REQ_WEB_PERMISSION)
    } catch (t: Throwable) {
      Log.w("AegisPerm", "requestPermissions failed for $permission", t)
    }
  }

  private fun dropPermissionsForTab(id: Int) {
    val stale = pendingPermissions.filterValues { it.tab == id }.keys.toList()
    for (requestId in stale) {
      val pending = pendingPermissions.remove(requestId) ?: continue
      try {
        pending.answer(false)
      } catch (t: Throwable) {
        Log.w("AegisPerm", "deny on tab close failed for $requestId", t)
      }
    }
  }

  private fun showRedirectBlocked(id: Int, from: String, to: String) {
    val opened = try {
      NativeRedirectGuard.openBlockedRedirect(id, from, to)
    } catch (t: Throwable) {
      Log.w("AegisRedirect", "openBlockedRedirect failed for $to", t)
      false
    }
    if (!opened) {
      Log.i("AegisRedirect", "budget refused the blocked redirect to $to; nothing opened")
    }
  }

  internal fun syncCookieAcceptance() {
    CookieManager.getInstance().setAcceptCookie(privateTabs.isEmpty())
  }

  internal fun teardownTab(id: Int, keepZoom: Boolean) {
    dropPermissionsForTab(id)
    chromeClients.remove(id)?.onHideCustomView()
    tabWebViews.remove(id)?.let { wv ->
      wv.visibility = View.GONE
      if (privateTabs.contains(id)) {
        wv.stopLoading()
        wv.clearCache(true)
        wv.clearFormData()
      }
      destroyWebView(wv, gestureContainer)
    }
    pageUrls.remove(id)
    pageBlocked.remove(id)
    if (activeTabId == id) currentFindQuery = ""
    if (!keepZoom) tabZoom.remove(id)
    if (activeTabId == id) { activeTabId = -1; contentWebView = null }
    privateTabs.remove(id)
    syncCookieAcceptance()
  }

  override fun gestureCanGoBack(): Boolean = contentWebView?.canGoBack() == true
  override fun gestureCanGoForward(): Boolean = contentWebView?.canGoForward() == true
  override fun gestureAtTop(): Boolean = (contentWebView?.scrollY ?: 1) == 0
  override fun gestureActiveTabId(): Int = activeTabId
  override fun gestureBack() { contentWebView?.let { if (it.canGoBack()) it.goBack() } }
  override fun gestureForward() { contentWebView?.let { if (it.canGoForward()) it.goForward() } }
  override fun gestureReload() { contentWebView?.reload() }

  companion object {
    private const val REQ_WEB_PERMISSION = 4701

    internal const val CHROME_UA =
      "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/148.0.0.0 Mobile Safari/537.36"

    internal const val ABOUT_BLANK = "about:blank"

    private const val PUSH_FLUSH_MS = 100L

    private const val POPUP_TEMP_TTL_MS = 10_000L

    private const val MALWARE_REASON = "it's on a known-malware list."
    private const val SCHEME_REASON = "only web addresses (http/https) open in a tab."

    internal const val EXTERNAL_SCHEME_REASON =
      "only web addresses (http/https) open in another app."

    private val IMAGE_EXT = Regex("\\.(png|jpe?g|gif|webp|svg|ico|bmp)$")
    private val FONT_EXT = Regex("\\.(woff2?|ttf|otf|eot)$")
  }
}
