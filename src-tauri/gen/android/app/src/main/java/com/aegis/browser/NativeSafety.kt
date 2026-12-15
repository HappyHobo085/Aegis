package com.aegis.browser

object NativeSafety {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun isMalwareHost(host: String): Boolean
}
