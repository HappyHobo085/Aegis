package com.aegis.browser

object NativeProxy {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun proxyConfig(): String
}
