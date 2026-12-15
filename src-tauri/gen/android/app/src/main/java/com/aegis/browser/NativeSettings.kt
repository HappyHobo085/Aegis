package com.aegis.browser

object NativeSettings {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun httpsOnly(): Boolean

  fun httpsOnlyOrDefault(): Boolean =
    try {
      httpsOnly()
    } catch (_: Throwable) {
      true
    }
}
