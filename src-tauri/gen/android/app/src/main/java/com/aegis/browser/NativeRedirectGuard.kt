package com.aegis.browser

object NativeRedirectGuard {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun shouldBlock(current: String, target: String, scripted: Boolean, mainFrame: Boolean): Boolean

  external fun openBlockedRedirect(tab: Int, from: String, to: String): Boolean
}
