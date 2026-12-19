// Design notes: src-tauri/DESIGN-NOTES.md § gen/android/app/src/main/java/com/aegis/browser/BootProxy.kt
package com.aegis.browser

import android.util.Log
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebViewFeature

internal object BootProxy {
  fun proxyBuilder(scheme: String, host: String, port: Int, bypassHosts: List<String>): ProxyConfig {
    val builder = ProxyConfig.Builder().addProxyRule("$scheme://$host:$port")
    builder.bypassSimpleHostnames()
    builder.addBypassRule("tauri.localhost")
    builder.addBypassRule("127.0.0.1")
    builder.addBypassRule("localhost")
    builder.addDirect()
    for (h in bypassHosts) {
      val t = h.trim()
      if (t.isNotEmpty()) builder.addBypassRule(t)
    }
    return builder.build()
  }

  fun isValidProxy(scheme: String, host: String, port: Int): Boolean =
    (scheme == "http" || scheme == "socks5") && host.isNotEmpty() && port in 1..65535

  fun applyBootProxy() {
    if (!WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) return
    try {
      val json = NativeProxy.proxyConfig()
      if (json.isEmpty()) return
      val obj = org.json.JSONObject(json)
      val mode = obj.optString("mode", "off")
      if (mode != "proxy") {
        ProxyController.getInstance().clearProxyOverride({ it.run() }, {})
        return
      }
      val scheme = obj.optString("scheme", "http")
      val host = obj.optString("host", "")
      val port = obj.optInt("port", 0)
      if (!isValidProxy(scheme, host, port)) return
      val bypass = mutableListOf<String>()
      val bypassArr = obj.optJSONArray("bypassHosts")
      if (bypassArr != null) {
        for (i in 0 until bypassArr.length()) bypass.add(bypassArr.optString(i, ""))
      }
      ProxyController.getInstance().setProxyOverride(
        proxyBuilder(scheme, host, port, bypass), { it.run() }, {
          Log.i("AegisProxy", "boot proxy applied: $scheme://$host:$port")
        },
      )
    } catch (t: Throwable) {
      Log.w("AegisProxy", "boot proxy apply failed", t)
    }
  }
}
