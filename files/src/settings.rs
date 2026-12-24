use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Default, PartialEq, Debug)]
pub struct Settings {
    #[serde(default)]
    pub show_hidden: bool,
    #[serde(default)]
    pub sort: String,
    #[serde(default)]
    pub descending: bool,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub hide_extensions: bool,
    #[serde(default)]
    pub layout: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub hide_pane: bool,
    #[serde(default)]
    pub places_list: bool,
    #[serde(default)]
    pub fast_copy: bool,
    /// What double-clicking an archive outside Files does: extract it there instead of showing it.
    #[serde(default)]
    pub extract_on_open: bool,
    #[serde(default)]
    pub terminal: String,
    #[serde(default)]
    pub sidebar_width: f64,
    #[serde(default)]
    pub size_width: f64,
    #[serde(default)]
    pub modified_width: f64,
    #[serde(default)]
    pub compress_format: String,
    #[serde(default)]
    pub compress_level: String,
    #[serde(default)]
    pub extract_to: Vec<PathBuf>,
    #[serde(default)]
    pub pinned: Vec<PathBuf>,
    #[serde(default)]
    pub favorites: Vec<PathBuf>,
    #[serde(default)]
    pub tags: std::collections::BTreeMap<PathBuf, Vec<String>>,
}

pub fn location() -> Option<PathBuf> {
    std::env::var_os("WINARCHY_FILES_SETTINGS")
        .map(PathBuf::from)
        .or_else(|| crate::theme::Theme::stack_settings(&std::env::current_exe().ok()?))
        .or_else(|| {
            std::env::var_os("LOCALAPPDATA")
                .map(|base| PathBuf::from(base).join("winarchy-files").join("settings.json"))
        })
}

// A missing or unreadable file means defaults: settings must never stop the app from starting.
pub fn load() -> Settings {
    location().and_then(|path| read(&path).ok()).unwrap_or_default()
}

fn read(path: &Path) -> io::Result<Settings> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(error) => Err(error),
    }
}

// Applies `edit` to what is on disk now, so windows never overwrite each other's pins, favorites or tags.
pub fn change(edit: impl FnOnce(&mut Settings)) -> io::Result<Settings> {
    change_at(&location().ok_or(io::ErrorKind::NotFound)?, edit)
}

fn change_at(path: &Path, edit: impl FnOnce(&mut Settings)) -> io::Result<Settings> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let lock = fs::File::create(path.with_extension("lock"))?;
    lock.lock()?;
    let mut settings = match read(path) {
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            fs::rename(path, spare_name(path))?;
            Settings::default()
        }
        other => other?,
    };
    edit(&mut settings);
    let temporary = path.with_extension("json.tmp");
    let mut file = fs::File::create(&temporary)?;
    file.write_all(serde_json::to_string_pretty(&settings)?.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)?;
    Ok(settings)
}

// A broken file is kept for the person to rescue; an earlier one is never replaced.
fn spare_name(path: &Path) -> PathBuf {
    (1..).map(|n| path.with_extension(format!("broken-{n}.json"))).find(|spare| !spare.exists()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_of_the_stack_finds_its_settings_by_itself() {
        let root = std::env::temp_dir().join(format!("winarchy-stack-{}", std::process::id()));
        fs::create_dir_all(root.join("config/files")).unwrap();
        fs::write(root.join("config/files/theme.json"), "{}").unwrap();
        assert_eq!(crate::theme::Theme::stack_settings(&root.join("state/bin/winarchy-files.exe")), Some(root.join("state/files-settings.json")));
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(crate::theme::Theme::stack_settings(&root.join("state/bin/winarchy-files.exe")), None);
    }

    #[test]
    fn tolerates_partial_and_invalid_json() {
        let partial: Settings = serde_json::from_str(r#"{"show_hidden": true}"#).unwrap();
        assert_eq!(partial, Settings { show_hidden: true, sort: String::new(), descending: false, language: String::new(), hide_extensions: false, layout: String::new(), group: String::new(), hide_pane: false, places_list: false, fast_copy: false, extract_on_open: false, terminal: String::new(), sidebar_width: 0.0, size_width: 0.0, modified_width: 0.0, pinned: Vec::new(), favorites: Vec::new(), tags: Default::default(), compress_format: String::new(), compress_level: String::new(), extract_to: Vec::new() });
        assert!(serde_json::from_str::<Settings>("not json").is_err());
    }

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("winarchy-settings-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder.join("settings.json")
    }

    #[test]
    fn a_broken_file_is_kept_and_an_older_one_is_not_replaced() {
        let path = scratch("broken");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        for text in ["{\"pinned\": [\"C:\\\\a\"", "{\"tags\""] {
            fs::write(&path, text).unwrap();
            assert!(change_at(&path, |s| s.show_hidden = true).unwrap().show_hidden);
        }
        assert_eq!(fs::read_to_string(path.with_extension("broken-1.json")).unwrap(), "{\"pinned\": [\"C:\\\\a\"");
        assert_eq!(fs::read_to_string(path.with_extension("broken-2.json")).unwrap(), "{\"tags\"");
        assert!(read(&path).unwrap().show_hidden);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn windows_saving_at_the_same_time_keep_every_tag() {
        let path = scratch("together");
        let windows: Vec<_> = (0..8)
            .map(|window| {
                let path = path.clone();
                std::thread::spawn(move || {
                    for item in 0..10 {
                        change_at(&path, |s| { s.tags.insert(PathBuf::from(format!("{window}-{item}")), vec!["x".into()]); }).unwrap();
                    }
                })
            })
            .collect();
        windows.into_iter().for_each(|window| window.join().unwrap());
        assert_eq!(read(&path).unwrap().tags.len(), 80);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
