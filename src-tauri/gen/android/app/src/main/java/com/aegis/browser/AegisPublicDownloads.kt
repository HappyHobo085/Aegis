// Design notes: src-tauri/DESIGN-NOTES.md § gen/android/app/src/main/java/com/aegis/browser/AegisPublicDownloads.kt
package com.aegis.browser

import android.Manifest
import android.app.Activity
import android.content.ContentValues
import android.content.Context
import android.content.pm.PackageManager
import android.media.MediaScannerConnection
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.util.Log
import java.io.File
import java.io.IOException
import java.lang.ref.WeakReference

object AegisPublicDownloads {
  private const val TAG = "AegisExport"
  private const val REQ_STORAGE = 7301

  @Volatile private var appContext: Context? = null
  @Volatile private var activityRef: WeakReference<Activity>? = null

  fun attach(activity: Activity) {
    appContext = activity.applicationContext
    activityRef = WeakReference(activity)
  }

  @JvmStatic
  fun publish(srcPath: String, name: String): String {
    val ctx = appContext ?: return "err:the app is not ready yet"
    val src = File(srcPath)
    if (!src.isFile) return "err:the export file is missing"
    return try {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) viaMediaStore(ctx, src, name)
      else viaPublicDir(ctx, src, name)
    } catch (t: Throwable) {
      Log.w(TAG, "publish to Downloads failed", t)
      "err:${t.message ?: t.javaClass.simpleName}"
    }
  }

  private fun viaMediaStore(ctx: Context, src: File, name: String): String {
    val resolver = ctx.contentResolver
    val values = ContentValues().apply {
      put(MediaStore.MediaColumns.DISPLAY_NAME, name)
      put(MediaStore.MediaColumns.MIME_TYPE, "application/json")
      put(MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS)
      put(MediaStore.MediaColumns.IS_PENDING, 1)
    }
    val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
      ?: return "err:Android refused to create the file in Downloads"
    try {
      val out = resolver.openOutputStream(uri, "w") ?: throw IOException("no output stream")
      out.use { o -> src.inputStream().use { it.copyTo(o) } }
      resolver.update(uri, ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }, null, null)
    } catch (t: Throwable) {
      try { resolver.delete(uri, null, null) } catch (_: Throwable) {}
      throw t
    }
    val shown = resolver.query(uri, arrayOf(MediaStore.MediaColumns.DISPLAY_NAME), null, null, null)
      ?.use { c -> if (c.moveToFirst()) c.getString(0) else null } ?: name
    return "ok:${Environment.DIRECTORY_DOWNLOADS}/$shown"
  }

  @Suppress("DEPRECATION")
  private fun viaPublicDir(ctx: Context, src: File, name: String): String {
    if (ctx.checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) != PackageManager.PERMISSION_GRANTED) {
      activityRef?.get()?.let { a ->
        a.runOnUiThread { a.requestPermissions(arrayOf(Manifest.permission.WRITE_EXTERNAL_STORAGE), REQ_STORAGE) }
      }
      return "err:allow storage access, then export again"
    }
    val dir = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
    if (!dir.isDirectory && !dir.mkdirs()) return "err:the Downloads folder is not available"
    val dest = File(dir, name)
    src.copyTo(dest, overwrite = false)
    MediaScannerConnection.scanFile(ctx, arrayOf(dest.absolutePath), arrayOf("application/json"), null)
    return "ok:${Environment.DIRECTORY_DOWNLOADS}/${dest.name}"
  }
}

object NativeDataExport {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun provideClass(cls: Class<*>)
}
