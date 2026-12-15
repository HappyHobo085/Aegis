package com.aegis.browser

object NativeWebrtc {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun shimScript(host: String): String
}
