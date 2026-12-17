// Design notes: src-tauri/DESIGN-NOTES.md § gen/android/app/src/main/java/com/aegis/browser/NativeRedirectGuard.kt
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
