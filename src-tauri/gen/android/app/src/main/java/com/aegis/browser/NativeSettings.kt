// Design notes: src-tauri/DESIGN-NOTES.md § gen/android/app/src/main/java/com/aegis/browser/NativeSettings.kt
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
