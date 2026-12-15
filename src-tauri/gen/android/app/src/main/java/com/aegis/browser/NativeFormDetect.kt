package com.aegis.browser

object NativeFormDetect {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun formDetectionScript(): String
}
