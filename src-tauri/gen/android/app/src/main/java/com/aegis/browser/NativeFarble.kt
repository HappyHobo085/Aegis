package com.aegis.browser

object NativeFarble {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun farbleScript(host: String): String
}
