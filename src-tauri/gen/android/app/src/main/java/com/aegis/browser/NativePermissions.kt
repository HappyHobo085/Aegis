// Design notes: src-tauri/DESIGN-NOTES.md § gen/android/app/src/main/java/com/aegis/browser/NativePermissions.kt
package com.aegis.browser

object NativePermissions {
  init {
    try {
      System.loadLibrary("app_lib")
    } catch (_: Throwable) {
    }
  }

  external fun normalizeOrigin(uri: String): String

  external fun decision(origin: String, permission: String): String

  external fun remember(origin: String, permission: String, allow: Boolean)
}
