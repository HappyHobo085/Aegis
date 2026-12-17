// Design notes: src-tauri/DESIGN-NOTES.md § gen/android/app/src/main/java/com/aegis/browser/ChromeBridge.kt
package com.aegis.browser

import android.net.Uri
import android.util.Log
import android.view.View
import android.webkit.JavascriptInterface
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.webkit.ProxyController
import androidx.webkit.WebViewFeature

class ChromeBridge(private val activity: MainActivity) {
  @JavascriptInterface
  @JvmOverloads
  fun activateTab(id: Int, url: String, isPrivate: Boolean = false) = activity.runOnUiThread {
    activity.gestureContainer?.cancelRefresh()
    val target = activity.loadableUrl(url)
    val reason = if (url == MainActivity.ABOUT_BLANK || url.isEmpty()) null else activity.blockReason(url)
    if (isPrivate) activity.privateTabs.add(id)
    activity.syncCookieAcceptance()
    val wv = activity.tabWebViews[id] ?: activity.createTabWebView(id, target, isPrivate).also { activity.tabWebViews[id] = it }
    activity.activeTabId = id
    activity.contentWebView = wv
    for ((tid, w) in activity.tabWebViews) if (tid != id) w.visibility = View.GONE
    activity.hasPage = (activity.pageUrls[id] ?: target) != MainActivity.ABOUT_BLANK
    activity.applyContentMargins()
    activity.updateContentVisibility()
    if (reason != null) {
      activity.showMalwareWarning(id, wv, url, reason)
    } else {
      activity.pushNavState(id, activity.pageUrls[id] ?: target, false, wv)
    }
    activity.gestureContainer?.updateGestureExclusion()
  }

  @JavascriptInterface
  fun resolvePermission(requestId: Int, decision: String) = activity.runOnUiThread {
    val pending = activity.pendingPermissions.remove(requestId)
    if (pending == null) {
      Log.i("AegisPerm", "resolve for unknown/stale requestId=$requestId; ignoring")
      return@runOnUiThread
    }
    val allow = decision == "allow" || decision == "allow-once"
    val remember = decision != "allow-once"
    pending.answer(allow)
    if (remember) {
      try {
        NativePermissions.remember(pending.origin, pending.permission, allow)
      } catch (t: Throwable) {
        Log.w("AegisPerm", "remember failed for $requestId", t)
      }
    }
  }

  @JavascriptInterface
  fun closeTab(id: Int) = activity.runOnUiThread {
    activity.teardownTab(id, keepZoom = false)
  }

  @JavascriptInterface
  fun discardTab(id: Int) = activity.runOnUiThread {
    activity.teardownTab(id, keepZoom = true)
  }

  @JavascriptInterface
  fun navigate(url: String) = activity.runOnUiThread {
    val c = activity.contentWebView ?: return@runOnUiThread
    if (url.isEmpty() || url == MainActivity.ABOUT_BLANK) {
      activity.hasPage = false
      activity.updateContentVisibility()
      if (activity.activeTabId >= 0) activity.pageUrls[activity.activeTabId] = MainActivity.ABOUT_BLANK
      activity.pushNavState(activity.activeTabId, MainActivity.ABOUT_BLANK, false)
    } else {
      when (val reason = activity.blockReason(url)) {
        null -> {
          val target = activity.secureUrl(url) ?: MainActivity.ABOUT_BLANK
          activity.hasPage = true
          activity.updateContentVisibility()
          if (activity.activeTabId >= 0) activity.pageUrls[activity.activeTabId] = target
          c.loadUrl(target)
        }
        else -> {
          Log.i("AegisNav", "refused $url: $reason")
          activity.showMalwareWarning(activity.activeTabId, c, url, reason)
        }
      }
    }
  }

  @JavascriptInterface
  fun setContentHidden(hidden: Boolean) = activity.runOnUiThread {
    activity.overlayHidden = hidden
    activity.updateContentVisibility()
  }

  @JavascriptInterface
  fun back() = activity.runOnUiThread { activity.contentWebView?.let { if (it.canGoBack()) it.goBack() } }

  @JavascriptInterface
  fun forward() = activity.runOnUiThread { activity.contentWebView?.let { if (it.canGoForward()) it.goForward() } }

  @JavascriptInterface
  fun reload() = activity.runOnUiThread { activity.contentWebView?.reload() }

  @JavascriptInterface
  fun setBackInterceptActive(active: Boolean) = activity.runOnUiThread {
    activity.backInterceptActive = active
  }

  @JavascriptInterface
  fun setBottomBarHidden(hidden: Boolean) = activity.runOnUiThread {
    activity.bottomBarHidden = hidden
    activity.applyContentMargins()
  }

  @JavascriptInterface
  fun setFullscreen(on: Boolean) = activity.runOnUiThread {
    activity.fullscreen = on
    WindowInsetsControllerCompat(activity.window, activity.window.decorView).apply {
      systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
      if (on) hide(WindowInsetsCompat.Type.systemBars())
      else show(WindowInsetsCompat.Type.systemBars())
    }
    activity.applyContentMargins()
  }

  @JavascriptInterface
  fun setZoom(id: Int, percent: Int) {
    val clamped = percent.coerceIn(50, 300)
    activity.tabZoom[id] = clamped
    activity.runOnUiThread { activity.tabWebViews[id]?.settings?.textZoom = clamped }
  }

  @JavascriptInterface
  fun getZoom(id: Int): Int = activity.tabZoom[id] ?: 100

  @JavascriptInterface
  fun openExternal(url: String) = activity.runOnUiThread {
    if (!activity.isExternallyOpenableUrl(url)) {
      Log.w("AegisNav", "refused to hand $url to another app: ${MainActivity.EXTERNAL_SCHEME_REASON}")
      return@runOnUiThread
    }
    try {
      activity.startActivity(
        android.content.Intent(android.content.Intent.ACTION_VIEW, Uri.parse(url))
          .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK),
      )
    } catch (t: Throwable) {
      Log.w("AegisNav", "openExternal failed for $url", t)
    }
  }

  @JavascriptInterface
  fun find(query: String, caseSensitive: Boolean) = activity.runOnUiThread {
    val c = activity.contentWebView ?: return@runOnUiThread
    activity.currentFindQuery = query
    if (query.isEmpty()) {
      c.clearMatches()
      activity.pushFindState(activity.activeTabId, 0, 0)
    } else {
      @Suppress("UNUSED_VARIABLE") val unused = caseSensitive
      c.findAllAsync(query)
    }
  }

  @JavascriptInterface
  fun findNext() = activity.runOnUiThread { activity.contentWebView?.findNext(true) }

  @JavascriptInterface
  fun findPrev() = activity.runOnUiThread { activity.contentWebView?.findNext(false) }

  @JavascriptInterface
  fun findClose() = activity.runOnUiThread {
    activity.currentFindQuery = ""
    activity.contentWebView?.clearMatches()
    activity.pushFindState(activity.activeTabId, 0, 0)
  }


  @JavascriptInterface
  fun setProxy(scheme: String, host: String, port: Int, bypass: String) = activity.runOnUiThread {
    if (!WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) return@runOnUiThread
    if (!BootProxy.isValidProxy(scheme, host, port)) {
      Log.w("AegisProxy", "ignoring invalid proxy config $scheme://$host:$port")
      return@runOnUiThread
    }
    val rule = "$scheme://$host:$port"
    try {
      val builder = BootProxy.proxyBuilder(scheme, host, port, bypass.split(","))
      ProxyController.getInstance().setProxyOverride(builder, { it.run() }, {
        Log.i("AegisProxy", "proxy set: $rule")
      })
    } catch (t: Throwable) {
      Log.w("AegisProxy", "setProxyOverride failed", t)
    }
  }

  @JavascriptInterface
  fun clearProxy() = activity.runOnUiThread {
    if (!WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) return@runOnUiThread
    try {
      ProxyController.getInstance().clearProxyOverride({ it.run() }, {
        Log.i("AegisProxy", "proxy cleared")
      })
    } catch (t: Throwable) {
      Log.w("AegisProxy", "clearProxyOverride failed", t)
    }
  }
}
