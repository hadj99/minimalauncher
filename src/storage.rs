use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub accent: String,
    pub day_color: String,
    pub show_day_progress: bool,
    pub day_start: i32,
    pub day_end: i32,
    pub day_thickness: f32,
    pub slots: [String; 3],
    pub focus: bool,
    pub favorites: Vec<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            accent: "#ff453a".into(),
            day_color: "#ffffff".into(),
            show_day_progress: true,
            day_start: 5 * 60,
            day_end: 22 * 60,
            day_thickness: 4.0,
            slots: [
                "action:google".into(),
                "action:playstore".into(),
                "action:browser".into(),
            ],
            focus: false,
            favorites: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HabitRecord {
    pub id: String,
    pub name: String,
    pub completions: BTreeSet<String>,
}

pub struct Store {
    pub dir: PathBuf,
    pub prefs: Preferences,
    pub habits: Vec<HabitRecord>,
}

impl Store {
    pub fn load(dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&dir);
        let prefs = read_json(&dir.join("preferences.json")).unwrap_or_default();
        let habits = read_json(&dir.join("habits.json")).unwrap_or_else(default_habits);
        Self { dir, prefs, habits }
    }

    pub fn save_preferences(&self) {
        let _ = write_json(&self.dir.join("preferences.json"), &self.prefs);
    }

    pub fn save_habits(&self) {
        let _ = write_json(&self.dir.join("habits.json"), &self.habits);
    }

    pub fn add_habit(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let id = format!("habit-{nonce}");
        self.habits.push(HabitRecord {
            id,
            name: name.to_string(),
            completions: BTreeSet::new(),
        });
        self.save_habits();
    }

    pub fn delete_habit(&mut self, id: &str) {
        self.habits.retain(|habit| habit.id != id);
        self.save_habits();
    }

    pub fn toggle_habit(&mut self, id: &str, date: &str) {
        if let Some(habit) = self.habits.iter_mut().find(|habit| habit.id == id) {
            if !habit.completions.remove(date) {
                habit.completions.insert(date.to_string());
            }
            self.save_habits();
        }
    }
}

fn default_habits() -> Vec<HabitRecord> {
    ["Read", "Move", "Meditate"]
        .into_iter()
        .map(|name| HabitRecord {
            id: name.to_lowercase(),
            name: name.into(),
            completions: BTreeSet::new(),
        })
        .collect()
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let data = fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let data = serde_json::to_vec_pretty(value)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, data)?;
    fs::rename(temporary, path)
}
