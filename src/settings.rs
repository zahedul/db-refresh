//! Choices remembered between app launches, stored as JSON in
//! `~/Library/Application Support/decant/settings.json`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

use dioxus::logger::tracing;
use serde::{Deserialize, Serialize};

use crate::constants::{APP_FOLDER_NAME, LEGACY_APP_FOLDER_NAME, SETTINGS_FILE_NAME};
use crate::database::target::DatabaseTarget;
use crate::format::read_current_epoch_secs;
use crate::local_files::{display_local_path, resolve_default_download_folder};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
// Missing fields fall back to defaults, so adding a setting later does not break old files.
#[serde(default)]
pub struct Settings {
    pub profile: Option<String>,
    pub bucket: String,
    pub folder_prefix: String,
    pub database_targets: Vec<DatabaseTarget>,
    /// `s3://bucket/key` -> local file name. Older entries hold only the key; both are
    /// read and written through `local_copies`.
    pub downloaded_files: BTreeMap<String, String>,
    /// Where dumps are saved; `None` means the default, `~/Downloads`.
    pub custom_download_folder: Option<PathBuf>,
    /// How the Backups list is laid out.
    pub dump_list_view: DumpListView,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DumpListView {
    #[default]
    List,
    Grid,
    Compact,
}

impl DumpListView {
    pub const ALL: [Self; 3] = [Self::List, Self::Grid, Self::Compact];

    pub fn label(self) -> &'static str {
        match self {
            Self::List => "☰ List",
            Self::Grid => "▦ Grid",
            Self::Compact => "≡ Compact",
        }
    }

    /// CSS class on the list, which switches the layout.
    pub fn css_class(self) -> &'static str {
        match self {
            Self::List => "list-view",
            Self::Grid => "grid-view",
            Self::Compact => "compact-view",
        }
    }
}

impl Settings {
    pub fn download_folder(&self) -> PathBuf {
        self.custom_download_folder
            .clone()
            .unwrap_or_else(resolve_default_download_folder)
    }

    pub fn download_path_for(&self, file_name: &str) -> PathBuf {
        self.download_folder().join(file_name)
    }

    /// The local file name a dump was (or will be) saved under.
    pub fn local_file_name(&self, s3_key: &str, s3_file_name: &str) -> String {
        self.downloaded_files
            .get(s3_key)
            .cloned()
            .unwrap_or_else(|| s3_file_name.to_string())
    }
}

/// Settings read at startup, plus what the user should know about them.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedSettings {
    pub settings: Settings,
    /// Set when the saved file could not be read.
    pub warning: Option<String>,
    /// False when saving would overwrite an unreadable file that could not be set aside.
    pub can_autosave: bool,
}

impl LoadedSettings {
    fn without_warning(settings: Settings) -> Self {
        Self {
            settings,
            warning: None,
            can_autosave: true,
        }
    }
}

/// Saved settings, or defaults when there are none yet (or the file is unreadable).
pub fn load_settings() -> LoadedSettings {
    let (Some(current), Some(legacy)) = (
        settings_path(APP_FOLDER_NAME),
        settings_path(LEGACY_APP_FOLDER_NAME),
    ) else {
        return LoadedSettings::without_warning(Settings::default());
    };
    load_settings_from_either(&current, &legacy)
}

fn load_settings_from_either(current: &Path, legacy: &Path) -> LoadedSettings {
    let source = choose_settings_source(current, legacy);
    if source != legacy {
        return load_settings_from(source);
    }
    // The former folder belongs to the older app, so it is only ever read. Saving goes to
    // the current folder, which cannot overwrite it.
    match read_settings(legacy) {
        Ok(settings) => LoadedSettings::without_warning(settings),
        Err(error) => {
            tracing::warn!("Unreadable settings at {}: {error}", legacy.display());
            LoadedSettings {
                settings: Settings::default(),
                warning: Some(format!(
                    "The settings saved by DB Refresh could not be read, so the app started with \
                     defaults. The old file is still at {}.",
                    display_local_path(legacy)
                )),
                can_autosave: true,
            }
        }
    }
}

/// The settings saved under the app's former name, until there are current ones.
fn choose_settings_source<'a>(current: &'a Path, legacy: &'a Path) -> &'a Path {
    // An unreadable folder is an error, not "missing": only a clear "no" may fall back.
    let has_no_current_file = matches!(current.try_exists(), Ok(false));
    if has_no_current_file && legacy.exists() {
        return legacy;
    }
    current
}

fn load_settings_from(path: &Path) -> LoadedSettings {
    let read_error = match read_settings(path) {
        Ok(settings) => return LoadedSettings::without_warning(settings),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return LoadedSettings::without_warning(Settings::default());
        }
        Err(error) => error,
    };
    tracing::warn!("Unreadable settings at {}: {read_error}", path.display());

    // Autosave would replace the file, and with it every saved database.
    let kept_path = path.with_extension(format!("unreadable-{}.json", read_current_epoch_secs()));
    let (warning, can_autosave) = match fs::rename(path, &kept_path) {
        Ok(()) => (
            format!(
                "Your saved settings could not be read, so the app started with defaults. \
                 The old file was kept as {}.",
                display_local_path(&kept_path)
            ),
            true,
        ),
        Err(rename_error) => (
            format!(
                "Your saved settings could not be read or set aside ({rename_error}). \
                 Changes will not be saved until {} is fixed or moved and the app is reopened.",
                display_local_path(path)
            ),
            false,
        ),
    };
    LoadedSettings {
        settings: Settings::default(),
        warning: Some(warning),
        can_autosave,
    }
}

/// Saving is best effort: a failure is logged, the app keeps working with the values in memory.
pub fn save_settings(settings: &Settings) {
    let Some(path) = settings_path(APP_FOLDER_NAME) else {
        tracing::warn!("No home folder; settings are not saved.");
        return;
    };
    if let Err(error) = write_settings(&path, settings) {
        tracing::warn!("Could not save settings to {}: {error}", path.display());
    }
}

/// `~/Library/Application Support/<app folder>/settings.json`
fn settings_path(app_folder_name: &str) -> Option<PathBuf> {
    let home = env::home_dir()?;
    Some(
        home.join("Library")
            .join("Application Support")
            .join(app_folder_name)
            .join(SETTINGS_FILE_NAME),
    )
}

fn read_settings(path: &Path) -> io::Result<Settings> {
    let contents = fs::read_to_string(path)?;
    serde_json::from_str(&contents).map_err(io::Error::other)
}

// Write to a temp file and rename it into place, so a crash mid-write can't leave a
// half-written settings file behind.
fn write_settings(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let contents = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
    let temp_path = path.with_extension("json.tmp");
    fs::write(&temp_path, contents)?;
    fs::rename(&temp_path, path)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn temp_settings_path(test_name: &str) -> PathBuf {
        env::temp_dir()
            .join(format!("decant-{test_name}"))
            .join(SETTINGS_FILE_NAME)
    }

    #[test]
    fn settings_round_trip_through_file() {
        let path = temp_settings_path("round-trip");
        let settings = Settings {
            profile: Some("default".to_string()),
            bucket: "my-backups".to_string(),
            folder_prefix: "backups/prod/".to_string(),
            database_targets: vec![DatabaseTarget {
                id: "target-1".to_string(),
                name: "Production local".to_string(),
                user: "app_user".to_string(),
                database: "prod_app_db".to_string(),
                dump_group: "prod".to_string(),
                ..DatabaseTarget::default()
            }],
            downloaded_files: BTreeMap::from([(
                "backups/2026-11-20.dump".to_string(),
                "prod_2026-11-20.dump".to_string(),
            )]),
            custom_download_folder: Some(PathBuf::from("/Volumes/Backups/dumps")),
            dump_list_view: DumpListView::Grid,
        };

        write_settings(&path, &settings).unwrap();
        assert_eq!(read_settings(&path).unwrap(), settings);

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn local_file_name_prefers_the_name_used_when_downloading() {
        let settings = Settings {
            downloaded_files: BTreeMap::from([(
                "backups/2026.dump".to_string(),
                "prod_2026.dump".to_string(),
            )]),
            ..Settings::default()
        };
        assert_eq!(
            settings.local_file_name("backups/2026.dump", "2026.dump"),
            "prod_2026.dump"
        );
        assert_eq!(
            settings.local_file_name("backups/other.dump", "other.dump"),
            "other.dump"
        );
    }

    #[test]
    fn download_folder_defaults_to_downloads_and_can_be_changed() {
        let mut settings = Settings::default();
        assert_eq!(
            settings.download_folder(),
            resolve_default_download_folder()
        );

        settings.custom_download_folder = Some(PathBuf::from("/Volumes/Backups/dumps"));
        assert_eq!(
            settings.download_path_for("app.dump"),
            PathBuf::from("/Volumes/Backups/dumps/app.dump")
        );
    }

    #[test]
    fn missing_fields_use_defaults() {
        let settings: Settings = serde_json::from_str(r#"{ "bucket": "my-backups" }"#).unwrap();
        assert_eq!(settings.bucket, "my-backups");
        assert_eq!(settings.profile, None);
        assert_eq!(settings.folder_prefix, "");
    }

    fn write_file(path: &Path, contents: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    #[test]
    fn settings_from_the_former_app_name_are_loaded_once() {
        let root = env::temp_dir().join("decant-legacy-settings");
        let _ = fs::remove_dir_all(&root);
        let current = root.join("new").join(SETTINGS_FILE_NAME);
        let legacy = root.join("old").join(SETTINGS_FILE_NAME);
        assert_eq!(choose_settings_source(&current, &legacy), current);

        write_file(&legacy, r#"{ "bucket": "old-bucket" }"#);
        assert_eq!(choose_settings_source(&current, &legacy), legacy);

        write_file(&current, r#"{ "bucket": "new-bucket" }"#);
        assert_eq!(choose_settings_source(&current, &legacy), current);

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn unreadable_former_settings_still_warn() {
        let root = env::temp_dir().join("decant-legacy-unreadable");
        let _ = fs::remove_dir_all(&root);
        let current = root.join("new").join(SETTINGS_FILE_NAME);
        let legacy = root.join("old").join(SETTINGS_FILE_NAME);
        write_file(&legacy, "{ not json");

        let loaded = load_settings_from_either(&current, &legacy);

        assert!(loaded.warning.is_some());
        assert!(!current.exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_file_loads_defaults_without_a_warning() {
        let path = temp_settings_path("missing");
        assert_eq!(
            load_settings_from(&path),
            LoadedSettings::without_warning(Settings::default())
        );
    }

    #[test]
    fn unreadable_file_is_set_aside_unchanged_with_a_warning() {
        let path = temp_settings_path("set-aside");
        let folder = path.parent().unwrap();
        let _ = fs::remove_dir_all(folder);
        fs::create_dir_all(folder).unwrap();
        fs::write(&path, "{ not json").unwrap();

        let loaded = load_settings_from(&path);

        assert_eq!(loaded.settings, Settings::default());
        assert!(loaded.can_autosave);
        let kept_files: Vec<PathBuf> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(kept_files.len(), 1);
        assert_ne!(kept_files[0], path);
        assert_eq!(fs::read_to_string(&kept_files[0]).unwrap(), "{ not json");
        let kept_name = kept_files[0].file_name().unwrap().to_string_lossy();
        assert!(loaded.warning.unwrap().contains(kept_name.as_ref()));

        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn autosave_is_off_when_an_unreadable_file_cannot_be_set_aside() {
        let path = temp_settings_path("read-only");
        let folder = path.parent().unwrap();
        fs::create_dir_all(folder).unwrap();
        fs::write(&path, "{ not json").unwrap();
        // Renaming needs write access to the folder.
        fs::set_permissions(folder, fs::Permissions::from_mode(0o555)).unwrap();

        let loaded = load_settings_from(&path);

        fs::set_permissions(folder, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!loaded.can_autosave);
        assert!(loaded.warning.is_some());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ not json");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn corrupt_file_is_an_error_not_a_panic() {
        let path = temp_settings_path("corrupt");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{ not json").unwrap();

        assert!(read_settings(&path).is_err());

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_former_settings_folder_is_never_changed() {
        let root = env::temp_dir().join("decant-legacy-untouched");
        let _ = fs::remove_dir_all(&root);
        let current = root.join("new").join(SETTINGS_FILE_NAME);
        let legacy = root.join("old").join(SETTINGS_FILE_NAME);
        write_file(&legacy, "{ not json");

        let loaded = load_settings_from_either(&current, &legacy);

        assert!(loaded.warning.is_some());
        assert!(loaded.can_autosave, "saving goes to the new folder");
        assert_eq!(fs::read_to_string(&legacy).unwrap(), "{ not json");
        assert_eq!(fs::read_dir(root.join("old")).unwrap().count(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn options_removed_since_they_were_saved_are_ignored() {
        let settings: Settings =
            serde_json::from_str(r#"{ "bucket": "my-backups", "dump_list_view": "grid" }"#)
                .unwrap();
        assert_eq!(settings.bucket, "my-backups");
    }
}
