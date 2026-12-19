// Design notes: src-tauri/DESIGN-NOTES.md § gen/android/app/src/main/java/com/aegis/browser/NativeSafety.kt
package com.aegis.browser

object NativeSafety {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun isMalwareHost(host: String): Boolean
}
