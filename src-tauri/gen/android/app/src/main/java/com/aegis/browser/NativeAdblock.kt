package com.aegis.browser

object NativeAdblock {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun shouldBlock(url: String, sourceUrl: String, requestType: String): Boolean

  external fun enabled(): Boolean
}
