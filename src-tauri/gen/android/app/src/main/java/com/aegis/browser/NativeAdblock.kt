// Design notes: src-tauri/DESIGN-NOTES.md § gen/android/app/src/main/java/com/aegis/browser/NativeAdblock.kt
package com.aegis.browser

object NativeAdblock {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun shouldBlock(url: String, sourceUrl: String, requestType: String): Boolean

  external fun enabled(): Boolean
}
