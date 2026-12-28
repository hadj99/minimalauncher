package com.manbir.minimalauncher

import android.app.NotificationManager
import android.app.SearchManager
import android.app.usage.UsageEvents
import android.app.usage.UsageStatsManager
import android.bluetooth.BluetoothAdapter
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.BitmapDrawable
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.location.Location
import android.location.LocationManager
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.AlarmClock
import android.provider.Settings
import android.util.Log
import android.app.WallpaperManager
import android.net.wifi.WifiManager
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.URL

/** A small JSON-over-JNI facade. Keeping Android APIs here means the Rust UI
 * does not need to know about Context, Intents, or Java object lifetimes. */
object NativeBridge {
    private const val TAG = "MiniLauncher"

    @Volatile
    private var appContext: Context? = null

    @Volatile
    private var flashlightOn = false

    @JvmStatic
    fun attach(context: Context) {
        appContext = context.applicationContext ?: context
    }

    @JvmStatic
    fun call(method: String, arg: String): String {
        val context = appContext ?: return error("Native context is not ready")
        return try {
            when (method) {
                "getApps" -> getApps(context)
                "getBattery" -> getBattery(context)
                "getWeather" -> getWeather(context)
                "getQuickState" -> getQuickState(context)
                "setQuickToggle" -> setQuickToggle(context, arg)
                "launchApp" -> launchApp(context, arg)
                "runAction" -> runAction(context, arg)
                "setWallpaper" -> setWallpaper(context)
                "changeLauncher" -> openSettings(context, Settings.ACTION_HOME_SETTINGS, "Home settings opened")
                "openAppSettings" -> openAppSettings(context)
                "openSystemSettings" -> openSettings(context, Settings.ACTION_SETTINGS, "System settings opened")
                "expandNotifications" -> expandNotifications(context)
                "getAppVersion" -> getAppVersion(context)
                else -> error("Unknown native command: $method")
            }
        } catch (exception: Exception) {
            Log.e(TAG, "Native command $method failed", exception)
            error(exception.message ?: exception.javaClass.simpleName)
        }
    }

    private fun getApps(context: Context): String {
        val packageManager = context.packageManager
        val launcherIntent = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
        val activities = packageManager.queryIntentActivities(launcherIntent, 0)
        val seen = HashSet<String>()
        val apps = JSONArray()
        for (info in activities) {
            val activityInfo = info.activityInfo ?: continue
            val packageName = activityInfo.packageName
            if (packageName == context.packageName || !seen.add(packageName)) continue
            val label = info.loadLabel(packageManager)?.toString() ?: packageName
            apps.put(appJson(context, packageManager, packageName, label))
        }
        return JSONObject()
            .put("ok", true)
            .put("apps", apps)
            .put("recent", JSONArray(recentPackages(context)))
            .toString()
    }

    private fun appJson(
        context: Context,
        packageManager: PackageManager,
        packageName: String,
        label: String,
    ): JSONObject {
        val iconFile = File(File(context.cacheDir, "icons"), packageName + ".png")
        try {
            val icon = packageManager.getApplicationInfo(packageName, 0).loadIcon(packageManager)
            saveIcon(icon, iconFile)
        } catch (exception: Exception) {
            Log.w(TAG, "Could not read icon for $packageName", exception)
        }
        return JSONObject()
            .put("package", packageName)
            .put("label", label)
            .put("icon", if (iconFile.isFile) iconFile.absolutePath else "")
    }

    private fun saveIcon(drawable: android.graphics.drawable.Drawable, file: File) {
        file.parentFile?.mkdirs()
        val bitmap = if (drawable is BitmapDrawable && drawable.bitmap != null) {
            drawable.bitmap
        } else {
            val width = drawable.intrinsicWidth.takeIf { it > 0 } ?: 96
            val height = drawable.intrinsicHeight.takeIf { it > 0 } ?: 96
            val result = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            val canvas = Canvas(result)
            drawable.setBounds(0, 0, canvas.width, canvas.height)
            drawable.draw(canvas)
            result
        }
        FileOutputStream(file).use { output ->
            bitmap.compress(Bitmap.CompressFormat.PNG, 90, output)
        }
    }

    private fun recentPackages(context: Context): List<String> {
        return try {
            val manager = context.getSystemService(Context.USAGE_STATS_SERVICE) as UsageStatsManager
            val end = System.currentTimeMillis()
            val usageEvents = manager.queryEvents(end - 7 * 24 * 60 * 60 * 1000L, end)
            val recent = LinkedHashMap<String, Long>()
            val event = UsageEvents.Event()
            while (usageEvents.hasNextEvent()) {
                usageEvents.getNextEvent(event)
                if (event.eventType == UsageEvents.Event.MOVE_TO_FOREGROUND) {
                    recent[event.packageName] = event.timeStamp
                }
            }
            recent.entries.sortedByDescending { it.value }.map { it.key }.take(8)
        } catch (exception: Exception) {
            emptyList()
        }
    }

    private fun getBattery(context: Context): String {
        val battery = context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        val level = battery?.getIntExtra(android.os.BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = battery?.getIntExtra(android.os.BatteryManager.EXTRA_SCALE, 100) ?: 100
        val plugged = battery?.getIntExtra(android.os.BatteryManager.EXTRA_PLUGGED, 0) ?: 0
        val percent = if (level >= 0 && scale > 0) (level * 100 / scale) else 0
        return JSONObject()
            .put("ok", true)
            .put("level", percent)
            .put("charging", plugged != 0)
            .toString()
    }

    private fun getQuickState(context: Context): String {
        val wifiManager = context.getSystemService(Context.WIFI_SERVICE) as WifiManager
        val bluetooth = BluetoothAdapter.getDefaultAdapter()
        val bluetoothEnabled = try {
            bluetooth?.isEnabled == true
        } catch (_: Exception) {
            false
        }
        val notificationManager = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val dndAccess = notificationManager.isNotificationPolicyAccessGranted
        val dnd = dndAccess && notificationManager.currentInterruptionFilter != NotificationManager.INTERRUPTION_FILTER_ALL
        val locationManager = context.getSystemService(Context.LOCATION_SERVICE) as LocationManager
        val location = if (Build.VERSION.SDK_INT >= 28) {
            locationManager.isLocationEnabled
        } else {
            locationManager.isProviderEnabled(LocationManager.GPS_PROVIDER) ||
                locationManager.isProviderEnabled(LocationManager.NETWORK_PROVIDER)
        }
        return JSONObject()
            .put("ok", true)
            .put("wifi", wifiManager.isWifiEnabled)
            .put("bluetooth", bluetoothEnabled)
            .put("dnd", dnd)
            .put("flashlight", flashlightOn)
            .put("hotspot", isHotspotEnabled(wifiManager))
            .put("location", location)
            .toString()
    }

    private fun isHotspotEnabled(manager: WifiManager): Boolean {
        return try {
            val method = manager.javaClass.getMethod("isWifiApEnabled")
            method.invoke(manager) as? Boolean ?: false
        } catch (_: Exception) {
            false
        }
    }

    private fun setQuickToggle(context: Context, arg: String): String {
        val command = JSONObject(arg)
        val name = command.getString("name")
        val enabled = command.getBoolean("enabled")
        return when (name) {
            "wifi" -> setWifi(context, enabled)
            "bluetooth" -> setBluetooth(context, enabled)
            "dnd" -> setDnd(context, enabled)
            "flashlight" -> setFlashlight(context, enabled)
            "hotspot" -> setHotspot(context, enabled)
            "location" -> openSettings(context, Settings.ACTION_LOCATION_SOURCE_SETTINGS, "Location settings opened")
            else -> error("Unknown quick setting: $name")
        }
    }

    private fun setWifi(context: Context, enabled: Boolean): String {
        val manager = context.getSystemService(Context.WIFI_SERVICE) as WifiManager
        if (Build.VERSION.SDK_INT <= 28) {
            return if (manager.setWifiEnabled(enabled)) ok("Wi-Fi updated") else error("Wi-Fi could not be changed")
        }
        return openSettings(context, Settings.ACTION_WIFI_SETTINGS, "Wi-Fi settings opened")
    }

    private fun setBluetooth(context: Context, enabled: Boolean): String {
        // Android 12+ does not allow third-party launchers to toggle Bluetooth.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            return openSettings(context, Settings.ACTION_BLUETOOTH_SETTINGS, "Bluetooth settings opened")
        }
        val adapter = BluetoothAdapter.getDefaultAdapter() ?: return error("Bluetooth is unavailable")
        val changed = if (enabled) adapter.enable() else adapter.disable()
        if (changed) return ok("Bluetooth updated")
        return openSettings(context, Settings.ACTION_BLUETOOTH_SETTINGS, "Bluetooth settings opened")
    }

    private fun setDnd(context: Context, enabled: Boolean): String {
        val manager = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        if (!manager.isNotificationPolicyAccessGranted) {
            openSettings(context, Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS, "DND access required")
            return error("Grant Do Not Disturb access in Android settings")
        }
        manager.setInterruptionFilter(
            if (enabled) NotificationManager.INTERRUPTION_FILTER_NONE
            else NotificationManager.INTERRUPTION_FILTER_ALL,
        )
        return ok(if (enabled) "Do not disturb on" else "Do not disturb off")
    }

    private fun setFlashlight(context: Context, enabled: Boolean): String {
        if (context.checkSelfPermission(android.Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            return error("Camera permission is required for the flashlight")
        }
        return try {
            val manager = context.getSystemService(Context.CAMERA_SERVICE) as CameraManager
            val cameraId = manager.cameraIdList.firstOrNull() ?: return error("No camera is available")
            val previous = flashlightOn
            flashlightOn = enabled
            runOnMain {
                try {
                    val callback = object : CameraDevice.StateCallback() {
                        override fun onOpened(camera: CameraDevice) {
                            try {
                                manager.setTorchMode(cameraId, enabled)
                                flashlightOn = enabled
                            } catch (exception: Exception) {
                                flashlightOn = previous
                                Log.e(TAG, "Could not set torch mode", exception)
                            } finally {
                                camera.close()
                            }
                        }

                        override fun onDisconnected(camera: CameraDevice) = camera.close()
                        override fun onError(camera: CameraDevice, error: Int) {
                            flashlightOn = previous
                            camera.close()
                        }
                    }
                    manager.openCamera(cameraId, callback, null)
                } catch (exception: Exception) {
                    flashlightOn = previous
                    Log.e(TAG, "Could not open camera", exception)
                }
            }
            pending(if (enabled) "Flashlight requested" else "Flashlight off requested")
        } catch (exception: Exception) {
            error(exception.message ?: "Flashlight unavailable")
        }
    }

    private fun setHotspot(context: Context, enabled: Boolean): String {
        val manager = context.getSystemService(Context.WIFI_SERVICE) as WifiManager
        return try {
            val method = manager.javaClass.getMethod("setWifiApEnabled", android.net.wifi.WifiConfiguration::class.java, Boolean::class.javaPrimitiveType!!)
            val changed = method.invoke(manager, null, enabled) as? Boolean ?: false
            if (changed) ok("Hotspot updated")
            else openSettings(context, Settings.ACTION_WIRELESS_SETTINGS, "Hotspot settings opened")
        } catch (_: Exception) {
            openSettings(context, Settings.ACTION_WIRELESS_SETTINGS, "Hotspot settings opened")
        }
    }

    private fun launchApp(context: Context, packageName: String): String {
        runOnMain {
            try {
                val intent = context.packageManager.getLaunchIntentForPackage(packageName)
                if (intent != null) {
                    intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    context.startActivity(intent)
                } else {
                    val store = Intent(Intent.ACTION_VIEW, Uri.parse("market://details?id=$packageName"))
                    store.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    context.startActivity(store)
                }
            } catch (exception: Exception) {
                Log.e(TAG, "Could not launch $packageName", exception)
            }
        }
        return ok("Launch requested")
    }

    private fun runAction(context: Context, arg: String): String {
        val command = JSONObject(arg)
        val action = command.getString("action")
        val query = command.optString("query", "")
        runOnMain {
            try {
                openAction(context, action, query)
            } catch (exception: Exception) {
                Log.e(TAG, "Action $action failed", exception)
            }
        }
        return ok("Action requested")
    }

    private fun openAction(context: Context, action: String, query: String) {
        val encoded = Uri.encode(query)
        when (action) {
            "google" -> {
                val intent = Intent(Intent.ACTION_WEB_SEARCH)
                    .putExtra(SearchManager.QUERY, query)
                    .setPackage("com.google.android.googlequicksearchbox")
                try {
                    start(context, intent)
                } catch (_: Exception) {
                    start(context, Intent(Intent.ACTION_VIEW, Uri.parse("https://www.google.com/search?q=$encoded")))
                }
            }
            "playstore" -> {
                val intent = Intent(Intent.ACTION_VIEW, Uri.parse("market://search?q=$encoded"))
                    .setPackage("com.android.vending")
                try {
                    start(context, intent)
                } catch (_: Exception) {
                    start(context, Intent(Intent.ACTION_VIEW, Uri.parse("https://play.google.com/store/search?q=$encoded")))
                }
            }
            "browser" -> {
                val target = if (query.contains(".") && !query.contains(" ")) {
                    if (query.startsWith("http")) query else "https://$query"
                } else {
                    "https://www.google.com/search?q=$encoded"
                }
                start(context, Intent(Intent.ACTION_VIEW, Uri.parse(target)))
            }
            "youtube" -> {
                val uri = Uri.parse("https://www.youtube.com/results?search_query=$encoded")
                val intent = Intent(Intent.ACTION_VIEW, uri).setPackage("com.google.android.youtube")
                try {
                    start(context, intent)
                } catch (_: Exception) {
                    start(context, Intent(Intent.ACTION_VIEW, uri))
                }
            }
            "maps" -> {
                val intent = Intent(Intent.ACTION_VIEW, Uri.parse("geo:0,0?q=$encoded"))
                try {
                    start(context, intent)
                } catch (_: Exception) {
                    start(context, Intent(Intent.ACTION_VIEW, Uri.parse("https://www.google.com/maps/search/?api=1&query=$encoded")))
                }
            }
            "clock" -> start(context, Intent(AlarmClock.ACTION_SHOW_ALARMS))
            "settings" -> start(context, Intent(Settings.ACTION_SETTINGS))
            else -> throw IllegalArgumentException("Unknown quick action: $action")
        }
    }

    private fun setWallpaper(context: Context): String {
        runOnMain {
            try {
                context.assets.open("wallpaper.png").use { input ->
                    WallpaperManager.getInstance(context).setStream(input)
                }
            } catch (exception: Exception) {
                Log.e(TAG, "Could not set wallpaper", exception)
            }
        }
        return pending("Wallpaper requested")
    }

    private fun openAppSettings(context: Context): String {
        val intent = Intent(
            Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
            Uri.parse("package:${context.packageName}"),
        )
        return openSettings(context, intent, "App settings opened")
    }

    private fun openSettings(context: Context, action: String, message: String): String {
        return openSettings(context, Intent(action), message)
    }

    private fun openSettings(context: Context, intent: Intent, message: String): String {
        runOnMain {
            try {
                start(context, intent)
            } catch (exception: Exception) {
                Log.e(TAG, "Could not open settings", exception)
            }
        }
        return pending(message)
    }

    private fun expandNotifications(context: Context): String {
        runOnMain {
            try {
                if (Build.VERSION.SDK_INT <= Build.VERSION_CODES.N) {
                    context.sendBroadcast(Intent("android.intent.action.DOWNLOAD_NOTIFICATION_CLICKED"))
                } else {
                    val service = context.getSystemService(Context.STATUS_BAR_SERVICE)
                    val managerClass = Class.forName("android.app.StatusBarManager")
                    val methodName = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                        "expandNotificationsPanel"
                    } else {
                        "expand"
                    }
                    managerClass.getMethod(methodName).invoke(service)
                }
            } catch (exception: Exception) {
                Log.e(TAG, "Could not expand notifications", exception)
            }
        }
        return pending("Notification shade requested")
    }

    private fun getAppVersion(context: Context): String {
        return try {
            val info = context.packageManager.getPackageInfo(context.packageName, 0)
            val build = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                info.longVersionCode
            } else {
                info.versionCode.toLong()
            }
            JSONObject()
                .put("ok", true)
                .put("version", info.versionName ?: "")
                .put("buildNumber", build.toString())
                .toString()
        } catch (exception: Exception) {
            error(exception.message ?: "Version unavailable")
        }
    }

    private fun getWeather(context: Context): String {
        return try {
            val location = lastLocation(context)
                ?: return error("Allow location access for weather")
            val latitude = location.latitude
            val longitude = location.longitude
            val place = locationName(context, location) ?: "Current location"
            val url = URL(
                "https://api.open-meteo.com/v1/forecast?latitude=$latitude&longitude=$longitude" +
                    "&current=temperature_2m,relative_humidity_2m,weather_code,wind_speed_10m&timezone=auto",
            )
            val connection = url.openConnection() as HttpURLConnection
            connection.connectTimeout = 8000
            connection.readTimeout = 8000
            val response = connection.inputStream.bufferedReader().use { it.readText() }
            connection.disconnect()
            val root = JSONObject(response)
            val current = root.getJSONObject("current")
            val code = current.getInt("weather_code")
            JSONObject()
                .put("ok", true)
                .put("temperature", current.getDouble("temperature_2m"))
                .put("condition", weatherCondition(code))
                .put("location", place)
                .put("wind", current.optDouble("wind_speed_10m", 0.0))
                .put("humidity", current.optDouble("relative_humidity_2m", 0.0))
                .toString()
        } catch (exception: Exception) {
            Log.w(TAG, "Weather unavailable", exception)
            error("Weather unavailable — check your connection")
        }
    }

    private fun lastLocation(context: Context): Location? {
        return try {
            if (context.checkSelfPermission(android.Manifest.permission.ACCESS_FINE_LOCATION) != PackageManager.PERMISSION_GRANTED &&
                context.checkSelfPermission(android.Manifest.permission.ACCESS_COARSE_LOCATION) != PackageManager.PERMISSION_GRANTED
            ) {
                return null
            }
            val manager = context.getSystemService(Context.LOCATION_SERVICE) as LocationManager
            val providers = manager.getProviders(true)
            providers.mapNotNull { manager.getLastKnownLocation(it) }
                .maxByOrNull { it.time }
        } catch (_: Exception) {
            null
        }
    }

    private fun locationName(context: Context, location: Location?): String? {
        if (location == null) return null
        return try {
            val addresses = android.location.Geocoder(context).getFromLocation(location.latitude, location.longitude, 1)
            addresses?.firstOrNull()?.getAddressLine(0)
        } catch (_: Exception) {
            null
        }
    }

    private fun weatherCondition(code: Int): String = when (code) {
        0 -> "Clear sky"
        1, 2, 3 -> "Partly cloudy"
        45, 48 -> "Fog"
        51, 53, 55, 56, 57 -> "Drizzle"
        61, 63, 65, 66, 67, 80, 81, 82 -> "Rain"
        71, 73, 75, 77, 85, 86 -> "Snow"
        95, 96, 99 -> "Thunderstorm"
        else -> "Cloudy"
    }

    private fun runOnMain(action: () -> Unit) {
        Handler(Looper.getMainLooper()).post(action)
    }

    private fun start(context: Context, intent: Intent) {
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        context.startActivity(intent)
    }

    private fun ok(message: String): String = JSONObject().put("ok", true).put("message", message).toString()
    private fun pending(message: String): String = JSONObject().put("ok", true).put("pending", true).put("message", message).toString()
    private fun error(message: String): String = JSONObject().put("ok", false).put("error", message).toString()
}
