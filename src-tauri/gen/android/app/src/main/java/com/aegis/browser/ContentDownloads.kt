// Design notes: src-tauri/DESIGN-NOTES.md § gen/android/app/src/main/java/com/aegis/browser/ContentDownloads.kt
package com.aegis.browser

import android.app.DownloadManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.Uri
import android.util.Log
import android.webkit.CookieManager
import android.webkit.URLUtil
import android.webkit.WebView
import java.io.File

internal class ContentDownloads(private val activity: MainActivity) {
  private fun downloadDir(): File? {
    val dir = activity.getExternalFilesDir(DOWNLOAD_SUBDIR) ?: return null
    if (!dir.isDirectory && !dir.mkdirs()) return null
    return dir
  }

  private fun safeDownloadName(name: String, url: String): String {
    val flat = name.replace('/', '_').replace('\\', '_').trim()
    return flat.ifEmpty { "download-" + url.hashCode().toString(16) }
  }

  fun wireDownloadListener(wv: WebView, id: Int, isPrivate: Boolean) {
    wv.setDownloadListener { url, userAgent, disposition, mimeType, _ ->
      try {
        if (!url.startsWith("http")) {
          Log.w("AegisDownload", "ignoring non-http download $url")
          return@setDownloadListener
        }
        val dir = downloadDir()
        if (dir == null) {
          Log.w("AegisDownload", "no app-private external directory for $url")
          return@setDownloadListener
        }
        val guessed = safeDownloadName(URLUtil.guessFileName(url, disposition, mimeType), url)
        val name = try {
          NativeDownloads.safeName(dir.path, guessed).ifEmpty { guessed }
        } catch (t: Throwable) {
          Log.w("AegisDownload", "safeName failed for $guessed", t)
          guessed
        }
        val file = File(dir, name)
        val req = DownloadManager.Request(Uri.parse(url))
        CookieManager.getInstance().getCookie(url)?.let { req.addRequestHeader("Cookie", it) }
        req.addRequestHeader("User-Agent", userAgent ?: MainActivity.CHROME_UA)
        if (!mimeType.isNullOrEmpty()) req.setMimeType(mimeType)
        req.setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
        req.setDestinationInExternalFilesDir(activity, DOWNLOAD_SUBDIR, name)
        val dm = activity.getSystemService(Context.DOWNLOAD_SERVICE) as? DownloadManager
        if (dm == null) {
          Log.w("AegisDownload", "no DownloadManager for $url")
          return@setDownloadListener
        }
        dm.enqueue(req)
        NativeDownloads.recordStart(url, file.absolutePath, isPrivate)
      } catch (t: Throwable) {
        Log.w("AegisDownload", "download start for $url failed", t)
      }
    }
  }

  fun registerDownloadReceiver() {
    try {
      val filter = IntentFilter(DownloadManager.ACTION_DOWNLOAD_COMPLETE)
      if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.TIRAMISU) {
        activity.registerReceiver(downloadReceiver, filter, Context.RECEIVER_EXPORTED)
      } else {
        @Suppress("UnspecifiedRegisterReceiverFlag")
        activity.registerReceiver(downloadReceiver, filter)
      }
    } catch (t: Throwable) {
      Log.w("AegisDownload", "could not register the download receiver", t)
    }
  }

  fun unregisterDownloadReceiver() {
    try {
      activity.unregisterReceiver(downloadReceiver)
    } catch (t: Throwable) {
    }
  }

  private fun settleDownload(downloadId: Long) {
    try {
      val dm = activity.getSystemService(Context.DOWNLOAD_SERVICE) as? DownloadManager ?: return
      val q = DownloadManager.Query().setFilterById(downloadId)
      dm.query(q)?.use { c ->
        if (!c.moveToFirst()) return
        val url = c.getString(c.getColumnIndexOrThrow(DownloadManager.COLUMN_URI)) ?: return
        val status = c.getInt(c.getColumnIndexOrThrow(DownloadManager.COLUMN_STATUS))
        val ok = status == DownloadManager.STATUS_SUCCESSFUL
        val local = c.getString(c.getColumnIndexOrThrow(DownloadManager.COLUMN_LOCAL_URI))
        Log.i("AegisDownload", "download $url finished ok=$ok at $local")
        NativeDownloads.recordFinish(url, ok)
      }
    } catch (t: Throwable) {
      Log.w("AegisDownload", "settling download $downloadId failed", t)
    }
  }

  private val downloadReceiver = object : BroadcastReceiver() {
    override fun onReceive(context: Context?, intent: Intent?) {
      val id = intent?.getLongExtra(DownloadManager.EXTRA_DOWNLOAD_ID, -1L) ?: return
      if (id < 0) return
      settleDownload(id)
    }
  }

  companion object {
    private const val DOWNLOAD_SUBDIR = "downloads"
  }
}
