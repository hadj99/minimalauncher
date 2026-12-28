# Mini Launcher

Mini Launcher is a minimal Android home screen written in **Rust** with a **Slint** interface. Flutter and Dart are no longer used. A small Kotlin layer is limited to Android launcher, application-list, and system APIs.

## Features

- Three swipeable screens: Quick Settings/status, home, and habit tracking.
- Zen Dots dot-matrix clock and numeric displays with Space Grotesk for text.
- Home clock with a configurable sunrise-to-sunset day-progress bar.
- Black-and-white battery, weather, and daily-habit widgets below the clock.
- Daily habits with streaks and a Monday-to-Sunday completion grid.
- Five Nothing-style accent presets plus a custom RGB/hex color picker.
- Quick Settings for Wi-Fi, Bluetooth, Do Not Disturb, flashlight, hotspot, and location.
- Weather and focus mode remain available on the left screen alongside the top icons.
- An app drawer with search and three customizable slots. Each slot can launch an installed app or run a quick action such as Google, Play Store, browser, YouTube, Maps, Clock, or Settings.
- Persistent preferences and habits in the app's private data directory.

## Project layout

- `src/` — Rust application state, persistence, weather polling, and Android entry point.
- `ui/` — Slint screens, reusable widgets, fonts references, and icons.
- `kotlin/` — the small Android/JNI facade and `NativeActivity` subclass.
- `android-res/` — adaptive launcher icon resources.
- `rust-assets/` — the bundled monochrome wallpaper.
- `fonts/` — ZenDots and Space Grotesk font files.

## Build requirements

- Rust 1.95 or newer (required by Slint 1.19.1).
- Android SDK, Android NDK, and a JDK.
- Kotlin compiler available through `KOTLIN_HOME`.
- [`cargo-apk2`](https://github.com/mzdk100/cargo-apk2).
- The Rust `aarch64-linux-android` target.

Set `ANDROID_HOME` (or the NDK environment variables expected by `cargo-apk2`) and install the target with `rustup target add aarch64-linux-android`.

### Desktop preview

```sh
cargo run
```

The desktop build uses demonstration app, battery, weather, and quick-setting data.

### Android APK

```sh
cargo apk2 build --release --lib
```

The packaged APK is written below `target/release/apk/`. The manifest metadata in `Cargo.toml` defines the `com.manbir.minimalauncher` package, the `MAIN`/`HOME` launcher intent filters, permissions, assets, resources, and Kotlin sources.

## Android behavior and permissions

Android restricts some quick settings for third-party launchers. Wi-Fi, Bluetooth, hotspot, location, and Do Not Disturb may open the appropriate system settings instead of changing state directly. Flashlight uses the camera torch API and requires camera permission. Weather uses Open-Meteo and the device's last known location; location permission is required when no location is available. Recent-app history uses Android Usage Stats when that access is available.

Preferences are stored in `preferences.json`; habits and their completion dates are stored in `habits.json`.

## License

See `LICENSE`.
