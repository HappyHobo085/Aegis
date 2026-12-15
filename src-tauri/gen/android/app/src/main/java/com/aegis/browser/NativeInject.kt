package com.aegis.browser

object NativeInject {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun documentStartScript(host: String): String
}
