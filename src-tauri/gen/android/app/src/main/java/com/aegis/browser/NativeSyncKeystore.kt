// Design notes: src-tauri/DESIGN-NOTES.md § gen/android/app/src/main/java/com/aegis/browser/NativeSyncKeystore.kt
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
