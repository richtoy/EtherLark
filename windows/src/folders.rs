//! The folders the app keeps its files in, and the move from the names they had when the app was
//! still called RF Analyzer:
//!
//! * settings, stations and logs: copied, so the old folder stays behind as a backup
//! * recordings: renamed, because they can be many gigabytes
//!
//! Each happens once, when the new settings file or recordings folder doesn't exist yet.

use std::path::{Path, PathBuf};
use std::sync::Once;

const NAME: &str = "Etherlark";
const OLD_NAME: &str = "RFAnalyzer";
const SETTINGS: &str = "settings.json";

/// %APPDATA%\Etherlark (or ~/.config/Etherlark elsewhere), created on demand.
pub fn config_dir() -> Option<PathBuf> {
    static COPY_ONCE: Once = Once::new();
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    COPY_ONCE.call_once(|| copy_old_config(&base));
    let dir = base.join(NAME);
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// The folder itself doesn't tell whether the copy was made: eframe keeps its own data in
/// %APPDATA%\Etherlark\data and creates that before the app asks for its settings. So
/// settings.json does. It is copied last: an interrupted copy is completed at the next start.
fn copy_old_config(base: &Path) {
    let (old, new) = (base.join(OLD_NAME), base.join(NAME));
    if new.join(SETTINGS).exists() || !old.is_dir() {
        return;
    }
    if let Err(e) = copy_dir(&old, &new) {
        eprintln!("copying the settings from {}: {e}", old.display());
        return;
    }
    let part = new.join("settings.json.copying");
    if std::fs::copy(old.join(SETTINGS), &part).is_ok() {
        let _ = std::fs::rename(&part, new.join(SETTINGS));
    }
}

/// Copies everything but settings.json. Files that `to` already has are left alone.
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        let target = if name == "rfanalyzer.log" {
            to.join("etherlark.log")
        } else {
            to.join(&name)
        };
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if name != SETTINGS && !target.exists() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// The recordings folder used unless another one is chosen.
pub fn default_recordings_dir() -> PathBuf {
    recordings_dir_in(&crate::app::dirs_home())
}

fn recordings_dir_in(home: &Path) -> PathBuf {
    let new = home.join(format!("{NAME} recordings"));
    let old = home.join(format!("{OLD_NAME} recordings"));
    // the old one is still there if it couldn't be renamed (a recording open in another program)
    if !new.exists() && old.is_dir() {
        old
    } else {
        new
    }
}

/// Renames the old recordings folder. `paths` are saved paths that may point into it.
pub fn move_old_recordings(paths: &mut [&mut String]) {
    move_old_recordings_in(&crate::app::dirs_home(), paths)
}

fn move_old_recordings_in(home: &Path, paths: &mut [&mut String]) {
    let new = home.join(format!("{NAME} recordings"));
    let old = home.join(format!("{OLD_NAME} recordings"));
    if !new.exists() && old.is_dir() {
        let _ = std::fs::rename(&old, &new);
    }
    if old.exists() {
        return; // not renamed: the saved paths are still right
    }
    for p in paths {
        let moved = Path::new(p.as_str())
            .strip_prefix(&old)
            .ok()
            .map(|rest| {
                if rest.as_os_str().is_empty() {
                    new.clone()
                } else {
                    new.join(rest)
                }
            })
            .filter(|m| m.exists());
        if let Some(m) = moved {
            **p = m.to_string_lossy().into_owned();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("etherlark-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn old_settings_are_copied_once_and_kept() {
        let b = temp("config");
        std::fs::create_dir_all(b.join("RFAnalyzer/sub")).unwrap();
        std::fs::write(b.join("RFAnalyzer/settings.json"), "old").unwrap();
        std::fs::write(b.join("RFAnalyzer/rfanalyzer.log"), "log").unwrap();
        std::fs::write(b.join("RFAnalyzer/sub/a"), "a").unwrap();
        // eframe has made its own folder by then
        std::fs::create_dir_all(b.join("Etherlark/data")).unwrap();
        copy_old_config(&b);
        let read = |p: &str| std::fs::read_to_string(b.join(p)).unwrap();
        assert_eq!(read("Etherlark/settings.json"), "old");
        assert_eq!(read("Etherlark/etherlark.log"), "log");
        assert_eq!(read("Etherlark/sub/a"), "a");
        assert_eq!(read("RFAnalyzer/settings.json"), "old");
        // later changes are not overwritten
        std::fs::write(b.join("Etherlark/settings.json"), "new").unwrap();
        copy_old_config(&b);
        assert_eq!(read("Etherlark/settings.json"), "new");
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn an_interrupted_copy_is_completed() {
        let b = temp("interrupted");
        std::fs::create_dir_all(b.join("RFAnalyzer")).unwrap();
        std::fs::write(b.join("RFAnalyzer/settings.json"), "old").unwrap();
        std::fs::write(b.join("RFAnalyzer/dab_scan_log.txt"), "dab").unwrap();
        std::fs::create_dir_all(b.join("Etherlark")).unwrap();
        std::fs::write(b.join("Etherlark/etherlark.log"), "log").unwrap();
        copy_old_config(&b);
        let read = |p: &str| std::fs::read_to_string(b.join(p)).unwrap();
        assert_eq!(read("Etherlark/settings.json"), "old");
        assert_eq!(read("Etherlark/dab_scan_log.txt"), "dab");
        assert_eq!(read("Etherlark/etherlark.log"), "log");
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn old_recordings_are_renamed_and_saved_paths_follow() {
        let h = temp("recordings");
        let old = h.join("RFAnalyzer recordings");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("a.cu8"), "iq").unwrap();
        assert_eq!(recordings_dir_in(&h), old);
        let mut file = old.join("a.cu8").to_string_lossy().into_owned();
        let mut dir = old.to_string_lossy().into_owned();
        let mut other = h.join("b.cu8").to_string_lossy().into_owned();
        let other_before = other.clone();
        move_old_recordings_in(&h, &mut [&mut file, &mut dir, &mut other]);
        let new = h.join("Etherlark recordings");
        assert_eq!(PathBuf::from(&file), new.join("a.cu8"));
        assert_eq!(PathBuf::from(&dir), new);
        assert_eq!(other, other_before);
        assert!(!old.exists());
        assert_eq!(recordings_dir_in(&h), new);
        std::fs::remove_dir_all(&h).unwrap();
    }

    #[test]
    fn a_new_user_gets_the_new_names() {
        let h = temp("fresh");
        copy_old_config(&h);
        assert!(!h.join("Etherlark").exists());
        assert_eq!(recordings_dir_in(&h), h.join("Etherlark recordings"));
        std::fs::remove_dir_all(&h).unwrap();
    }
}
