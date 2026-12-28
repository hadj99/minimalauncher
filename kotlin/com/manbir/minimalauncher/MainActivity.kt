package com.manbir.minimalauncher

import android.Manifest
import android.app.NativeActivity
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle

class MainActivity : NativeActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        // Set the context before NativeActivity loads the Rust library.
        NativeBridge.attach(this)
        super.onCreate(savedInstanceState)
        requestNeededPermissions()
    }

    override fun onResume() {
        super.onResume()
        NativeBridge.attach(this)
    }

    /** Called from Rust through JNI. Keeping this as an instance method avoids
     * relying on FindClass from a native worker thread. */
    fun callNative(method: String, arg: String): String = NativeBridge.call(method, arg)

    private fun requestNeededPermissions() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M) return
        val needed = mutableListOf<String>()
        if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            needed.add(Manifest.permission.CAMERA)
        }
        if (checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) != PackageManager.PERMISSION_GRANTED &&
            checkSelfPermission(Manifest.permission.ACCESS_COARSE_LOCATION) != PackageManager.PERMISSION_GRANTED
        ) {
            needed.add(Manifest.permission.ACCESS_FINE_LOCATION)
            needed.add(Manifest.permission.ACCESS_COARSE_LOCATION)
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
            checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) != PackageManager.PERMISSION_GRANTED
        ) {
            needed.add(Manifest.permission.BLUETOOTH_CONNECT)
        }
        if (needed.isNotEmpty()) requestPermissions(needed.toTypedArray(), 41)
    }
}
