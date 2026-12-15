package com.aegis.browser

object NativeSyncKeystore {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun provideClass(cls: Class<*>)
}
