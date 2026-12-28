use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;

#[cfg(target_os = "android")]
use jni::{
    errors::Result as JniResult,
    jni_sig, jni_str,
    objects::{JObject, JString, JValue},
    refs::Global,
    JavaVM,
};
#[cfg(target_os = "android")]
use slint::android::AndroidApp;

#[derive(Clone)]
pub enum Platform {
    Desktop,
    #[cfg(target_os = "android")]
    Android(AndroidBridge),
}

#[cfg(target_os = "android")]
#[derive(Clone)]
pub struct AndroidBridge {
    app: AndroidApp,
}

#[cfg(target_os = "android")]
impl AndroidBridge {
    pub fn new(app: AndroidApp) -> Self {
        Self { app }
    }

    /// Calls the activity's small Kotlin facade. Calling an instance method on
    /// the activity avoids FindClass: on a Rust worker thread FindClass uses
    /// the system class loader and may not see application classes.
    ///
    /// Each call uses a short local JNI frame. This is important because the
    /// weather request runs on a worker thread and may make repeated calls.
    pub fn call(&self, method: &str, arg: &str) -> Result<Value, String> {
        let raw_vm = self.app.vm_as_ptr();
        if raw_vm.is_null() {
            return Err("Could not access the Android JVM: null JavaVM pointer".into());
        }
        // Safety: AndroidApp owns the JVM for at least as long as this bridge.
        let vm = unsafe { JavaVM::from_raw(raw_vm.cast()) };

        let text = vm
            .attach_current_thread(|env| -> JniResult<String> {
                env.with_local_frame(16, |env| -> JniResult<String> {
                    let raw_activity = self.app.activity_as_ptr() as jni::sys::jobject;
                    if raw_activity.is_null() {
                        return Ok(
                            "{\"ok\":false,\"error\":\"Android activity is not ready\"}".into()
                        );
                    }
                    // Safety: AndroidApp keeps this unowned global activity reference alive.
                    // The cast borrows it and does not delete the global reference on drop.
                    let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&raw_activity)? };

                    let method_string = env.new_string(method)?;
                    let arg_string = env.new_string(arg)?;
                    let result = env.call_method(
                        activity.as_ref(),
                        jni_str!("callNative"),
                        jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                        &[JValue::from(&method_string), JValue::from(&arg_string)],
                    )?;
                    let object: JObject = result.l()?;
                    if object.as_raw().is_null() {
                        return Ok("{\"ok\":false,\"error\":\"Empty native response\"}".into());
                    }
                    let string = env.cast_local::<JString>(object)?;
                    string.try_to_string(env)
                })
            })
            .map_err(|error| format!("Android bridge call failed: {error}"))?;

        serde_json::from_str(&text)
            .map_err(|error| format!("Invalid response from Android bridge: {error}: {text}"))
    }
}

impl Platform {
    #[cfg(target_os = "android")]
    pub fn android(app: AndroidApp) -> Self {
        Self::Android(AndroidBridge::new(app))
    }

    pub fn data_dir(&self) -> PathBuf {
        #[cfg(target_os = "android")]
        if let Self::Android(bridge) = self {
            if let Some(path) = bridge.app.internal_data_path() {
                return path;
            }
        }
        std::env::temp_dir().join("minimalauncher-rust")
    }

    pub fn call(&self, method: &str, arg: &str) -> Result<Value, String> {
        match self {
            Self::Desktop => Ok(desktop_response(method)),
            #[cfg(target_os = "android")]
            Self::Android(bridge) => bridge.call(method, arg),
        }
    }

    /// Weather is fetched on a worker thread. The UI thread only receives the
    /// completed JSON value through this channel.
    pub fn spawn_weather(&self) -> Receiver<Value> {
        let (sender, receiver) = mpsc::channel();
        let platform = self.clone();
        thread::spawn(move || {
            let value = platform
                .call("getWeather", "")
                .unwrap_or_else(|error| json!({"ok": false, "error": error}));
            let _ = sender.send(value);
        });
        receiver
    }
}

fn desktop_response(method: &str) -> Value {
    match method {
        "getApps" => json!({
            "apps": [
                {"package": "com.example.camera", "label": "Camera", "icon": ""},
                {"package": "com.example.messages", "label": "Messages", "icon": ""},
                {"package": "com.example.maps", "label": "Maps", "icon": ""},
                {"package": "com.example.music", "label": "Music", "icon": ""},
                {"package": "com.example.photos", "label": "Photos", "icon": ""}
            ],
            "recent": ["com.example.messages", "com.example.maps"]
        }),
        "getBattery" => json!({"level": 82, "charging": false}),
        "getWeather" => json!({
            "ok": true,
            "temperature": 21,
            "condition": "Clear",
            "location": "Demo",
            "wind": 8,
            "humidity": 54
        }),
        "getQuickState" => json!({
            "ok": true,
            "wifi": true,
            "bluetooth": false,
            "dnd": false,
            "flashlight": false,
            "hotspot": false,
            "location": true
        }),
        "getAppVersion" => json!({"ok": true, "version": "3.0.0"}),
        _ => json!({"ok": true}),
    }
}
