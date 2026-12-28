pub mod app;
mod platform;
mod storage;

slint::include_modules!();

#[cfg(target_os = "android")]
use slint::android::android_activity::{MainEvent, PollEvent};
#[cfg(target_os = "android")]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(target_os = "android")]
static RESUME_REQUESTED: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "android")]
pub(crate) fn take_resume_requested() -> bool {
    RESUME_REQUESTED.swap(false, Ordering::SeqCst)
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default().with_max_level(log::LevelFilter::Info),
    );

    slint::android::init_with_event_listener(app.clone(), |event| {
        if let PollEvent::Main(main_event) = event {
            match main_event {
                MainEvent::Start | MainEvent::Resume { .. } => {
                    RESUME_REQUESTED.store(true, Ordering::SeqCst);
                }
                MainEvent::SaveState { .. } => {
                    // Preferences and habits are written synchronously on change.
                }
                _ => {}
            }
        }
    })
    .expect("failed to initialize the Slint Android platform");

    if let Err(error) = app::run_android(app) {
        log::error!("Mini Launcher stopped: {error}");
    }
}
