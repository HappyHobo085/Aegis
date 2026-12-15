package com.aegis.browser

object NativeHistory {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun recordVisit(tabId: Int, url: String, title: String)
}
