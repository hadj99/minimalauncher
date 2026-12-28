use crate::platform::Platform;
use crate::storage::{HabitRecord, Preferences, Store};
use crate::{AppEntry, HabitEntry, MiniLauncher};
use chrono::{Datelike, Duration, Local, NaiveDate, Timelike};
use serde_json::Value;
use slint::{Color, ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel, Weak};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::{Duration as StdDuration, Instant};

const ACTIONS: &[(&str, &str)] = &[
    ("google", "Google"),
    ("playstore", "Play Store"),
    ("browser", "Browser"),
    ("youtube", "YouTube"),
    ("maps", "Maps"),
    ("clock", "Clock"),
    ("settings", "Settings"),
];

#[derive(Clone)]
struct AppRecord {
    package: String,
    label: String,
    icon: Option<PathBuf>,
}

#[derive(Default)]
struct QuickState {
    wifi: bool,
    bluetooth: bool,
    dnd: bool,
    flashlight: bool,
    hotspot: bool,
    location: bool,
}

struct Weather {
    temperature: f32,
    condition: String,
    location: String,
}

impl Default for Weather {
    fn default() -> Self {
        Self {
            temperature: 0.0,
            condition: "Loading weather".into(),
            location: "Weather".into(),
        }
    }
}

struct State {
    store: Store,
    apps: Vec<AppRecord>,
    recent: Vec<String>,
    quick: QuickState,
    weather: Weather,
    weather_rx: Option<Receiver<Value>>,
    last_weather_refresh: Instant,
    last_battery_refresh: Instant,
    last_quick_refresh: Instant,
    status_until: Option<Instant>,
}

impl State {
    fn new(store: Store) -> Self {
        Self {
            store,
            apps: Vec::new(),
            recent: Vec::new(),
            quick: QuickState::default(),
            weather: Weather::default(),
            weather_rx: None,
            last_weather_refresh: Instant::now(),
            last_battery_refresh: Instant::now(),
            last_quick_refresh: Instant::now(),
            status_until: None,
        }
    }
}

#[derive(Clone)]
struct Context {
    ui: Weak<MiniLauncher>,
    state: Rc<RefCell<State>>,
    platform: Platform,
}

impl Context {
    fn new(ui: &MiniLauncher, state: Rc<RefCell<State>>, platform: Platform) -> Self {
        Self {
            ui: ui.as_weak(),
            state,
            platform,
        }
    }

    fn update(&self, f: impl FnOnce(&MiniLauncher, &mut State, &Platform)) {
        if let Some(ui) = self.ui.upgrade() {
            let mut state = self.state.borrow_mut();
            f(&ui, &mut state, &self.platform);
        }
    }

    fn refresh_all(&self) {
        self.update(|ui, state, platform| {
            update_clock(ui, state);
            refresh_apps(ui, state, platform);
            refresh_battery(ui, state, platform);
            refresh_habits(ui, state);
            refresh_quick(ui, state, platform);
            state.last_quick_refresh = Instant::now();
            refresh_slot_ui(ui, state);
            apply_accent_to_ui(ui, &state.store.prefs);
            ui.set_day_color(
                color_from_hex(&state.store.prefs.day_color)
                    .unwrap_or_else(|| Color::from_rgb_u8(255, 255, 255)),
            );
            ui.set_day_color_hex(state.store.prefs.day_color.clone().into());
            ui.set_show_day_progress(state.store.prefs.show_day_progress);
            ui.set_day_thickness(state.store.prefs.day_thickness);
            ui.set_day_start_label(minutes_label(state.store.prefs.day_start).into());
            ui.set_day_end_label(minutes_label(state.store.prefs.day_end).into());
            ui.set_focus_on(state.store.prefs.focus);
            state.weather_rx = Some(platform.spawn_weather());
            state.last_weather_refresh = Instant::now();
        });
    }

    fn tick(&self) {
        self.update(|ui, state, platform| {
            #[cfg(target_os = "android")]
            if crate::take_resume_requested() {
                refresh_apps(ui, state, platform);
                refresh_quick(ui, state, platform);
                refresh_habits(ui, state);
            }
            update_clock(ui, state);
            if state.last_battery_refresh.elapsed() > StdDuration::from_secs(60) {
                refresh_battery(ui, state, platform);
                state.last_battery_refresh = Instant::now();
            }
            // Some quick settings (notably the camera torch) complete
            // asynchronously on Android, so keep their state fresh.
            if state.last_quick_refresh.elapsed() > StdDuration::from_secs(5) {
                refresh_quick(ui, state, platform);
                state.last_quick_refresh = Instant::now();
            }
            poll_weather(ui, state, platform);
            update_status(ui, state);
        });
    }

    fn open_app(&self, package: String) {
        self.update(|ui, _state, platform| {
            let result = platform.call("launchApp", &package);
            let message = match result {
                Ok(value) if value.get("ok").and_then(Value::as_bool) == Some(false) => value
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Could not open app")
                    .to_string(),
                Ok(_) => format!("Opening {package}"),
                Err(error) => error,
            };
            set_status(ui, _state, message);
        });
    }

    fn toggle_favorite(&self, package: String) {
        self.update(|ui, state, _platform| {
            let favorites = &mut state.store.prefs.favorites;
            if let Some(index) = favorites.iter().position(|item| item == &package) {
                favorites.remove(index);
            } else {
                favorites.push(package.clone());
            }
            state.store.save_preferences();
            rebuild_app_models(ui, state);
        });
    }

    fn quick_toggled(&self, name: String) {
        self.update(|ui, state, platform| {
            let current = match name.as_str() {
                "wifi" => state.quick.wifi,
                "bluetooth" => state.quick.bluetooth,
                "dnd" => state.quick.dnd,
                "flashlight" => state.quick.flashlight,
                "hotspot" => state.quick.hotspot,
                "location" => state.quick.location,
                _ => false,
            };
            let enabled = !current;
            let argument = serde_json::json!({"name": name, "enabled": enabled}).to_string();
            match platform.call("setQuickToggle", &argument) {
                Ok(value) => {
                    let ok = value.get("ok").and_then(Value::as_bool).unwrap_or(false);
                    let message = value
                        .get("message")
                        .or_else(|| value.get("error"))
                        .and_then(Value::as_str)
                        .unwrap_or(if ok {
                            "Quick setting updated"
                        } else {
                            "Android could not change this setting"
                        })
                        .to_string();
                    set_status(ui, state, message);
                }
                Err(error) => set_status(ui, state, error),
            }
            refresh_quick(ui, state, platform);
        });
    }

    fn focus_toggled(&self) {
        self.update(|ui, state, platform| {
            let enabled = !state.store.prefs.focus;
            let argument = serde_json::json!({"name": "dnd", "enabled": enabled}).to_string();
            match platform.call("setQuickToggle", &argument) {
                Ok(value) if value.get("ok").and_then(Value::as_bool) == Some(false) => {
                    set_status(
                        ui,
                        state,
                        value
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("Could not change focus mode"),
                    );
                }
                Ok(_) => {
                    state.store.prefs.focus = enabled;
                    state.store.save_preferences();
                    ui.set_focus_on(enabled);
                    set_status(
                        ui,
                        state,
                        if enabled {
                            "Focus mode on"
                        } else {
                            "Focus mode off"
                        },
                    );
                }
                Err(error) => set_status(ui, state, error),
            }
            refresh_quick(ui, state, platform);
        });
    }

    fn add_habit(&self, name: String) {
        self.update(|ui, state, _platform| {
            if name.trim().is_empty() {
                set_status(ui, state, "Enter a habit name first");
                return;
            }
            state.store.add_habit(&name);
            ui.set_new_habit_name("".into());
            refresh_habits(ui, state);
            set_status(ui, state, "Habit added");
        });
    }

    fn toggle_habit(&self, id: String, day: i32) {
        self.update(|ui, state, _platform| {
            let today = Local::now().date_naive();
            let monday = monday_of(today);
            let date = (monday + Duration::days(day as i64)).to_string();
            state.store.toggle_habit(&id, &date);
            refresh_habits(ui, state);
        });
    }

    fn delete_habit(&self, id: String) {
        self.update(|ui, state, _platform| {
            state.store.delete_habit(&id);
            refresh_habits(ui, state);
        });
    }

    fn run_action(&self, slot: i32, query: String) {
        self.update(|ui, state, platform| {
            let Some(index) = usize::try_from(slot).ok().filter(|index| *index < 3) else {
                return;
            };
            let assignment = state.store.prefs.slots[index].clone();
            let (is_app, value) = parse_assignment(&assignment);
            let result = if is_app {
                platform.call("launchApp", &value)
            } else {
                let argument = serde_json::json!({"action": value, "query": query}).to_string();
                platform.call("runAction", &argument)
            };
            match result {
                Ok(response) if response.get("ok").and_then(Value::as_bool) == Some(false) => {
                    set_status(
                        ui,
                        state,
                        response
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("Action unavailable"),
                    );
                }
                Ok(_) => set_status(ui, state, "Action sent"),
                Err(error) => set_status(ui, state, error),
            }
        });
    }

    fn search_changed(&self) {
        self.update(|ui, state, _platform| rebuild_app_models(ui, state));
    }

    fn set_accent(&self, color: Color) {
        self.update(|ui, state, _platform| {
            apply_accent(ui, state, color);
        });
    }

    fn apply_hex(&self, hex: String) {
        self.update(|ui, state, _platform| {
            if let Some(color) = color_from_hex(&hex) {
                apply_accent(ui, state, color);
            } else {
                set_status(ui, state, "Use a hex color such as #ff453a");
            }
        });
    }

    fn apply_rgb(&self) {
        self.update(|ui, state, _platform| {
            let color = Color::from_rgb_u8(
                ui.get_accent_red().round().clamp(0.0, 255.0) as u8,
                ui.get_accent_green().round().clamp(0.0, 255.0) as u8,
                ui.get_accent_blue().round().clamp(0.0, 255.0) as u8,
            );
            apply_accent(ui, state, color);
        });
    }

    fn toggle_day_progress(&self) {
        self.update(|ui, state, _platform| {
            let enabled = !ui.get_show_day_progress();
            state.store.prefs.show_day_progress = enabled;
            ui.set_show_day_progress(enabled);
            state.store.save_preferences();
            update_clock(ui, state);
        });
    }

    fn adjust_day_start(&self, delta: i32) {
        self.update(|ui, state, _platform| {
            state.store.prefs.day_start = (state.store.prefs.day_start + delta).rem_euclid(1440);
            ui.set_day_start_label(minutes_label(state.store.prefs.day_start).into());
            state.store.save_preferences();
            update_clock(ui, state);
        });
    }

    fn adjust_day_end(&self, delta: i32) {
        self.update(|ui, state, _platform| {
            state.store.prefs.day_end = (state.store.prefs.day_end + delta).rem_euclid(1440);
            ui.set_day_end_label(minutes_label(state.store.prefs.day_end).into());
            state.store.save_preferences();
            update_clock(ui, state);
        });
    }

    fn set_day_color(&self, color: Color) {
        self.update(|ui, state, _platform| {
            state.store.prefs.day_color = color_to_hex(color);
            ui.set_day_color(color);
            ui.set_day_color_hex(color_to_hex(color).into());
            state.store.save_preferences();
        });
    }

    fn apply_day_hex(&self, hex: String) {
        self.update(|ui, state, _platform| {
            if let Some(color) = color_from_hex(&hex) {
                state.store.prefs.day_color = color_to_hex(color);
                ui.set_day_color(color);
                ui.set_day_color_hex(color_to_hex(color).into());
                state.store.save_preferences();
            } else {
                set_status(ui, state, "Use a hex color such as #ffffff");
            }
        });
    }

    fn set_day_thickness(&self, value: f32) {
        self.update(|ui, state, _platform| {
            let value = value.clamp(2.0, 12.0);
            state.store.prefs.day_thickness = value;
            ui.set_day_thickness(value);
            state.store.save_preferences();
        });
    }

    fn cycle_slot(&self, slot: i32, direction: i32) {
        self.update(|ui, state, _platform| {
            let Some(index) = usize::try_from(slot).ok().filter(|index| *index < 3) else {
                return;
            };
            let current = state.store.prefs.slots[index].clone();
            let (is_app, value) = parse_assignment(&current);
            let options: Vec<String> = if is_app {
                state.apps.iter().map(|app| app.package.clone()).collect()
            } else {
                ACTIONS.iter().map(|action| action.0.to_string()).collect()
            };
            if options.is_empty() {
                set_status(ui, state, "No apps are available");
                return;
            }
            let position = options.iter().position(|item| item == &value).unwrap_or(0);
            let next = (position as i32 + direction).rem_euclid(options.len() as i32) as usize;
            state.store.prefs.slots[index] = format!(
                "{}:{}",
                if is_app { "app" } else { "action" },
                options[next]
            );
            state.store.save_preferences();
            refresh_slot_ui(ui, state);
        });
    }

    fn set_slot_kind(&self, slot: i32, kind: i32) {
        self.update(|ui, state, _platform| {
            let Some(index) = usize::try_from(slot).ok().filter(|index| *index < 3) else {
                return;
            };
            let value = if kind == 0 {
                state.apps.first().map(|app| app.package.clone())
            } else {
                ACTIONS.first().map(|action| action.0.to_string())
            };
            if let Some(value) = value {
                state.store.prefs.slots[index] =
                    format!("{}:{}", if kind == 0 { "app" } else { "action" }, value);
                state.store.save_preferences();
                refresh_slot_ui(ui, state);
            } else {
                set_status(ui, state, "No apps are available");
            }
        });
    }

    fn open_wallpaper(&self) {
        self.system_command("setWallpaper", "Wallpaper requested");
    }

    fn change_launcher(&self) {
        self.system_command("changeLauncher", "Home settings opened");
    }

    fn open_app_settings(&self) {
        self.system_command("openAppSettings", "App settings opened");
    }

    fn open_system_settings(&self) {
        self.system_command("openSystemSettings", "System settings opened");
    }

    fn expand_notifications(&self) {
        self.system_command("expandNotifications", "Notification shade requested");
    }

    fn system_command(&self, command: &str, success: &str) {
        self.update(|ui, state, platform| {
            let message = match platform.call(command, "") {
                Ok(value) if value.get("ok").and_then(Value::as_bool) == Some(false) => value
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Android action unavailable")
                    .to_string(),
                Ok(_) => success.to_string(),
                Err(error) => error,
            };
            set_status(ui, state, message);
        });
    }
}

pub(crate) fn run(platform: Platform) -> Result<(), slint::PlatformError> {
    let store = Store::load(platform.data_dir());
    let ui = MiniLauncher::new()?;
    let state = Rc::new(RefCell::new(State::new(store)));
    let context = Context::new(&ui, state, platform);
    context.refresh_all();
    install_callbacks(&ui, &context);

    let tick_context = context.clone();
    let clock_timer = Timer::default();
    clock_timer.start(
        TimerMode::Repeated,
        StdDuration::from_secs(1),
        move || tick_context.tick(),
    );

    ui.run()
}

pub fn run_desktop() -> Result<(), slint::PlatformError> {
    run(Platform::Desktop)
}

#[cfg(target_os = "android")]
pub(crate) fn run_android(app: slint::android::AndroidApp) -> Result<(), slint::PlatformError> {
    run(Platform::android(app))
}

fn install_callbacks(ui: &MiniLauncher, context: &Context) {
    macro_rules! callback {
        ($name:ident, $method:ident, $arg:ty) => {{
            let context = context.clone();
            ui.$name(move |value: $arg| context.$method(value));
        }};
    }
    macro_rules! string_callback {
        ($name:ident, $method:ident) => {{
            let context = context.clone();
            ui.$name(move |value: SharedString| context.$method(value.to_string()));
        }};
    }
    macro_rules! simple_callback {
        ($name:ident, $method:ident) => {{
            let context = context.clone();
            ui.$name(move || context.$method());
        }};
    }

    string_callback!(on_open_app, open_app);
    string_callback!(on_toggle_favorite, toggle_favorite);
    string_callback!(on_quick_toggled, quick_toggled);
    simple_callback!(on_focus_toggled, focus_toggled);
    string_callback!(on_add_habit, add_habit);
    string_callback!(on_apply_hex, apply_hex);
    callback!(on_set_accent, set_accent, Color);
    simple_callback!(on_apply_rgb, apply_rgb);
    simple_callback!(on_toggle_day_progress, toggle_day_progress);
    callback!(on_adjust_day_start, adjust_day_start, i32);
    callback!(on_adjust_day_end, adjust_day_end, i32);
    callback!(on_set_day_color, set_day_color, Color);
    string_callback!(on_apply_day_hex, apply_day_hex);
    callback!(on_set_day_thickness, set_day_thickness, f32);
    simple_callback!(on_open_wallpaper, open_wallpaper);
    simple_callback!(on_change_launcher, change_launcher);
    simple_callback!(on_open_app_settings, open_app_settings);
    simple_callback!(on_open_system_settings, open_system_settings);
    simple_callback!(on_expand_notifications, expand_notifications);

    // Callbacks with two or more arguments need their own adapters. Each
    // registration has its own scope so the original context remains usable.
    {
        let context = context.clone();
        ui.on_toggle_habit(move |id, day| context.toggle_habit(id.to_string(), day));
    }
    {
        let context = context.clone();
        ui.on_delete_habit(move |id| context.delete_habit(id.to_string()));
    }
    {
        let context = context.clone();
        ui.on_run_action(move |slot, query| context.run_action(slot, query.to_string()));
    }
    {
        let context = context.clone();
        ui.on_search_changed(move |_query| context.search_changed());
    }
    {
        let context = context.clone();
        ui.on_cycle_slot(move |slot, direction| context.cycle_slot(slot, direction));
    }
    {
        let context = context.clone();
        ui.on_set_slot_kind(move |slot, kind| context.set_slot_kind(slot, kind));
    }
}

fn update_clock(ui: &MiniLauncher, state: &State) {
    let now = Local::now();
    ui.set_clock_text(now.format("%H:%M").to_string().into());
    ui.set_weekday_text(now.format("%A").to_string().to_uppercase().into());
    ui.set_date_text(now.format("%d %b %Y").to_string().into());
    let current = now.hour() as i32 * 60 + now.minute() as i32;
    ui.set_day_progress(day_progress(current, &state.store.prefs));
}

fn day_progress(current: i32, prefs: &Preferences) -> f32 {
    let start = prefs.day_start.rem_euclid(1440);
    let end = prefs.day_end.rem_euclid(1440);
    let (start, end, current) = if end > start {
        (start, end, current)
    } else {
        let end = if end <= start { end + 1440 } else { end };
        let current = if current < start {
            current + 1440
        } else {
            current
        };
        (start, end, current)
    };
    if end <= start {
        return 0.0;
    }
    ((current - start) as f32 / (end - start) as f32).clamp(0.0, 1.0)
}

fn refresh_apps(ui: &MiniLauncher, state: &mut State, platform: &Platform) {
    match platform.call("getApps", "") {
        Ok(value) => {
            if value.get("ok").and_then(Value::as_bool) == Some(false) {
                set_status(
                    ui,
                    state,
                    value
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("Could not read installed apps"),
                );
            } else {
                state.apps = parse_apps(&value);
                state.recent = value
                    .get("recent")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
            }
        }
        Err(error) => set_status(ui, state, error),
    }
    rebuild_app_models(ui, state);
    refresh_slot_ui(ui, state);
}

fn parse_apps(value: &Value) -> Vec<AppRecord> {
    value
        .get("apps")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let package = item.get("package")?.as_str()?.to_string();
                    let label = item
                        .get("label")
                        .and_then(Value::as_str)
                        .unwrap_or(&package)
                        .to_string();
                    let icon = item
                        .get("icon")
                        .and_then(Value::as_str)
                        .filter(|path| !path.is_empty())
                        .map(PathBuf::from);
                    Some(AppRecord {
                        package,
                        label,
                        icon,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn rebuild_app_models(ui: &MiniLauncher, state: &State) {
    let favorites = &state.store.prefs.favorites;
    let favorite_entries = state
        .apps
        .iter()
        .filter(|app| favorites.contains(&app.package))
        .take(4)
        .map(|app| app_entry(app, true))
        .collect();
    let recent_entries = state
        .recent
        .iter()
        .filter_map(|package| state.apps.iter().find(|app| &app.package == package))
        .take(4)
        .map(|app| app_entry(app, favorites.contains(&app.package)))
        .collect();
    let query = ui.get_search_query().as_str().to_lowercase();
    let visible_entries = state
        .apps
        .iter()
        .filter(|app| {
            query.is_empty()
                || app.label.to_lowercase().contains(&query)
                || app.package.to_lowercase().contains(&query)
        })
        .map(|app| app_entry(app, favorites.contains(&app.package)))
        .collect();
    ui.set_favorite_apps(into_model(favorite_entries));
    ui.set_recent_apps(into_model(recent_entries));
    ui.set_apps(into_model(visible_entries));
}

fn app_icon(app: &AppRecord) -> slint::Image {
    app.icon
        .as_ref()
        .and_then(|path| slint::Image::load_from_path(path).ok())
        .unwrap_or_default()
}

fn app_entry(app: &AppRecord, favorite: bool) -> AppEntry {
    AppEntry {
        package_name: app.package.clone().into(),
        label: app.label.clone().into(),
        icon: app_icon(app),
        favorite,
    }
}

fn into_model<T: Clone + 'static>(values: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(values))
}

fn refresh_habits(ui: &MiniLauncher, state: &State) {
    let today = Local::now().date_naive();
    let monday = monday_of(today);
    let entries = state
        .store
        .habits
        .iter()
        .map(|habit| habit_entry(habit, monday, today))
        .collect();
    ui.set_habits(into_model(entries));
    update_habit_ring(ui, state);
}

fn habit_entry(habit: &HabitRecord, monday: NaiveDate, today: NaiveDate) -> HabitEntry {
    let done = |day: i64| {
        habit
            .completions
            .contains(&(monday + Duration::days(day)).to_string())
    };
    HabitEntry {
        id: habit.id.clone().into(),
        name: habit.name.clone().into(),
        streak: streak(habit, today) as i32,
        mon: done(0),
        tue: done(1),
        wed: done(2),
        thu: done(3),
        fri: done(4),
        sat: done(5),
        sun: done(6),
    }
}

fn streak(habit: &HabitRecord, today: NaiveDate) -> usize {
    let mut cursor = today;
    if !habit.completions.contains(&cursor.to_string()) {
        cursor = cursor - Duration::days(1);
    }
    let mut count = 0;
    while habit.completions.contains(&cursor.to_string()) && count < 3660 {
        count += 1;
        cursor = cursor - Duration::days(1);
    }
    count
}

fn update_habit_ring(ui: &MiniLauncher, state: &State) {
    let today = Local::now().date_naive().to_string();
    let completed = state
        .store
        .habits
        .iter()
        .filter(|habit| habit.completions.contains(&today))
        .count();
    let total = state.store.habits.len();
    let percent = if total == 0 {
        0
    } else {
        completed * 100 / total
    };
    ui.set_habit_label(format!("{percent}%").into());
    ui.set_habit_progress(percent as f32 / 100.0);
}

fn refresh_battery(ui: &MiniLauncher, state: &mut State, platform: &Platform) {
    if let Ok(value) = platform.call("getBattery", "") {
        if value.get("ok").and_then(Value::as_bool) == Some(false) {
            set_status(
                ui,
                state,
                value
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Battery status unavailable"),
            );
        } else {
            let level = value.get("level").and_then(Value::as_i64).unwrap_or(0);
            let charging = value
                .get("charging")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            ui.set_battery_text(format!("{}%{}", level, if charging { "+" } else { "" }).into());
        }
    } else {
        set_status(ui, state, "Battery status unavailable");
    }
}

fn refresh_quick(ui: &MiniLauncher, state: &mut State, platform: &Platform) {
    match platform.call("getQuickState", "") {
        Ok(value) => {
            if value.get("ok").and_then(Value::as_bool) == Some(false) {
                set_status(
                    ui,
                    state,
                    value
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("Could not read quick settings"),
                );
                return;
            }
            state.quick = QuickState {
                wifi: bool_field(&value, "wifi"),
                bluetooth: bool_field(&value, "bluetooth"),
                dnd: bool_field(&value, "dnd"),
                flashlight: bool_field(&value, "flashlight"),
                hotspot: bool_field(&value, "hotspot"),
                location: bool_field(&value, "location"),
            };
            ui.set_wifi_on(state.quick.wifi);
            ui.set_bluetooth_on(state.quick.bluetooth);
            ui.set_dnd_on(state.quick.dnd);
            ui.set_flashlight_on(state.quick.flashlight);
            ui.set_hotspot_on(state.quick.hotspot);
            ui.set_location_on(state.quick.location);
        }
        Err(error) => set_status(ui, state, error),
    }
}

fn bool_field(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn poll_weather(ui: &MiniLauncher, state: &mut State, platform: &Platform) {
    // Take the receiver out before touching the rest of State. Besides making
    // the borrow explicit, this lets us put it back only when the request is
    // still pending.
    let received = match state.weather_rx.take() {
        Some(receiver) => match receiver.try_recv() {
            Ok(value) => Some(value),
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                state.weather_rx = Some(receiver);
                None
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        },
        None => None,
    };
    if let Some(value) = received {
        let failed = value.get("ok").and_then(Value::as_bool) == Some(false);
        state.weather = parse_weather(&value);
        ui.set_weather_text(if failed {
            "--°".into()
        } else {
            format!("{:.0}°", state.weather.temperature).into()
        });
        ui.set_weather_condition(state.weather.condition.clone().into());
        ui.set_weather_location(state.weather.location.clone().into());
        state.last_weather_refresh = Instant::now();
    }
    if state.weather_rx.is_none()
        || state.last_weather_refresh.elapsed() > StdDuration::from_secs(1800)
    {
        state.weather_rx = Some(platform.spawn_weather());
        state.last_weather_refresh = Instant::now();
    }
}

fn parse_weather(value: &Value) -> Weather {
    let failed = value.get("ok").and_then(Value::as_bool) == Some(false);
    Weather {
        temperature: value
            .get("temperature")
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32,
        condition: if failed {
            value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Weather unavailable")
                .to_string()
        } else {
            value
                .get("condition")
                .and_then(Value::as_str)
                .unwrap_or("Weather unavailable")
                .to_string()
        },
        location: value
            .get("location")
            .and_then(Value::as_str)
            .unwrap_or("Weather")
            .to_string(),
    }
}

fn refresh_slot_ui(ui: &MiniLauncher, state: &State) {
    for slot in 0..3 {
        let (is_app, value) = parse_assignment(&state.store.prefs.slots[slot]);
        let app = if is_app {
            state.apps.iter().find(|app| app.package == value)
        } else {
            None
        };
        let label = if let Some(app) = app {
            app.label.clone()
        } else if is_app {
            value.clone()
        } else {
            ACTIONS
                .iter()
                .find(|action| action.0 == value.as_str())
                .map(|action| action.1.to_string())
                .unwrap_or_else(|| value.clone())
        };
        // Action icons are selected in Slint from the action label. App slots
        // use the icon exported by Android's PackageManager instead.
        let icon = app.map(app_icon).unwrap_or_default();
        match slot {
            0 => {
                ui.set_slot_0_label(label.into());
                ui.set_slot_0_kind(if is_app { 0 } else { 1 });
                ui.set_slot_0_icon(icon);
            }
            1 => {
                ui.set_slot_1_label(label.into());
                ui.set_slot_1_kind(if is_app { 0 } else { 1 });
                ui.set_slot_1_icon(icon);
            }
            _ => {
                ui.set_slot_2_label(label.into());
                ui.set_slot_2_kind(if is_app { 0 } else { 1 });
                ui.set_slot_2_icon(icon);
            }
        }
    }
}

fn parse_assignment(assignment: &str) -> (bool, String) {
    if let Some(value) = assignment.strip_prefix("app:") {
        (true, value.to_string())
    } else if let Some(value) = assignment.strip_prefix("action:") {
        (false, value.to_string())
    } else {
        (false, assignment.to_string())
    }
}

fn apply_accent_to_ui(ui: &MiniLauncher, prefs: &Preferences) {
    if let Some(color) = color_from_hex(&prefs.accent) {
        set_accent_properties(ui, color);
    }
}

fn apply_accent(ui: &MiniLauncher, state: &mut State, color: Color) {
    state.store.prefs.accent = color_to_hex(color);
    state.store.save_preferences();
    set_accent_properties(ui, color);
}

fn set_accent_properties(ui: &MiniLauncher, color: Color) {
    let rgba = color.to_argb_u8();
    ui.set_accent_color(color);
    ui.set_accent_red(rgba.red as f32);
    ui.set_accent_green(rgba.green as f32);
    ui.set_accent_blue(rgba.blue as f32);
    ui.set_custom_color(color_to_hex(color).into());
}

fn color_from_hex(hex: &str) -> Option<Color> {
    let value = hex.trim().trim_start_matches('#');
    if !value.is_ascii() {
        return None;
    }
    let expand = |c: char| c.to_digit(16).map(|v| (v * 17) as u8);
    let byte = |s: &str| u8::from_str_radix(s, 16).ok();
    match value.len() {
        3 => {
            let mut chars = value.chars();
            Some(Color::from_rgb_u8(
                expand(chars.next()?)?,
                expand(chars.next()?)?,
                expand(chars.next()?)?,
            ))
        }
        6 => Some(Color::from_rgb_u8(
            byte(&value[0..2])?,
            byte(&value[2..4])?,
            byte(&value[4..6])?,
        )),
        _ => None,
    }
}

fn color_to_hex(color: Color) -> String {
    let rgba = color.to_argb_u8();
    format!(
        "#{:02x}{:02x}{:02x}",
        rgba.red, rgba.green, rgba.blue
    )
}

fn minutes_label(minutes: i32) -> String {
    let minutes = minutes.rem_euclid(1440);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn monday_of(date: NaiveDate) -> NaiveDate {
    date - Duration::days(date.weekday().num_days_from_monday() as i64)
}

fn set_status(ui: &MiniLauncher, state: &mut State, message: impl Into<String>) {
    let message: String = message.into();
    ui.set_status_text(message.into());
    state.status_until = Some(Instant::now() + StdDuration::from_secs(3));
}

fn update_status(ui: &MiniLauncher, state: &State) {
    if state
        .status_until
        .map(|until| Instant::now() >= until)
        .unwrap_or(false)
    {
        ui.set_status_text("".into());
    }
}
