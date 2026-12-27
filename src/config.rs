//! User settings, stored as a plain `key=value` file in `%LOCALAPPDATA%\Tilework\config.ini`.
//! Unknown keys and broken lines are ignored so an old or hand-edited file never stops the app.

use crate::hotkeys::{self, Binding, Bindings, ACTIONS};
use std::path::{Path, PathBuf};

/// The process that hosts the windows of Store apps. It stands for all of them, so it is never
/// offered or accepted as an exception.
pub(crate) fn is_store_host(exe: &str) -> bool { exe.eq_ignore_ascii_case("ApplicationFrameHost.exe") }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// Hovering a tiled window for `focus_delay_ms` gives it the keyboard focus.
    pub focus_follows_mouse: bool,
    pub focus_delay_ms: u64,
    /// Smallest zone a window may be squeezed into (keeps part of the title bar grabbable).
    pub min_zone_width: i32,
    pub min_zone_height: i32,
    pub verbose_log: bool,
    /// Look for new releases in the background (at most once a day).
    pub check_updates: bool,
    /// Width of the accent frame around the focused window (pixels).
    pub border_width: i32,
    /// Program file names that are never tiled.
    pub excluded: Vec<String>,
    /// Keyboard shortcut of every action.
    pub hotkeys: Bindings,
}

impl Default for Config {
    fn default() -> Self {
        Self { focus_follows_mouse: true, focus_delay_ms: 300, min_zone_width: 260, min_zone_height: 160, verbose_log: false, check_updates: true, border_width: 2, excluded: Vec::new(), hotkeys: hotkeys::default_bindings() }
    }
}

impl Config {
    /// Returns the config path when Windows supplied a usable local app-data directory.
    pub fn path() -> Option<PathBuf> {
        // Test builds never see the user's own settings folder.
        #[cfg(test)]
        { crate::seam::with(|s| s.config.clone()) }
        #[cfg(not(test))]
        { config_path(std::env::var_os("LOCALAPPDATA")) }
    }

    pub fn parse(text: &str) -> Self {
        let mut c = Self::default();
        // Notepad and other editors may save UTF-8 with a byte order mark.
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.trim();
            if line.starts_with('#') || line.starts_with(';') { continue; }
            let Some((k, v)) = line.split_once('=') else { continue };
            c.apply(k.trim(), v.trim());
        }
        c
    }

    /// Takes one `key=value` pair; unreadable values keep what is there.
    pub fn apply(&mut self, k: &str, v: &str) {
        let c = self;
        match k {
            "focus_follows_mouse" => if let Ok(b) = v.parse() { c.focus_follows_mouse = b; },
            "focus_delay_ms" => if let Ok(n) = v.parse::<u64>() { c.focus_delay_ms = n.clamp(50, 5000); },
            "min_zone_width" => if let Ok(n) = v.parse::<i32>() { c.min_zone_width = n.clamp(80, 1000); },
            "min_zone_height" => if let Ok(n) = v.parse::<i32>() { c.min_zone_height = n.clamp(60, 1000); },
            "verbose_log" => if let Ok(b) = v.parse() { c.verbose_log = b; },
            "check_updates" => if let Ok(b) = v.parse() { c.check_updates = b; },
            "border_width" => if let Ok(n) = v.parse::<i32>() { c.border_width = n.clamp(1, 10); },
            "excluded_programs" => c.excluded = v.split('|').map(str::trim).filter(|s| !s.is_empty() && !is_store_host(s)).map(String::from).collect(),
            // A missing or unreadable value keeps the default; `none` switches the shortcut off.
            _ => if let Some(i) = ACTIONS.iter().position(|a| a.config_key() == k) {
                if v.eq_ignore_ascii_case("none") { c.hotkeys[i] = None; }
                else if let Some(b) = Binding::parse(v) { c.hotkeys[i] = Some(b); }
            }
            }
    }

    /// The text written for a key.
    pub fn value(&self, key: &str) -> Option<String> {
        self.to_text().lines().filter_map(|line| line.split_once('=')).find(|(k, _)| *k == key).map(|(_, v)| v.to_string())
    }

    pub fn to_text(&self) -> String {
        let mut text = format!(
            "# Tilework settings. Change them in the settings window (right-click the Tilework icon).\n\
             # Edits made in this file apply when that window is opened or Tilework restarts.\n\
             # Hover a window for focus_delay_ms to give it the keyboard focus.\n\
             focus_follows_mouse={}\n\
             focus_delay_ms={}\n\
             # Smallest zone a window can be squeezed into (pixels).\n\
             min_zone_width={}\n\
             min_zone_height={}\n\
             # Include window titles in the log.\n\
             verbose_log={}\n\
             # Check GitHub for a new release shortly after start and then once a day.\n\
             check_updates={}\n\
             # Width of the frame around the focused window, 1 to 10 (pixels).\n\
             border_width={}\n\
             # Programs that are never tiled, separated by |.\n\
             excluded_programs={}\n\
             # Keyboard shortcuts; none switches one off.\n",
            self.focus_follows_mouse, self.focus_delay_ms, self.min_zone_width, self.min_zone_height, self.verbose_log, self.check_updates, self.border_width, self.excluded.join("|")
        );
        for (action, binding) in ACTIONS.iter().zip(self.hotkeys) {
            text.push_str(&format!("{}={}\n", action.config_key(), binding_text(binding)));
        }
        text
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            crate::app::log("LOCALAPPDATA is unavailable; using default settings");
            return Self::default();
        };
        load_from_path(&path)
    }

    /// Rereads the settings file at `path`.
    pub fn load_from(path: &Path) -> Self { load_from_path(path) }

    pub fn update_keys_in(path: Option<&Path>, keys: &[(&str, &str)]) -> std::io::Result<()> {
        let path = path.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "LOCALAPPDATA is unavailable"))?;
        update_keys_at(path, keys)
    }

}

/// The value written for a shortcut.
pub fn binding_text(binding: Option<Binding>) -> String {
    binding.map_or_else(|| "none".to_string(), |b| b.to_string())
}

fn config_path(base: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let base = PathBuf::from(base?);
    // A malformed environment variable must not redirect writes into the working directory.
    base.is_absolute().then(|| base.join("Tilework").join("config.ini"))
}

/// Settings location of the former project name, next to the current one.
fn legacy_config_path(path: &Path) -> Option<PathBuf> {
    Some(path.parent()?.parent()?.join("CosmicTile").join("config.ini"))
}

/// A settings file for a new user: the defaults, and a note that no introduction was shown yet.
fn fresh_text() -> String {
    format!("{}{}=0\n", Config::default().to_text(), crate::app::INTRO_SEEN_KEY)
}

fn load_from_path(path: &Path) -> Config {
    let _guard = match guard_parent(path) {
        Ok(guard) => guard,
        Err(e) => { crate::app::log(&format!("unsafe config directory: {e}")); return Config::default(); }
    };
    if let Err(e) = safe_path(path) {
        crate::app::log(&format!("unsafe config path: {e}"));
        return Config::default();
    }
    match read_file(path) {
        Ok(text) => Config::parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // One-time migration from the former name (CosmicTile): keep the user's settings.
            if let Some(text) = legacy_config_path(path).and_then(|old| std::fs::read_to_string(old).ok()) {
                let config = Config::parse(&text);
                if let Err(write_error) = ensure_exists_at(path, &config.to_text()) {
                    crate::app::log(&format!("could not migrate legacy config: {write_error}"));
                }
                return config;
            }
            let config = Config::default();
            if let Err(write_error) = ensure_exists_at(path, &fresh_text()) {
                crate::app::log(&format!("could not create default config: {write_error}"));
            }
            config
        }
        Err(e) => {
            crate::app::log(&format!("could not read config: {e}"));
            Config::default()
        }
    }
}

fn ensure_exists_at(path: &Path, text: &str) -> std::io::Result<()> {
    let _guard = guard_parent(path)?;
    safe_path(path)?;
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    safe_path(path)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    no_follow(&mut options);
    let mut file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(()),
        Err(e) => return Err(e),
    };
    use std::io::Write;
    file.write_all(text.as_bytes())?;
    file.flush()?;
    file.sync_all()
}

/// Reads a small bookkeeping file next to the config with the same path safety rules.
pub(crate) fn read_state(path: &Path) -> std::io::Result<String> {
    let _guard = guard_parent(path)?;
    safe_path(path)?;
    read_file(path)
}

pub(crate) fn write_state(path: &Path, text: &str) -> std::io::Result<()> { save_to_path(path, text) }

fn save_to_path(path: &Path, text: &str) -> std::io::Result<()> {
    let _guard = guard_parent(path)?;
    use std::io::Write;
    static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    safe_path(path)?;
    std::fs::create_dir_all(parent)?;
    safe_path(path)?;
    let name = path.file_name().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "config path has no filename"))?;
    let (temp_path, mut file) = loop {
        let n = NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut temp_name = name.to_os_string();
        temp_name.push(format!(".{}.{}.tmp", std::process::id(), n));
        let candidate = parent.join(temp_name);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        no_follow(&mut options);
        match options.open(&candidate) {
            Ok(file) => break (candidate, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let result = (|| {
        file.write_all(text.as_bytes())?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        safe_path(path)?;
        replace_file(&temp_path, path)
    })();
    if result.is_err() { let _ = std::fs::remove_file(&temp_path); }
    result
}

/// Reject existing reparse points in the path before accessing application data.
pub fn safe_path(path: &Path) -> std::io::Result<()> {
    for ancestor in path.ancestors() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) if is_reparse(&metadata) => return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "reparse point in application data path")),
            Ok(_) => {},
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Keeps every directory in the path open without delete sharing.
/// This prevents a checked directory from being replaced while files are accessed.
pub struct PathGuard {
    _directories: Vec<std::fs::File>,
}

pub fn guard_parent(path: &Path) -> std::io::Result<PathGuard> {
    let parent = path.parent().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has no parent"))?;
    if !parent.is_absolute() { return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "path must be absolute")); }
    let mut directories = Vec::new();
    for directory in parent.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let mut options = std::fs::OpenOptions::new();
        directory_options(&mut options);
        let file = match options.open(directory) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                match std::fs::create_dir(directory) {
                    Ok(()) => {},
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {},
                    Err(e) => return Err(e),
                }
                options.open(directory)?
            }
            Err(e) => return Err(e),
        };
        if is_reparse(&file.metadata()?) {
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "reparse point in application data path"));
        }
        directories.push(file);
    }
    Ok(PathGuard { _directories: directories })
}

#[cfg(windows)]
fn directory_options(options: &mut std::fs::OpenOptions) {
    use std::os::windows::fs::OpenOptionsExt;
    options.read(true).access_mode(1).share_mode(3).custom_flags(0x0220_0000);
}

#[cfg(not(windows))]
fn directory_options(options: &mut std::fs::OpenOptions) { options.read(true); }

fn read_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    no_follow(&mut options);
    let mut file = options.open(path)?;
    if is_reparse(&file.metadata()?) {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "reparse point in application data path"));
    }
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(text)
}

#[cfg(windows)]
fn is_reparse(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    reparse_attribute(metadata.file_attributes())
}

#[cfg(any(windows, test))]
fn reparse_attribute(attributes: u32) -> bool { attributes & 0x400 != 0 }

#[cfg(not(windows))]
fn is_reparse(metadata: &std::fs::Metadata) -> bool { metadata.file_type().is_symlink() }

#[cfg(windows)]
fn no_follow(options: &mut std::fs::OpenOptions) {
    use std::os::windows::fs::OpenOptionsExt;
    options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
}

#[cfg(not(windows))]
fn no_follow(_options: &mut std::fs::OpenOptions) {}

fn update_keys_at(path: &Path, keys: &[(&str, &str)]) -> std::io::Result<()> {
    let _guard = guard_parent(path)?;
    safe_path(path)?;
    let text = match read_file(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default().to_text(),
        Err(e) => return Err(e),
    };
    let mut found = vec![false; keys.len()];
    let mut result = String::new();
    for line in text.split_inclusive('\n') {
        let content = line.trim_end_matches(['\r', '\n']);
        let key = content.split_once('=').map(|(key, _)| key.trim());
        if let Some(index) = keys.iter().position(|(name, _)| Some(*name) == key) {
            result.push_str(keys[index].0);
            result.push('=');
            result.push_str(keys[index].1);
            result.push('\n');
            found[index] = true;
        } else {
            result.push_str(line);
        }
    }
    for (index, (key, value)) in keys.iter().enumerate() {
        if !found[index] {
            if !result.is_empty() && !result.ends_with('\n') { result.push('\n'); }
            result.push_str(&format!("{key}={value}\n"));
        }
    }
    save_to_path(path, &result)
}

#[cfg(windows)]
fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH};
    use windows::core::PCWSTR;
    let from: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) }
        .map_err(std::io::Error::other)
}

#[cfg(not(windows))]
fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> { std::fs::rename(from, to) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_or_relative_app_data_never_produces_a_write_path() {
        assert_eq!(config_path(None), None);
        assert_eq!(config_path(Some("".into())), None);
        assert_eq!(config_path(Some("relative-app-data".into())), None);
        let base = std::env::temp_dir();
        assert_eq!(config_path(Some(base.clone().into_os_string())), Some(base.join("Tilework").join("config.ini")));
    }

    fn test_file(label: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("tilework-config-{}-{nonce}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(format!("config-test-{}-{label}.ini", std::process::id()))
    }

    #[test]
    fn defaults_follow_the_mouse_after_300_ms() {
        let c = Config::default();
        assert!(c.focus_follows_mouse);
        assert!(!c.verbose_log);
        assert_eq!(c.focus_delay_ms, 300);
    }

    #[test]
    fn a_saved_config_reads_back_the_same() {
        let c = Config { focus_follows_mouse: false, focus_delay_ms: 800, min_zone_width: 300, min_zone_height: 200, verbose_log: true, check_updates: false, border_width: 4, excluded: vec!["a.exe".into(), "b c.exe".into()], hotkeys: { let mut h = hotkeys::default_bindings(); h[0] = None; h[1] = Binding::parse("Ctrl+Win+F9"); h } };
        assert_eq!(Config::parse(&c.to_text()), c);
    }

    #[test]
    fn broken_lines_and_extreme_values_are_tolerated() {
        let c = Config::parse("garbage\nfocus_delay_ms=abc\nfocus_delay_ms=999999\nmin_zone_width=1\n# comment\nunknown=1\n");
        assert_eq!(c.focus_delay_ms, 5000);
        assert_eq!(c.min_zone_width, 80);
        assert!(c.focus_follows_mouse);
    }

    #[test]
    fn the_border_width_defaults_to_2_and_stays_in_range() {
        assert_eq!(Config::default().border_width, 2);
        assert_eq!(Config::parse("focus_delay_ms=300\n").border_width, 2, "an older file without the key");
        assert_eq!(Config::parse("border_width=0\n").border_width, 1);
        assert_eq!(Config::parse("border_width=99\n").border_width, 10);
        assert_eq!(Config::parse("border_width=thick\n").border_width, 2);
    }

    #[test]
    fn an_older_file_gets_no_exceptions_and_the_default_shortcuts() {
        let c = Config::parse("focus_delay_ms=800\nborder_width=4\n");
        assert!(c.excluded.is_empty());
        assert_eq!(c.hotkeys, hotkeys::default_bindings());
    }

    #[test]
    fn shortcuts_can_be_rebound_and_switched_off_and_broken_values_keep_the_default() {
        let c = Config::parse("hotkey_toggle_tiling=none\nhotkey_toggle_float=Ctrl+Win+F9\nhotkey_equalise=banana\nhotkey_focus_left=\nexcluded_programs= a.exe | |B.exe\n");
        assert_eq!(c.hotkeys[0], None);
        assert_eq!(c.hotkeys[1], Binding::parse("Ctrl+Win+F9"));
        assert_eq!(c.hotkeys[2], Some(ACTIONS[2].default_binding()));
        assert_eq!(c.hotkeys[3], Some(ACTIONS[3].default_binding()));
        assert_eq!(c.excluded, ["a.exe", "B.exe"]);
    }

    #[test]
    fn a_byte_order_mark_does_not_hide_the_first_setting() {
        // Some Windows editors save UTF-8 with a byte order mark.
        let c = Config::parse("\u{feff}focus_follows_mouse=false\r\nfocus_delay_ms=800\r\n");
        assert!(!c.focus_follows_mouse);
        assert_eq!(c.focus_delay_ms, 800);
        let c = Config::parse("\u{feff}# comment\nmin_zone_width=300\n");
        assert_eq!(c.min_zone_width, 300);
    }

    #[test]
    fn save_atomically_replaces_an_existing_config() {
        let path = test_file("atomic-overwrite");
        let config = Config { focus_follows_mouse: false, focus_delay_ms: 900, min_zone_width: 320, min_zone_height: 220, verbose_log: false, check_updates: true, border_width: 3, ..Config::default() };
        std::fs::write(&path, "old contents").unwrap();
        save_to_path(&path, &config.to_text()).unwrap();
        assert_eq!(Config::parse(&std::fs::read_to_string(&path).unwrap()), config);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn ensure_exists_preserves_existing_edits() {
        let path = test_file("ensure-preserve");
        let edited = "focus_delay_ms=777\nhand-edited=true\n";
        std::fs::write(&path, edited).unwrap();
        ensure_exists_at(&path, &Config::default().to_text()).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), edited);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn missing_load_creates_defaults_and_returns_them() {
        let path = test_file("missing-load");
        let _ = std::fs::remove_file(&path);
        assert_eq!(load_from_path(&path), Config::default());
        assert_eq!(Config::parse(&std::fs::read_to_string(&path).unwrap()), Config::default());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn settings_of_the_former_name_are_migrated_once() {
        let root = test_file("legacy-root");
        let old = root.join("CosmicTile").join("config.ini");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "focus_delay_ms=900
min_zone_width=333
").unwrap();
        let path = root.join("Tilework").join("config.ini");
        let c = load_from_path(&path);
        assert_eq!((c.focus_delay_ms, c.min_zone_width), (900, 333));
        assert_eq!(Config::parse(&std::fs::read_to_string(&path).unwrap()), c);
        std::fs::write(&old, "focus_delay_ms=100
").unwrap();
        assert_eq!(load_from_path(&path).focus_delay_ms, 900, "the migrated file wins afterwards");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn read_error_returns_defaults_without_modifying_target() {
        let dir = test_file("read-error");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("existing-directory.ini");
        std::fs::write(&path, "sentinel").unwrap();
        assert_eq!(load_from_path(&dir), Config::default());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "sentinel");
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn tray_updates_keep_manual_edits_and_unknown_lines() {
        let path = test_file("tray");
        std::fs::write(&path, "# custom\nmin_zone_width=413\ncustom=keep\nfocus_follows_mouse=false\n").unwrap();
        update_keys_at(&path, &[("focus_follows_mouse", "true"), ("focus_delay_ms", "800")]).unwrap();
        let updated = std::fs::read_to_string(&path).unwrap();
        assert!(updated.contains("# custom\nmin_zone_width=413\ncustom=keep\n"));
        let config = Config::parse(&updated);
        assert_eq!(config.min_zone_width, 413);
        assert!(config.focus_follows_mouse);
        assert_eq!(config.focus_delay_ms, 800);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn reparse_attribute_detection_rejects_the_flag() {
        assert!(reparse_attribute(0x400));
        assert!(!reparse_attribute(0x20));
    }

    #[cfg(windows)]
    #[test]
    fn directory_guard_prevents_replacement_until_released() {
        let path = test_file("guard");
        let directory = path.parent().unwrap();
        let moved = directory.with_extension("moved");
        let guard = guard_parent(&path).unwrap();
        assert!(std::fs::rename(directory, &moved).is_err());
        drop(guard);
        std::fs::rename(directory, &moved).unwrap();
        std::fs::remove_dir(moved).unwrap();
    }
}
