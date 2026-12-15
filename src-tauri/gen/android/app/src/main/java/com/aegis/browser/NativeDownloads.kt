package com.aegis.browser

object NativeDownloads {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun recordStart(url: String, destination: String, isPrivate: Boolean)

  external fun safeName(dir: String, name: String): String

  external fun recordFinish(url: String, success: Boolean)
}
