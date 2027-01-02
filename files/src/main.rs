#![windows_subsystem = "windows"]

mod directory;
mod edit;
mod group;
mod handler;
mod i18n;
mod pdf;
mod clipboard;
mod archive_view;
mod inside;
mod jobs;
mod media;
#[cfg(windows)]
mod copy;
mod iconset;
mod icons;
mod keys;
mod scroll;
mod settings;
mod shell_windows;
mod shell;
mod style;
mod theme;
mod thumbs;
#[cfg(windows)]
mod xaml_drag;

use archive_view::Msg;
use directory::Entry;
use edit::{Change, Edit};
use group::{Group, Line};
use std::{
    sync::atomic::Ordering::Relaxed,
    collections::HashSet,
    fs,
    path::{Component as PathComponent, Path, PathBuf},
};
use style::*;
use theme::Theme;
use i18n::{tr, tr_dynamic};
use windows_reactor::*;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum SortKey {
    Name,
    Size,
    Modified,
}

impl SortKey {
    fn name(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Size => "size",
            SortKey::Modified => "modified",
        }
    }

    fn from_name(name: &str) -> Self {
        match name {
            "size" => SortKey::Size,
            "modified" => SortKey::Modified,
            _ => SortKey::Name,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Column {
    Size,
    Modified,
}

#[derive(Clone, Copy)]
struct Columns {
    size: f64,
    modified: f64,
}

impl Columns {
    const DEFAULT: Columns = Columns { size: SIZE_WIDTH, modified: MODIFIED_WIDTH };

    fn from_saved(size: f64, modified: f64) -> Self {
        let pick = |saved: f64, default: f64| if saved > 0.0 { saved.clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH) } else { default };
        Columns { size: pick(size, SIZE_WIDTH), modified: pick(modified, MODIFIED_WIDTH) }
    }

    fn get(self, column: Column) -> f64 {
        match column {
            Column::Size => self.size,
            Column::Modified => self.modified,
        }
    }

    fn set(&mut self, column: Column, width: f64) {
        let width = width.clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH);
        match column {
            Column::Size => self.size = width,
            Column::Modified => self.modified = width,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Layout {
    Details,
    List,
    Tiles,
    Grid,
}

impl Layout {
    fn name(self) -> &'static str {
        match self {
            Layout::Details => "details",
            Layout::List => "list",
            Layout::Tiles => "tiles",
            Layout::Grid => "grid",
        }
    }

    fn from_name(name: &str) -> Self {
        match name {
            "list" => Layout::List,
            "tiles" => Layout::Tiles,
            "grid" => Layout::Grid,
            _ => Layout::Details,
        }
    }

    fn next(self) -> Self {
        match self {
            Layout::Details => Layout::List,
            Layout::List => Layout::Tiles,
            Layout::Tiles => Layout::Grid,
            Layout::Grid => Layout::Details,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Layout::Details => "Layout: details",
            Layout::List => "Layout: list",
            Layout::Tiles => "Layout: tiles",
            Layout::Grid => "Layout: grid",
        }
    }

    fn cell_width(self) -> Option<f64> {
        match self {
            Layout::Tiles => Some(TILE_CELL_WIDTH),
            Layout::Grid => Some(GRID_CELL_WIDTH),
            _ => None,
        }
    }
}

fn place_icon(path: &Path, pinned: bool) -> icons::Icon {
    use icons::Icon;
    if path.parent().is_none() {
        return Icon::HardDrive;
    }
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    if home.as_deref() == Some(path) {
        return Icon::House;
    }
    match path.file_name().and_then(|name| name.to_str()) {
        Some("Documents") if home.as_deref() == path.parent() => Icon::FileText,
        Some("Downloads") if home.as_deref() == path.parent() => Icon::DownloadSimple,
        Some("Pictures") if home.as_deref() == path.parent() => Icon::Image,
        Some("Music") if home.as_deref() == path.parent() => Icon::MusicNotes,
        Some("Videos") if home.as_deref() == path.parent() => Icon::VideoCamera,
        Some("Desktop") if home.as_deref() == path.parent() => Icon::Desktop,
        _ if pinned => Icon::PushPin,
        _ => Icon::Folder,
    }
}

fn count_word(count: usize, one: &'static str, many: &'static str) -> &'static str {
    tr(if count == 1 { one } else { many })
}

struct Command {
    label: String,
    message: Option<Message>,
    icon: Option<icons::Icon>,
    image: Option<PathBuf>,
    enabled: bool,
}

// Breadcrumb clicks return only the item text, so each one carries its position as trailing zero-width spaces.
const ZERO_WIDTH: char = '\u{200B}';

impl Explorer {
    fn crumbs(&self) -> Vec<(String, PathBuf)> {
        if !matches!(self.view, Place::Folder | Place::Search) {
            return vec![(tr(self.view.title()).to_owned(), self.path.clone())];
        }
        let mut crumbs: Vec<_> = self
            .path
            .ancestors()
            .map(|path| {
                let label = path
                    .file_name()
                    .map_or_else(|| path.to_string_lossy().into_owned(), |name| name.to_string_lossy().into_owned());
                (label, path.to_path_buf())
            })
            .collect();
        crumbs.reverse();
        crumbs
    }
}

impl Explorer {
    // The selected folder when exactly one is selected, otherwise the folder being shown.
    // The sidebar stays real while the list shows an archive: its own rows can still be pinned.
    fn allows(&self, message: &Message) -> bool {
        inside_allows(message)
            || changes_archive(message) && self.changeable()
            || matches!(message, Message::TogglePin | Message::ToggleFavorite)
                && !self.selected.is_empty()
                && !self.selected.iter().any(|path| self.entries.iter().any(|entry| entry.path == *path))
    }

    // The page of something inside an archive goes away with its copy.
    fn pdf_page(&self, path: &Path, shown: &Path) -> Option<PathBuf> {
        if path == shown {
            return pdf::first_page(shown, &std::env::temp_dir());
        }
        let folder = shown.parent()?;
        let page = pdf::first_page(shown, folder);
        let _ = inside::note(folder);
        page
    }

    fn pin_target(&self) -> PathBuf {
        match self.selected.iter().next() {
            Some(path) if self.selected.len() == 1 => path.clone(),
            _ => self.path.clone(),
        }
    }
}

// Every action reachable from the command bar; primary ones show with an icon, the rest sit in the overflow menu.
impl Explorer {
    fn commands(&self) -> Vec<Command> {
        let (some, one) = (!self.selected.is_empty(), self.selected.len() == 1);
        let binned = self.selected.iter().any(|path| self.bin_origins.contains_key(path));
        let listing = matches!(self.view, Place::Folder | Place::Search);
        let idle = !self.deleting && !self.transferring;
        let in_folder = idle && self.view == Place::Folder;
        // Recycle Bin rows are the shell's `$R…` files: only Restore and Delete permanently are safe on them
        let in_bin = self.view == Place::RecycleBin;
        let editable = some && !binned;
        let within = self.acts_inside();
        let extractable = within || editable && self.selected.iter().all(|path| archive_view::is_archive(path));
        let command = |label: &str, message: Message, icon: Option<icons::Icon>, enabled: bool| Command {
            label: tr_dynamic(label),
            message: Some(message),
            icon,
            image: None,
            enabled,
        };
        let separator = || Command { label: String::new(), message: None, icon: None, image: None, enabled: true };
        let apps = self.open_with.iter().map(|(name, exe, image)| Command {
            label: name.clone(),
            message: Some(Message::OpenWithApp(exe.clone())),
            icon: None,
            image: image.clone(),
            enabled: true,
        });
        let convertible = if editable && !within && self.converting.is_none() { media::presets(self.selected.iter()) } else { Vec::new() };
        let mut all = vec![
            command("Create folder", Message::Ask(Prompt::NewFolder), Some(icons::Icon::FolderPlus), in_folder),
            command("Create file", Message::Ask(Prompt::NewFile), Some(icons::Icon::FilePlus), in_folder),
            separator(),
            command("Cut", Message::Clip(true), Some(icons::Icon::Scissors),editable),
            command("Copy", Message::Clip(false), Some(icons::Icon::Copy), editable),
            command("Paste here", Message::Paste, Some(icons::Icon::ClipboardText), clipboard::has_files() && in_folder),
            separator(),
            command("Rename selected", Message::Ask(Prompt::Rename), Some(icons::Icon::PencilSimple), editable && idle),
            command("Copy to…", Message::Ask(Prompt::CopyTo), Some(icons::Icon::Copy), editable && idle),
            command("Move to…", Message::Ask(Prompt::MoveTo), Some(icons::Icon::Scissors), editable && idle),
            command("Delete to Recycle Bin", Message::DeleteSelected, Some(icons::Icon::Trash), editable && idle && !within),
            command("Delete permanently", Message::DeletePermanently, Some(icons::Icon::Trash), some && idle),
            command("Copy path", Message::CopyPath(false), Some(icons::Icon::LinkSimple), !binned),
            command("Copy path with quotes", Message::CopyPath(true), Some(icons::Icon::LinkSimple), !binned),
            command("Show in folder", Message::ShowInFolder, Some(icons::Icon::FolderOpen), one && !binned),
            command("Paste as shortcut", Message::PasteShortcut, Some(icons::Icon::LinkSimple), clipboard::has_files() && in_folder),
            command("Create shortcut", Message::CreateShortcut, Some(icons::Icon::LinkSimple), one && editable),
            command("Extract here", Message::Archive(Msg::Here(jobs::Folder::Smart)), Some(icons::Icon::FileZip), extractable),
            command("Extract into folder", Message::Archive(Msg::Here(jobs::Folder::Own)), Some(icons::Icon::FileZip), extractable),
            command("Extract to…", Message::Archive(Msg::ToDialog), Some(icons::Icon::FileZip), extractable),
            command("Open as archive", Message::Archive(Msg::Browse), Some(icons::Icon::FileZip), one && editable && !within && self.selected.iter().all(|path| (archive_view::is_archive(path) || archive_view::may_be_archive(path)) && path.is_file())),
            command("Test archive", Message::Archive(Msg::Test), Some(icons::Icon::FileZip), extractable),
            command("Compress to zip", Message::Archive(Msg::Quick), Some(icons::Icon::FileZip), editable),
            command("Compress…", Message::Archive(Msg::CompressDialog), Some(icons::Icon::FileZip), editable),
            command(CONVERT, Message::CloseMenu, Some(icons::Icon::DotsThree), !convertible.is_empty()),
            command("Forget saved passwords", Message::Archive(Msg::Forget), None, true),
            command("Edit in Notepad", Message::RunVerb("notepad"), Some(icons::Icon::PencilSimple), one && !binned),
            command("Share", Message::Share, Some(icons::Icon::ShareNetwork),editable),
            command("Add tags", Message::Ask(Prompt::Tags), Some(icons::Icon::Tag),editable),
            command("Clear tags", Message::Tag(false), Some(icons::Icon::Tag),editable),
            command(OPEN_WITH, Message::CloseMenu, None, one && !binned && self.selected.iter().all(|path| path.is_file())),
            command("Properties", Message::RunVerb("properties"), Some(icons::Icon::Info), one),
            command(ORGANIZE, Message::CloseMenu, Some(icons::Icon::DotsThree), some),
            command("Show more options", Message::NativeMenu, Some(icons::Icon::DotsThree), self.view == Place::Folder || editable),
            command("Terminal here", Message::OpenTerminal, Some(icons::Icon::TerminalWindow), true),
            command("Terminal as administrator", Message::RunVerb("admin-terminal"), Some(icons::Icon::TerminalWindow), true),
            command("Git init", Message::Git("init"), Some(icons::Icon::GitBranch), !self.transferring),
            command("Git clone", Message::Ask(Prompt::GitClone), Some(icons::Icon::GitBranch), !self.transferring),
            command("Git fetch", Message::Git("fetch"), Some(icons::Icon::GitBranch), self.git_branch.is_some() && !self.transferring),
            command("Git pull", Message::Git("pull"), Some(icons::Icon::GitBranch), self.git_branch.is_some() && !self.transferring),
            command("Git push", Message::Git("push"), Some(icons::Icon::GitBranch), self.git_branch.is_some() && !self.transferring),
            command(
                if self.pinned.iter().any(|pin| self.pin_points_at(pin, &self.pin_target())) {
                    "Unpin from sidebar"
                } else {
                    "Pin to sidebar"
                },
                Message::TogglePin,
                None,
                !binned,
            ),
            command(
                if !self.selected.is_empty() && self.selected.iter().all(|path| self.favorites.contains(path)) {
                    "Remove from favorites"
                } else {
                    "Add to favorites"
                },
                Message::ToggleFavorite,
                Some(icons::Icon::Star),
                editable,
            ),
            command("Open in new tab", Message::OpenInTab(self.pin_target()), Some(icons::Icon::FolderOpen), one && !binned),
            command("Open in editor", Message::OpenEditor, Some(icons::Icon::PencilSimple), !binned),
            command("Settings file", Message::OpenSettings, None, true),
            command("Storage settings", Message::OpenStorageSense, None, true),
            command("Copy SHA-256", Message::Hash, None, one && self.selected.iter().all(|path| path.is_file())),
            command("Folder size", Message::FolderSize, None, self.view == Place::Folder),
            command("Restore", Message::RestoreSelected, Some(icons::Icon::ArrowCounterClockwise), some && in_bin && idle),
            command("Restore all", Message::RestoreAll, Some(icons::Icon::ArrowCounterClockwise), in_bin && idle && !self.entries.is_empty()),
            command("Open Recycle Bin", Message::OpenRecycleBin, Some(icons::Icon::Trash), true),
            command("Empty Recycle Bin", Message::EmptyRecycleBin, Some(icons::Icon::Trash), idle && !(in_bin && self.entries.is_empty())),
            command(VIEW, Message::CloseMenu, Some(icons::Icon::SidebarSimple), true),
            command(ALL_COMMANDS, Message::CloseMenu, Some(icons::Icon::DotsThree), true),
            command(self.sort_label(SortKey::Name, "Sort by name"), Message::Sort(SortKey::Name), None, true),
            command(self.sort_label(SortKey::Size, "Sort by size"), Message::Sort(SortKey::Size), None, true),
            command(self.sort_label(SortKey::Modified, "Sort by date"), Message::Sort(SortKey::Modified), None, true),
            command(self.group.label(), Message::CycleGroup, None, true),
            command(if self.hide_pane { "Preview pane: off" } else { "Preview pane: on" }, Message::TogglePane, None, true),
            command(if self.places_list { "Sidebar places: list" } else { "Sidebar places: icons" }, Message::TogglePlaces, None, true),
            command(self.layout.label(), Message::CycleLayout, None, true),
            command("Reset column widths", Message::ResetColumns, None, self.layout == Layout::Details),
            command("Duplicate tab", Message::DuplicateTab, None, true),
            command("Reopen closed tab", Message::ReopenTab, None, !self.closed_tabs.is_empty()),
            command("Close other tabs", Message::CloseOtherTabs, None, self.tabs.len() > 1),
            command("Select none", Message::SelectNone, None, some),
            command("Invert selection", Message::InvertSelection, None, true),
            command(if self.hide_extensions { "Extensions: hidden" } else { "Extensions: shown" }, Message::ToggleExtensions, None, true),
            command(if self.fast_copy { "Fast copy: on" } else { "Fast copy: off" }, Message::ToggleFastCopy, None, true),
            command(if self.extract_on_open { "Archives opened from other apps: extract there" } else { "Archives opened from other apps: show inside" }, Message::ToggleExtractOnOpen, None, true),
            command("Use Files for archives", Message::UseForArchives, None, true),
            command(if self.show_hidden { "Hidden: shown" } else { "Hidden: off" }, Message::ToggleHidden, None, true),
            command(if self.recursive { "Subfolders: on" } else { "Subfolders: off" }, Message::ToggleRecursive, None, listing),
            command("New window", Message::NewWindow, None, true),
            command(
                match self.language {
                    "es" => "Language: Spanish",
                    "en" => "Language: English",
                    _ => "Language: auto",
                },
                Message::CycleLanguage,
                None,
                true,
            ),
        ];
        all.extend(convertible.iter().map(|preset| command(preset.label(), Message::Convert(*preset), None, true)));
        all.extend(apps);
        all.push(command("Choose another app…", Message::RunVerb("openas"), None, one && !self.selected.iter().any(|path| self.bin_origins.contains_key(path)) && self.selected.iter().all(|path| path.is_file())));
        if within {
            for command in &mut all {
                command.enabled &= command.message.as_ref().is_none_or(|message| self.allows(message));
            }
        }
        all
    }
}

// Only operations that can be reversed without guessing: names that did not exist before.
#[derive(Clone)]
enum Undo {
    RemoveDir(PathBuf),
    MakeDir(PathBuf),
    RemoveFile(PathBuf),
    MakeFile(PathBuf),
    // (current, original) pairs; all of them go back or none does.
    Rename(Vec<(PathBuf, PathBuf)>),
    // (copy, original) pairs, so removing a copy can be redone by copying the original again.
    Recycle(Vec<(PathBuf, PathBuf)>),
    Copy(Vec<(PathBuf, PathBuf)>),
    Move(Vec<(PathBuf, PathBuf)>),
    // what an archive job made, as it left it; the number is the job
    Extracted(u64, Vec<(PathBuf, jobs::Snapshot)>),
}

impl Undo {
    fn inverse(&self) -> Option<Undo> {
        Some(match self {
            Undo::RemoveDir(path) => Undo::MakeDir(path.clone()),
            Undo::MakeDir(path) => Undo::RemoveDir(path.clone()),
            Undo::RemoveFile(path) => Undo::MakeFile(path.clone()),
            Undo::MakeFile(path) => Undo::RemoveFile(path.clone()),
            Undo::Rename(items) => Undo::Rename(items.iter().map(|(current, original)| (original.clone(), current.clone())).collect()),
            Undo::Recycle(items) => Undo::Copy(
                items
                    .iter()
                    .map(|(copy, original)| Some((original.clone(), copy.parent()?.to_path_buf())))
                    .collect::<Option<_>>()?,
            ),
            Undo::Copy(items) => Undo::Recycle(
                items
                    .iter()
                    .map(|(original, folder)| Some((folder.join(original.file_name()?), original.clone())))
                    .collect::<Option<_>>()?,
            ),
            Undo::Move(items) => Undo::Move(
                items
                    .iter()
                    .map(|(current, parent)| {
                        Some((parent.join(current.file_name()?), current.parent()?.to_path_buf()))
                    })
                    .collect::<Option<_>>()?,
            ),
            Undo::Extracted(..) => return None,
        })
    }

    // The (new, original) paths of the operation this one reverses.
    fn moved(&self) -> Vec<(PathBuf, PathBuf)> {
        match self {
            Undo::Rename(items) => items.clone(),
            Undo::Move(items) => items.iter().filter_map(|(current, parent)| Some((current.clone(), parent.join(current.file_name()?)))).collect(),
            _ => Vec::new(),
        }
    }

    fn run(self) -> Result<bool, String> {
        match self {
            Undo::RemoveDir(path) => fs::remove_dir(path).map(|()| true).map_err(|e| e.to_string()),
            Undo::MakeDir(path) => fs::create_dir(path).map(|()| true).map_err(|e| e.to_string()),
            Undo::RemoveFile(path) => fs::remove_file(path).map(|()| true).map_err(|e| e.to_string()),
            Undo::MakeFile(path) => fs::File::create_new(path).map(|_| true).map_err(|e| e.to_string()),
            Undo::Rename(items) => rename_all(&items).map(|()| true),
            Undo::Recycle(items) => {
                shell::recycle(&items.into_iter().map(|(copy, _)| copy).collect::<Vec<_>>())
            }
            Undo::Copy(items) => transfer_groups(&items, false),
            Undo::Move(items) => transfer_groups(&items, true),
            Undo::Extracted(_, made) => take_back(&made, shell::recycle),
        }
    }

    // What did arrive from an operation that stopped halfway; None when nothing did.
    fn arrived(self) -> Option<Undo> {
        let there = |path: &Path| path.symlink_metadata().is_ok();
        match self {
            Undo::Recycle(items) => {
                let items: Vec<_> = items.into_iter().filter(|(copy, source)| came_from(copy, source)).collect();
                (!items.is_empty()).then_some(Undo::Recycle(items))
            }
            // a folder that is on both sides was moved in part: putting it back would be guessing
            Undo::Move(items) => {
                let items: Vec<_> = items.into_iter().filter(|(current, parent)| there(current) && current.file_name().is_some_and(|name| !there(&parent.join(name)))).collect();
                (!items.is_empty()).then_some(Undo::Move(items))
            }
            _ => None,
        }
    }
}

// Only what is still exactly as the job left it: an edited or added file keeps its whole item where it is.
fn take_back(made: &[(PathBuf, jobs::Snapshot)], recycle: impl FnOnce(&[PathBuf]) -> Result<bool, String>) -> Result<bool, String> {
    let there: Vec<_> = made.iter().filter(|(path, _)| path.symlink_metadata().is_ok()).collect();
    let untouched: Vec<PathBuf> = there.iter().filter(|(path, left)| jobs::snapshot(path) == *left).map(|(path, _)| path.clone()).collect();
    let changed = there.len() - untouched.len();
    // what is inside a folder that is going goes with it
    let outermost: Vec<PathBuf> = untouched.iter().filter(|path| !untouched.iter().any(|other| *path != other && path.starts_with(other))).cloned().collect();
    if !outermost.is_empty() && !recycle(&outermost)? {
        return Ok(false);
    }
    if changed > 0 { Err(format!("{changed} {}", tr("changed since, left in place"))) } else { Ok(true) }
}

#[cfg(test)]
mod take_back_tests {
    use super::*;

    #[test]
    fn what_was_edited_after_the_job_is_left_where_it_is() {
        let root = std::env::temp_dir().join(format!("winarchy-takeback-{}", std::process::id()));
        fs::create_dir_all(root.join("folder")).unwrap();
        fs::write(root.join("folder").join("a"), "a").unwrap();
        fs::write(root.join("file"), "b").unwrap();
        let made: Vec<_> = [root.join("folder"), root.join("file"), root.join("gone")].into_iter().map(|path| (path.clone(), jobs::snapshot(&path))).collect();
        fs::write(root.join("folder").join("new"), "mine").unwrap();
        let mut taken = Vec::new();
        let result = take_back(&made, |paths| {
            taken = paths.to_vec();
            Ok(true)
        });
        assert!(result.is_err());
        assert_eq!(taken, [root.join("file")]);
        let _ = fs::remove_dir_all(root);
    }
}

// Another program can create the name while the copy runs: undoing must never take what is not a copy of `source`.
fn came_from(copy: &Path, source: &Path) -> bool {
    let (Ok(new), Ok(old)) = (copy.symlink_metadata(), source.symlink_metadata()) else { return false };
    if new.is_dir() && old.is_dir() {
        return fs::read_dir(copy).is_ok_and(|mut inside| inside.all(|entry| entry.is_ok_and(|entry| came_from(&entry.path(), &source.join(entry.file_name())))));
    }
    // FAT keeps the time in steps of two seconds
    let near = |a: std::time::SystemTime, b| a.duration_since(b).unwrap_or_else(|e| e.duration()) <= std::time::Duration::from_secs(2);
    new.is_file() && old.is_file() && new.len() == old.len() && new.modified().is_ok_and(|a| old.modified().is_ok_and(|b| near(a, b)))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Prompt {
    NewFolder,
    NewFile,
    Rename,
    Tags,
    GitClone,
    CopyTo,
    MoveTo,
    Palette,
    Search,
}

impl Prompt {
    fn label(self) -> &'static str {
        match self {
            Prompt::NewFolder => "New folder name",
            Prompt::NewFile => "New file name",
            Prompt::Rename => "New name",
            Prompt::Tags => "Tags, separated by commas",
            Prompt::GitClone => "Repository URL",
            Prompt::CopyTo => "Copy to this folder",
            Prompt::MoveTo => "Move to this folder",
            Prompt::Palette => "Run command",
            Prompt::Search => "Search in this folder and its subfolders",
        }
    }

    fn uses_destination(self) -> bool {
        matches!(self, Prompt::CopyTo | Prompt::MoveTo)
    }

    fn message(self) -> Message {
        match self {
            Prompt::NewFolder => Message::CreateFolder,
            Prompt::NewFile => Message::CreateFile,
            Prompt::Rename => Message::RenameSelected,
            Prompt::Tags => Message::Tag(true),
            Prompt::GitClone => Message::Git("clone"),
            Prompt::CopyTo => Message::TransferSelected(false),
            Prompt::MoveTo => Message::TransferSelected(true),
            Prompt::Palette => Message::RunPalette,
            Prompt::Search => Message::IndexSearch,
        }
    }
}

fn numbered_names<'a>(items: impl Iterator<Item = (&'a Path, bool)>, stem: &str) -> Vec<(PathBuf, PathBuf)> {
    items
        .enumerate()
        .map(|(index, (path, is_directory))| {
            let extension = if is_directory { String::new() } else { path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default() };
            (path.to_owned(), path.with_file_name(format!("{stem} ({}){extension}", index + 1)))
        })
        .collect()
}

// Pairs are (new, original); what is inside a renamed folder goes with it.
fn rebase(path: &Path, pairs: &[(PathBuf, PathBuf)]) -> Option<PathBuf> {
    pairs.iter().find_map(|(new, original)| {
        let rest = path.strip_prefix(original).ok()?;
        Some(if rest.as_os_str().is_empty() { new.clone() } else { new.join(rest) })
    })
}

fn follow(saved: &mut settings::Settings, pairs: &[(PathBuf, PathBuf)]) {
    saved.tags = std::mem::take(&mut saved.tags).into_iter().map(|(path, tags)| (rebase(&path, pairs).unwrap_or(path), tags)).collect();
    for path in saved.pinned.iter_mut().chain(&mut saved.favorites) {
        if let Some(new) = rebase(path, pairs) {
            *path = new;
        }
    }
}

// Orders the renames so each name is free when its turn comes; only a loop needs a temporary name.
fn rename_steps(pairs: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, PathBuf)> {
    let key = |path: &Path| path.as_os_str().to_ascii_lowercase();
    let mut waiting: std::collections::HashMap<_, _> = pairs.iter().map(|pair| (key(&pair.0), pair.clone())).collect();
    let mut steps = Vec::new();
    for (from, _) in pairs {
        let mut chain = Vec::new();
        let mut next = waiting.remove(&key(from));
        while let Some(pair) = next {
            next = waiting.remove(&key(&pair.1));
            chain.push(pair);
        }
        let looped = chain.len() > 1 && key(&chain[chain.len() - 1].1) == key(&chain[0].0);
        let parked = if looped { chain.pop() } else { None }.map(|(from, to)| {
            let parking = from.with_file_name(format!(".winarchy-rename-{}", std::process::id()));
            steps.push((from, parking.clone()));
            (parking, to)
        });
        steps.extend(chain.into_iter().rev());
        steps.extend(parked);
    }
    steps
}

// Stops at the first failure and puts back what it had already renamed.
fn rename_all(pairs: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    let steps = rename_steps(pairs);
    for (done, (from, to)) in steps.iter().enumerate() {
        if let Err(error) = shell::rename(from, to) {
            let stuck: Vec<String> = steps[..done].iter().rev().filter(|(from, to)| shell::rename(to, from).is_err()).map(|(_, to)| to.display().to_string()).collect();
            return Err(if stuck.is_empty() { error } else { format!("{error} ({})", stuck.join(", ")) });
        }
    }
    Ok(())
}

// One operation per destination folder: item by item, thousands of files take minutes.
fn transfer_groups(items: &[(PathBuf, PathBuf)], move_items: bool) -> Result<bool, String> {
    let mut folders: std::collections::BTreeMap<&Path, Vec<PathBuf>> = Default::default();
    for (path, folder) in items {
        folders.entry(folder).or_default().push(path.clone());
    }
    folders.into_iter().try_fold(true, |done, (folder, paths)| shell::transfer(&paths, folder, move_items).map(|ok| done && ok))
}

fn undo_for_transfer(paths: &[PathBuf], destination: &Path, cut: bool) -> Option<Undo> {
    let mut created = Vec::new();
    for path in paths {
        let target = destination.join(path.file_name()?);
        if path.parent()? == destination || target.exists() {
            continue;
        }
        created.push((target, path.clone()));
    }
    if created.is_empty() {
        None
    } else if cut {
        created
            .iter()
            .map(|(target, original)| Some((target.clone(), original.parent()?.to_path_buf())))
            .collect::<Option<_>>()
            .map(Undo::Move)
    } else {
        Some(Undo::Recycle(created))
    }
}

#[derive(Clone)]
enum Message {
    Dropped(DroppedData),
    NewWindow,
    NewTab,
    Back,
    Forward,
    CreateFile,
    CopyPath(bool),
    DeletePermanently,
    ShowInFolder,
    CreateShortcut,
    OpenTerminal,
    CloseTab,
    CloseTabAt(usize),
    DuplicateTab,
    ReopenTab,
    CloseOtherTabs,
    NextTab,
    MoveTab(isize),
    RunPalette,
    IndexSearch,
    IndexSearched((u64, u64), Result<directory::Hits, String>),
    SwitchTab(usize),
    ToggleRecursive,
    ToggleHidden,
    ToggleExtensions,
    ToggleFastCopy,
    ToggleExtractOnOpen,
    Convert(media::Preset),
    Converted(Vec<String>),
    ConvertTick,
    CancelConvert,
    UseForArchives,
    Command(String),
    Crumb(String),
    Archive(archive_view::Msg),
    FocusDialog(bool),
    Ignore,
    RunVerb(&'static str),
    OpenWithApp(PathBuf),
    EmptyRecycleBin,
    OpenRecycleBin,
    RestoreSelected,
    Hash,
    Hashed(PathBuf, Result<String, String>),
    FolderSize,
    FolderSized(PathBuf, u64, u64),
    Thumbs(u64, Vec<(PathBuf, PathBuf)>, Vec<thumbs::Job>),
    TogglePin,
    Eject(PathBuf),
    RefreshDrives,
    ToggleFavorite,
    OpenView(Place),
    PinDown(PathBuf),
    // folder, item, whether it replaces the selection
    RevealItem(PathBuf, PathBuf, bool),
    PinLinks(std::collections::HashMap<PathBuf, PathBuf>),
    PinHover(Option<PathBuf>),
    TogglePlaces,
    OpenPin(PathBuf),
    MovePin(i32),
    OpenEditor,
    OpenSettings,
    OpenStorageSense,
    PasteShortcut,
    Git(&'static str),
    GitBranch(PathBuf, Option<String>),
    GitDone(&'static str, Result<String, String>),
    SelectNone,
    InvertSelection,
    CycleLanguage,
    CycleLayout,
    CycleGroup,
    TogglePane,
    Ask(Prompt),
    Confirm,
    CancelPrompt,
    EditAddress,
    Share,
    Tag(bool),
    Undo,
    Redo,
    UndoComplete(Result<bool, String>),
    Sort(SortKey),
    Clip(bool),
    Refresh,
    Focus(bool),
    FocusList,
    // Only sent while measuring: false once the list is laid out, true once it is on screen.
    Settled(bool),
    PromptFocused,
    RestoreAll,
    ConfirmPurge,
    CancelPurge,
    FocusPurge,
    Purged(Vec<String>),
    Resize(WindowSize),
    MarqueeStart(f64, f64),
    MarqueeMove(bool),
    MarqueeEnd,
    ResizeStart(Column, f64),
    ResizeDrag(f64, bool),
    ResizeEnd,
    HandleHover(Option<Column>),
    CloseHover(Option<usize>),
    SubfoldersHover(bool),
    BarAnchor(f64, f64),
    OpenDropdown(MenuKind),
    ContextItem(PathBuf, f64, f64),
    ContextBackground(f64, f64),
    ContextSide(PathBuf, f64, f64),
    CloseMenu,
    MenuCommand(String),
    SidebarStart(f64),
    SidebarDrag(f64, bool),
    SidebarEnd,
    ResetColumns,
    Key(keys::Receiver, Option<keys::Key>),
    RetryFocus,
    Paste,
    Filter(String),
    Address(String),
    NewFolderName(String),
    CreateFolder,
    FolderCreated(PathBuf, String, Result<(), String>),
    Selection(PathBuf, bool),
    SelectAll(bool),
    RenameSelected,
    RenameComplete(PathBuf, String, Result<Vec<(PathBuf, PathBuf)>, String>),
    DeleteSelected,
    DeleteComplete(PathBuf, Result<bool, String>),
    TransferDestination(String),
    TransferSelected(bool),
    TransferComplete(bool, Result<bool, String>, Option<Undo>),
    #[cfg(windows)]
    ThemeChanged(Result<usize, String>),
    Go,
    RowClick(PathBuf),
    OpenInTab(PathBuf),
    RowHover(Option<PathBuf>),
    RowDrag(PathBuf),
    PinDrag(PathBuf),
    DragStarted(PathBuf, bool),
    DragEnded((i32, i32), bool),
    DroppedOnSidebar(DroppedData),
    NativeMenu,
    ContextKey(Option<PathBuf>, Option<(f64, f64)>),
    NativeMenuRun,
    OpenFolder(PathBuf),
    OpenFile(PathBuf),
    OpenTarget((usize, Place, PathBuf), PathBuf),
    FollowLink((usize, Place, PathBuf), PathBuf),
    LinkFailed((usize, Place, PathBuf), String),
    Parent,
    Loaded(u64, PathBuf, Result<inside::Listing, String>),
    /// What was unpacked to preview an item that is inside an archive.
    Peeked(PathBuf, Option<PathBuf>),
    DirChanged(PathBuf, bool),
    Searched(u64, PathBuf, directory::Batch),
}

/// What is also possible inside an archive that can be changed.
fn changes_archive(message: &Message) -> bool {
    use Message::*;
    matches!(message, Dropped(_) | Paste | CreateFolder | RenameSelected | DeleteSelected | DeletePermanently | Ask(Prompt::NewFolder | Prompt::Rename))
}

/// What can be done to something inside an archive that is only read. Every message is named, so that a new one has to say.
fn inside_allows(message: &Message) -> bool {
    use Message::*;
    match message {
        Dropped(_) | CreateFile | DeletePermanently | ShowInFolder | CreateShortcut | OpenTerminal | ToggleRecursive | RunVerb(_) | OpenWithApp(_) | Hash | FolderSize | TogglePin | ToggleFavorite
        | OpenEditor | PasteShortcut | Convert(_) | Git(_) | Share | Tag(_) | Clip(true) | Paste | CreateFolder | RenameSelected | DeleteSelected | TransferSelected(_) | NativeMenu | NativeMenuRun => false,
        Ask(prompt) => !matches!(prompt, Prompt::NewFolder | Prompt::NewFile | Prompt::Rename | Prompt::CopyTo | Prompt::MoveTo | Prompt::Tags | Prompt::GitClone),
        Archive(message) => !matches!(message, Msg::Quick | Msg::CompressDialog | Msg::Browse),
        NewWindow | NewTab | Back | Forward | CopyPath(_) | CloseTab | CloseTabAt(_) | DuplicateTab | ReopenTab | CloseOtherTabs | NextTab | MoveTab(_) | RunPalette | IndexSearch | IndexSearched(..) | Converted(_) | ConvertTick | CancelConvert
        | SwitchTab(_) | ToggleHidden | ToggleExtensions | ToggleFastCopy | ToggleExtractOnOpen | UseForArchives | Command(_) | Crumb(_) | FocusDialog(_) | Ignore | EmptyRecycleBin | OpenRecycleBin | RestoreSelected | Hashed(..)
        | FolderSized(..) | Thumbs(..) | Eject(_) | RefreshDrives | OpenView(_) | PinDown(_) | RevealItem(..) | PinLinks(_) | PinHover(_) | TogglePlaces | OpenPin(_) | MovePin(_) | OpenSettings
        | OpenStorageSense | GitBranch(..) | GitDone(..) | SelectNone | InvertSelection | CycleLanguage | CycleLayout | CycleGroup | TogglePane | Confirm | CancelPrompt | EditAddress | Undo | Redo
        | UndoComplete(_) | Sort(_) | Clip(false) | Refresh | Focus(_) | FocusList | Settled(_) | PromptFocused | RestoreAll | ConfirmPurge | CancelPurge | FocusPurge | Purged(_) | Resize(_)
        | MarqueeStart(..) | MarqueeMove(_) | MarqueeEnd | ResizeStart(..) | ResizeDrag(..) | ResizeEnd | HandleHover(_) | CloseHover(_) | SubfoldersHover(_) | BarAnchor(..) | OpenDropdown(_)
        | ContextItem(..) | ContextBackground(..) | ContextSide(..) | CloseMenu | MenuCommand(_) | SidebarStart(_) | SidebarDrag(..) | SidebarEnd | ResetColumns | Key(..) | RetryFocus | Filter(_)
        | Address(_) | NewFolderName(_) | FolderCreated(..) | Selection(..) | SelectAll(_) | RenameComplete(..) | DeleteComplete(..) | TransferDestination(_) | TransferComplete(..) | Go | RowClick(_)
        | OpenInTab(_) | RowHover(_) | RowDrag(_) | PinDrag(_) | DragStarted(..) | DragEnded(..) | DroppedOnSidebar(_) | ContextKey(..) | OpenFolder(_) | OpenFile(_) | OpenTarget(..) | FollowLink(..)
        | LinkFailed(..) | Parent | Loaded(..) | Peeked(..) | DirChanged(..) | Searched(..) => true,
        #[cfg(windows)]
        ThemeChanged(_) => true,
    }
}

struct Explorer {
    address: String,
    tabs: Vec<PathBuf>,
    closed_tabs: Vec<PathBuf>,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    active_tab: usize,
    filter: String,
    clipboard: Vec<PathBuf>,
    clipboard_cut: bool,
    undo: Vec<Undo>,
    redo: Vec<Undo>,
    pending_inverse: Option<Undo>,
    redoing: bool,
    details: String,
    git_branch: Option<String>,
    notice: Option<String>,
    preview: String,
    preview_image: Option<PathBuf>,
    show_hidden: bool,
    hide_extensions: bool,
    fast_copy: bool,
    extract_on_open: bool,
    language: &'static str,
    layout: Layout,
    group: Group,
    columns: Columns,
    hide_pane: bool,
    window_width: f64,
    window_height: f64,
    menu: Option<(f64, f64, MenuKind)>,
    bar_anchor: (f64, f64),
    last_click: Option<(PathBuf, std::time::Instant)>,
    anchor: Option<PathBuf>,
    cursor: Option<PathBuf>,
    menu_focus: Option<usize>,
    menu_closed_at: Option<std::time::Instant>,
    hovered_row: Option<PathBuf>,
    drag_polling: bool,
    last_drag_end: Option<std::time::Instant>,
    caption_styled: bool,
    dragged: HashSet<PathBuf>,
    pin_drag: Option<PathBuf>,
    type_ahead: (String, std::time::Instant),
    filter_ref: ElementRef<TextBox>,
    refresh_ref: ElementRef<Button>,
    hovered_handle: Option<Column>,
    hovered_close: Option<usize>,
    hovered_subfolders: bool,
    walk: Option<std::sync::Arc<directory::Walk>>,
    searching: bool,
    drag: Option<(Column, f64, f64)>,
    marquee: Option<Marquee>,
    terminal: String,
    sidebar_width: f64,
    sidebar_drag: Option<(f64, f64)>,
    recursive: bool,
    search_note: &'static str,
    sort: SortKey,
    descending: bool,
    new_folder_name: String,
    transfer_destination: String,
    path: PathBuf,
    load_generation: u64,
    search_generation: u64,
    entries: Vec<std::sync::Arc<Entry>>,
    selected: HashSet<PathBuf>,
    deleting: bool,
    converting: Option<Converting>,
    transferring: bool,
    status: String,
    has_error: bool,
    theme: Option<Theme>,
    theme_version: u64,
    address_ref: ElementRef<TextBox>,
    prompt_ref: ElementRef<TextBox>,
    prompt: Option<Prompt>,
    editing_address: bool,
    focus_prompt: bool,
    focus_requested: bool,
    loaded: bool,
    focus_attempts: u8,
    places: Vec<(String, PathBuf)>,
    drives: Vec<directory::Drive>,
    pinned: Vec<PathBuf>,
    favorites: Vec<PathBuf>,
    bin_origins: std::collections::HashMap<PathBuf, PathBuf>,
    // Recycle Bin items waiting for the delete confirmation; empty while no dialog is open.
    asking: Option<Erase>,
    cancel_ref: ElementRef<Button>,
    dialog_ref: ElementRef<TextBox>,
    password_ref: ElementRef<PasswordBox>,
    archives: archive_view::Archives,
    thumbs: std::sync::Arc<std::collections::HashMap<PathBuf, PathBuf>>,
    open_with: Vec<(String, PathBuf, Option<PathBuf>)>,
    view: Place,
    pin_armed: Option<PathBuf>,
    shell_views: Option<shell_windows::Registry>,
    shell_attempts: u8,
    // items "Show in folder" asked for, selected once the listing arrives
    revealing: Vec<PathBuf>,
    // pinned .lnk files that point at a folder, with that folder
    pin_links: std::collections::HashMap<PathBuf, PathBuf>,
    pins_checked: Vec<PathBuf>,
    hovered_pin: Option<PathBuf>,
    places_list: bool,
    tags: std::collections::BTreeMap<PathBuf, Vec<String>>,
    list_width: f64,
}

impl Component for Explorer {
    type Input = PathBuf;
    type Message = Message;

    fn create(input: &PathBuf, context: &ComponentContext<Self>) -> Self {
        let saved = settings::load();
        let target = launch_target();
        let (tabs, active_tab, path) = (vec![input.clone()], 0, input.clone());
        i18n::set_choice(&saved.language);
        #[cfg(windows)]
        let theme_watcher = Theme::start_watching();
        let (theme, status, has_error) = match Theme::load() {
            Ok(theme) => (theme, tr("Loading folder…").to_owned(), false),
            Err(error) => (
                None,
                format!("{}: {error}", tr("Winarchy theme could not be loaded")),
                true,
            ),
        };
        let mut app = Self {
            address: path.to_string_lossy().into_owned(),
            tabs,
            closed_tabs: Vec::new(),
            back: Vec::new(),
            forward: Vec::new(),
            active_tab,
            filter: String::new(),
            clipboard: Vec::new(),
            clipboard_cut: false,
            undo: Vec::new(),
            redo: Vec::new(),
            pending_inverse: None,
            redoing: false,
            details: String::new(),
            git_branch: None,
            notice: None,
            preview: String::new(),
            preview_image: None,
            show_hidden: saved.show_hidden,
            hide_extensions: saved.hide_extensions,
            fast_copy: saved.fast_copy,
            extract_on_open: saved.extract_on_open,
            language: i18n::choice(),
            layout: Layout::from_name(&saved.layout),
            group: Group::from_name(&saved.group),
            columns: Columns::from_saved(saved.size_width, saved.modified_width),
            tags: saved.tags.clone(),
            drag: None,
            marquee: None,
            sidebar_width: if saved.sidebar_width > 0.0 { saved.sidebar_width.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH) } else { SIDEBAR_DEFAULT_WIDTH },
            sidebar_drag: None,
            terminal: saved.terminal.clone(),
            hide_pane: saved.hide_pane,
            window_height: 600.0,
            menu: None,
            bar_anchor: (0.0, 0.0),
            last_click: None,
            anchor: None,
            cursor: None,
            menu_focus: None,
            menu_closed_at: None,
            hovered_row: None,
            drag_polling: false,
            last_drag_end: None,
            caption_styled: false,
            dragged: HashSet::new(),
            pin_drag: None,
            type_ahead: (String::new(), std::time::Instant::now()),
            filter_ref: ElementRef::new(),
            refresh_ref: ElementRef::new(),
            hovered_handle: None,
            hovered_close: None,
            hovered_subfolders: false,
            walk: None,
            searching: false,
            window_width: DEFAULT_LIST_WIDTH + SIDEBAR_DEFAULT_WIDTH + SPLITTER_WIDTH + SCROLL_ALLOWANCE + 2.0 * WINDOW_MARGIN,
            recursive: false,
            search_note: "",
            sort: SortKey::from_name(&saved.sort),
            descending: saved.descending,
            new_folder_name: String::new(),
            transfer_destination: String::new(),
            path: path.clone(),
            load_generation: 0,
            search_generation: 0,
            entries: Vec::new(),
            selected: target.and_then(|(_, item)| item).into_iter().collect(),
            deleting: false,
            converting: None,
            transferring: false,
            status,
            has_error,
            theme,
            theme_version: 0,
            address_ref: ElementRef::new(),
            prompt_ref: ElementRef::new(),
            prompt: None,
            editing_address: false,
            focus_prompt: false,
            focus_requested: false,
            loaded: false,
            focus_attempts: 0,
            places: directory::places(),
            drives: directory::drives(),
            pinned: saved.pinned.clone(),
            favorites: saved.favorites.clone(),
            bin_origins: std::collections::HashMap::new(),
            asking: None,
            cancel_ref: ElementRef::new(),
            dialog_ref: ElementRef::new(),
            password_ref: ElementRef::new(),
            archives: Default::default(),
            thumbs: std::sync::Arc::default(),
            open_with: Vec::new(),
            view: Place::Folder,
            pin_armed: None,
            shell_views: None,
            shell_attempts: 0,
            revealing: Vec::new(),
            pin_links: Default::default(),
            pins_checked: Vec::new(),
            hovered_pin: None,
            places_list: saved.places_list,
            list_width: DEFAULT_LIST_WIDTH,
        };
        app.queue_load(path, context);
        let _task = context.spawn_background(|_| {
            inside::sweep(false);
            Message::Archive(Msg::Found(inside::abandoned()))
        });
        if let Some(archive) = launch_extracts(&launch_args(), saved.extract_on_open) {
            app.extract_beside(archive, context);
        }
        match keys::install() {
            Ok(receiver) => app.watch_keys(receiver, context),
            Err(error) => {
                app.status = format!("{}: {error}", tr("Keyboard shortcuts unavailable"));
                app.has_error = true;
            }
        }
        #[cfg(windows)]
        match theme_watcher {
            Ok(handle) => app.watch_theme_handle(handle, context),
            Err(error) => {
                app.status = format!("{}: {error}", tr("Theme watch failed"));
                app.has_error = true;
            }
        }
        app
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        self.sync_shell(context);
        // the keys reach here where the menu entries are disabled
        // letting go of a drag over its own window is not asking for anything
        let own_drop = matches!(message, Message::Dropped(_)) && self.own_drag();
        if self.acts_inside() && (own_drop || !self.allows(&message)) {
            if !own_drop {
                self.status = match self.read_only_here().filter(|_| changes_archive(&message)) {
                    Some(why) => format!("{}: {}", tr("This archive can only be read"), tr(why)),
                    None => tr("That cannot be done inside an archive; extract it first").to_owned(),
                };
            }
            return;
        }
        self.handle(message, context);
        self.peek(context);
    }

    fn view(&self, _input: &PathBuf, context: &mut ViewContext<Self>) -> View {
        self.draw(context)
    }
}

impl Explorer {
    fn own_drag(&self) -> bool {
        self.drag_polling || self.last_drag_end.is_some_and(|end| end.elapsed() < OWN_DROP_WINDOW)
    }

    /// The folder, zip or 7z in the list that takes what is dropped on the row with that name. Favorites, recent
    /// files and search results can show the same name twice, and then it is said and none does.
    fn taker(&mut self, name: &str) -> Result<Option<std::sync::Arc<Entry>>, ()> {
        let mut named = self.entries.iter().filter(|entry| entry.name == name && (entry.is_directory || archive_view::takes_files(&entry.path)));
        let found = named.next().cloned();
        if named.next().is_some() {
            self.status = tr("Several items here have that name: open the folder of the one you want").to_owned();
            self.has_error = true;
            return Err(());
        }
        Ok(found)
    }

    fn handle(&mut self, message: Message, context: &ComponentContext<Self>) {
        match message {
            Message::RevealItem(folder, item, replace) => {
                let active = (self.tabs.get(self.active_tab) == Some(&folder)).then_some(self.active_tab);
                let Some(index) = active.or_else(|| self.tabs.iter().position(|tab| *tab == folder)) else { return };
                if replace {
                    self.revealing.clear();
                    self.selected.clear();
                }
                self.revealing.push(item);
                self.filter.clear();
                if index != self.active_tab {
                    self.update(Message::SwitchTab(index), context);
                } else {
                    // reloads even the same folder: a file that was just downloaded may not be listed yet
                    self.navigate(folder, context);
                }
            }
            Message::PinLinks(links) => self.pin_links = links,
            Message::PinHover(path) => self.hovered_pin = path,
            Message::TogglePlaces => {
                self.places_list = !self.places_list;
                self.save_settings();
            }
            Message::Address(address) => self.address = address,
            Message::Filter(filter) => {
                self.filter = filter;
                self.refresh_status();
            }
            // `$R…` files are never opened, copied or renamed in place
            Message::Clip(_) | Message::CopyPath(_) | Message::RenameSelected | Message::TransferSelected(_) if self.selected.iter().any(|path| self.bin_origins.contains_key(path)) => {
                self.status = tr("Restore the items first").to_owned();
            }
            Message::OpenFolder(path) | Message::OpenFile(path) | Message::OpenInTab(path) if self.bin_origins.contains_key(&path) => {
                self.status = tr("Restore the items first").to_owned();
            }
            Message::Clip(_) if self.acts_inside() => self.copy_from_inside(context),
            Message::Clip(cut) => {
                if !self.selected.is_empty() {
                    self.clipboard = self.selected.iter().cloned().collect();
                    self.clipboard_cut = cut;
                    let shared = clipboard::set_files(&self.clipboard, cut);
                    self.has_error = shared.is_err();
                    self.status = match shared {
                        Ok(()) => format!(
                            "{} {} {}",
                            self.clipboard.len(),
                            tr("items"),
                            tr(if cut { "cut" } else { "copied" })
                        ),
                        Err(error) => format!("{}: {error}", tr("Clipboard failed")),
                    };
                }
            }
            Message::Paste => self.paste(context),
            Message::Undo => self.step_history(false, context),
            Message::Redo => self.step_history(true, context),
            Message::Dropped(DroppedData::StorageItems(items)) if self.acts_inside() => {
                let sources = items.into_iter().map(|item| PathBuf::from(item.path)).collect();
                self.edit_archive(self.change_here(Change::Add { sources, recycle: false }), context);
            }
            Message::Dropped(DroppedData::StorageItems(items)) => {
                let takers = !self.own_drag() && self.view != Place::RecycleBin && self.entries.iter().any(|entry| archive_view::takes_files(&entry.path));
                let (x, y) = shell::cursor_pos();
                if takers && let Some((_, _, name, _)) = scroll::locate(x, y) {
                    let Ok(taker) = self.taker(&name) else { return };
                    if let Some(archive) = taker.filter(|entry| !entry.is_directory) {
                        let sources = items.into_iter().map(|item| PathBuf::from(item.path)).collect();
                        self.edit_archive(Some(Edit::new(archive.path.clone(), PathBuf::new(), Change::Add { sources, recycle: false })), context);
                        return;
                    }
                }
                // in the Recycle Bin `path` is still the folder left behind
                if !(self.deleting || self.transferring || self.view == Place::RecycleBin) {
                    // dragging items out of this folder and releasing over the window must not duplicate them
                    let paths: Vec<PathBuf> = items.into_iter().map(|item| PathBuf::from(item.path)).filter(|path| path.parent() != Some(self.path.as_path())).collect();
                    if !paths.is_empty() {
                        self.begin_transfer(paths, false, self.path.clone(), tr("Copying dropped items…"), context);
                    }
                }
            }
            Message::Dropped(_) => {}
            Message::Back | Message::Forward => {
                let backwards = matches!(message, Message::Back);
                let (from, to) = if backwards { (&mut self.back, &mut self.forward) } else { (&mut self.forward, &mut self.back) };
                if let Some(path) = from.pop() {
                    to.push(self.path.clone());
                    self.load_path(path, context);
                }
            }
            Message::CreateFile => {
                let name = self.new_folder_name.trim().to_owned();
                if self.deleting || self.transferring {
                    return;
                }
                if !is_single_name(&name) {
                    self.status = tr("Enter a single file name").to_owned();
                    self.has_error = true;
                    return;
                }
                let file = self.path.join(&name);
                match shell::create_item(&file, false) {
                    Ok(()) => {
                        self.record(Undo::RemoveFile(file));
                        self.new_folder_name.clear();
                        self.load_path(self.path.clone(), context);
                    }
                    Err(error) => {
                        self.status = format!("{}: {error}", tr("Could not create file"));
                        self.has_error = true;
                    }
                }
            }
            Message::CopyPath(quoted) => {
                let text = if self.selected.is_empty() {
                    if quoted { format!("\"{}\"", self.path.display()) } else { self.path.to_string_lossy().into_owned() }
                } else {
                    let mut paths: Vec<_> = self
                        .selected
                        .iter()
                        .map(|p| if quoted { format!("\"{}\"", p.display()) } else { p.to_string_lossy().into_owned() })
                        .collect();
                    paths.sort();
                    paths.join("\r\n")
                };
                match clipboard::set_text(&text) {
                    Ok(()) => {
                        self.has_error = false;
                        self.status = tr("Path copied").to_owned();
                    }
                    Err(error) => {
                        self.has_error = true;
                        self.status = format!("{}: {error}", tr("Clipboard failed"));
                    }
                }
            }
            Message::Eject(path) => {
                if let Err(error) = shell::eject(&path) {
                    self.status = format!("{}: {error}", tr("Could not eject"));
                    self.has_error = true;
                }
                let _task = context.spawn_background(|_| {
                    std::thread::sleep(std::time::Duration::from_millis(DRIVE_RESCAN_DELAY_MS));
                    Message::RefreshDrives
                });
            }
            Message::ToggleFavorite => {
                self.favorites = settings::load().favorites;
                let chosen: Vec<PathBuf> = self.selected.iter().cloned().collect();
                let all = !chosen.is_empty() && chosen.iter().all(|path| self.favorites.contains(path));
                if all {
                    self.favorites.retain(|path| !chosen.contains(path));
                } else {
                    for path in chosen {
                        if !self.favorites.contains(&path) {
                            self.favorites.push(path);
                        }
                    }
                }
                let favorites = self.favorites.clone();
                self.store(|saved| saved.favorites = favorites);
                if self.view == Place::Favorites {
                    self.update(Message::OpenView(Place::Favorites), context);
                }
            }
            Message::OpenView(view) => {
                self.asking = None;
                self.load_generation += 1;
                self.view = view;
                self.recursive = false;
                self.selected.clear();
                self.address = tr(view.title()).to_owned();
                self.entries = match view {
                    Place::Favorites => {
                        self.favorites = settings::load().favorites;
                        self.favorites.iter().filter_map(|path| directory::entry_at(path)).map(std::sync::Arc::new).collect()
                    }
                    Place::Recent => directory::recent(RECENT_LIMIT).into_iter().map(std::sync::Arc::new).collect(),
                    Place::ThisPc => directory::drives()
                        .iter()
                        .filter_map(|drive| directory::entry_at(&drive.path).map(|entry| Entry { name: drive.label.clone(), ..entry }))
                        .map(std::sync::Arc::new)
                        .collect(),
                    Place::RecycleBin => {
                        let items = directory::recycle_bin();
                        self.bin_origins = items.iter().map(|(entry, original)| (entry.path.clone(), original.clone())).collect();
                        items.into_iter().map(|(entry, _)| std::sync::Arc::new(entry)).collect()
                    }
                    Place::Folder | Place::Search => Vec::new(),
                };
                if view != Place::Recent {
                    self.apply_sort();
                }
                self.request_thumbs(context);
                self.loaded = true;
                self.has_error = false;
                self.refresh_status();
            }
            Message::PinDown(path) => {
                self.pin_armed = Some(path.clone());
                self.update(Message::PinDrag(path), context);
            }
            Message::OpenPin(path) => {
                if self.pin_armed.take().as_ref() != Some(&path) {
                    return;
                }
                if let Some(folder) = self.pin_links.get(&path) {
                    self.navigate(folder.clone(), context);
                } else if path.is_dir() || archive_view::is_archive(&path) {
                    self.navigate(path, context);
                } else {
                    self.update(Message::OpenFile(path), context);
                }
            }
            Message::MovePin(delta) => {
                self.pinned = settings::load().pinned;
                if let Some(index) = self.pinned.iter().position(|pin| self.pin_points_at(pin, &self.path)) {
                    let target = (index as i32 + delta).clamp(0, self.pinned.len() as i32 - 1) as usize;
                    let moved = self.pinned.remove(index);
                    self.pinned.insert(target, moved);
                    let pinned = self.pinned.clone();
                    self.store(|saved| saved.pinned = pinned);
                }
            }
            Message::TogglePin => {
                self.pinned = settings::load().pinned;
                let target = self.pin_target();
                match self.pinned.iter().position(|pin| self.pin_points_at(pin, &target)) {
                    Some(index) => {
                        self.pinned.remove(index);
                    }
                    None => self.pinned.push(target),
                }
                let pinned = self.pinned.clone();
                self.store(|saved| saved.pinned = pinned);
            }
            Message::OpenSettings => {
                self.save_settings();
                if let Some(path) = settings::location() {
                    self.update(Message::OpenFile(path), context);
                }
            }
            Message::OpenEditor => {
                use std::os::windows::process::CommandExt;
                let target = match self.selected.iter().next() {
                    Some(path) if self.selected.len() == 1 => path.clone(),
                    _ => self.path.clone(),
                };
                // code.cmd is spawned directly so Rust escapes the argument; going through cmd /c would run `&` in a file name.
                let opened = std::process::Command::new("code.cmd")
                    .arg(&target)
                    .creation_flags(0x0800_0000)
                    .spawn();
                if let Err(error) = opened {
                    self.status = format!("{}: {error}", tr("Could not run"));
                    self.has_error = true;
                }
            }
            Message::OpenStorageSense => {
                // sin Explorer Configuración no abre; el liberador de espacio clásico sí
                let target = if shell::explorer_is_shell() { "ms-settings:storagesense" } else { "cleanmgr.exe" };
                if let Err(error) = shell::execute("open", target, None) {
                    self.status = format!("{}: {error}", tr("Could not run"));
                    self.has_error = true;
                }
            }
            Message::OpenTerminal => {
                use std::os::windows::process::CommandExt;
                let mut custom = self.terminal.split_whitespace();
                let opened = match custom.next() {
                    Some(program) => std::process::Command::new(program)
                        .creation_flags(0x0800_0000)
                        .args(custom.map(|arg| arg.replace("{path}", &self.path.to_string_lossy())))
                        .current_dir(&self.path)
                        .spawn(),
                    None => std::process::Command::new("wt.exe").arg("-d").arg(&self.path).spawn(),
                }
                    .or_else(|_| {
                        std::process::Command::new("cmd.exe")
                            .args(["/c", "start", "cmd.exe"])
                            .current_dir(&self.path)
                            .spawn()
                    });
                self.has_error = opened.is_err();
                if let Err(error) = opened {
                    self.status = format!("{}: {error}", tr("Could not open terminal"));
                }
            }
            Message::NewTab => {
                self.tabs.push(self.path.clone());
                self.active_tab = self.tabs.len() - 1;
            }
            Message::CloseTab => {
                if self.tabs.len() > 1 {
                    self.closed_tabs.push(self.tabs.remove(self.active_tab));
                    self.active_tab = self.active_tab.min(self.tabs.len() - 1);
                    self.back.clear();
                    self.forward.clear();
                    self.load_path(self.tabs[self.active_tab].clone(), context);
                }
            }
            Message::CloseTabAt(index) => {
                if self.tabs.len() > 1 && index < self.tabs.len() {
                    self.update(Message::SwitchTab(index), context);
                    self.update(Message::CloseTab, context);
                }
            }
            Message::DuplicateTab => {
                self.tabs.insert(self.active_tab + 1, self.path.clone());
                self.active_tab += 1;
            }
            Message::ReopenTab => {
                if let Some(path) = self.closed_tabs.pop() {
                    self.tabs.push(path.clone());
                    self.active_tab = self.tabs.len() - 1;
                    self.back.clear();
                    self.forward.clear();
                    self.load_path(path, context);
                }
            }
            Message::CloseOtherTabs => {
                let keep = self.tabs.swap_remove(self.active_tab);
                self.closed_tabs.append(&mut self.tabs);
                self.tabs.push(keep);
                self.active_tab = 0;
            }
            Message::NextTab => {
                let next = (self.active_tab + 1) % self.tabs.len();
                self.update(Message::SwitchTab(next), context);
            }
            Message::MoveTab(delta) => {
                let target = self.active_tab as isize + delta;
                if (0..self.tabs.len() as isize).contains(&target) {
                    self.tabs.swap(self.active_tab, target as usize);
                    self.active_tab = target as usize;
                }
            }
            Message::IndexSearch => {
                let term = self.new_folder_name.trim().to_owned();
                if term.is_empty() || self.view != Place::Folder {
                    return;
                }
                self.new_folder_name.clear();
                self.leave_prompt(context);
                self.status = tr("Searching…").to_owned();
                self.has_error = false;
                // a second search replaces the first even if that one answers later
                self.search_generation += 1;
                let (scope, generation) = (self.path.clone(), (self.load_generation, self.search_generation));
                let _task = context.spawn_background(move |_| Message::IndexSearched(generation, directory::search_names(&scope, &term)));
            }
            Message::IndexSearched(generation, result) => {
                if generation != (self.load_generation, self.search_generation) {
                    return;
                }
                match result {
                    Ok(hits) => {
                        self.load_generation += 1;
                        self.view = Place::Search;
                        self.selected.clear();
                        self.entries = hits.entries.into_iter().map(std::sync::Arc::new).collect();
                        self.search_note = hits.note;
                        self.searching = false;
                        self.address = tr(Place::Search.title()).to_owned();
                        self.apply_sort();
                        self.request_thumbs(context);
                        self.loaded = true;
                        self.refresh_status();
                        self.update(Message::FocusList, context);
                    }
                    Err(error) => {
                        self.has_error = true;
                        self.status = error;
                    }
                }
            }
            Message::RunPalette => {
                let needle = self.new_folder_name.trim().to_lowercase();
                let candidates: Vec<Command> = self
                    .commands()
                    .into_iter()
                    .filter(|c| c.enabled && !needle.is_empty() && !matches!(c.message, Some(Message::CloseMenu | Message::OpenWithApp(_)) | None) && c.label.to_lowercase().contains(&needle))
                    .collect();
                let found = match candidates.iter().position(|c| c.label.to_lowercase() == needle) {
                    Some(exact) => candidates.into_iter().nth(exact),
                    None if candidates.len() == 1 => candidates.into_iter().next(),
                    None => None,
                };
                match found {
                    Some(command) => {
                        self.new_folder_name.clear();
                        self.leave_prompt(context);
                        self.update(Message::Command(command.label), context);
                    }
                    None => {
                        self.has_error = true;
                        self.status = tr("No matching command").to_owned();
                    }
                }
            }
            Message::SwitchTab(index) => {
                if index < self.tabs.len() && index != self.active_tab {
                    self.active_tab = index;
                    self.back.clear();
                    self.forward.clear();
                    self.load_path(self.tabs[index].clone(), context);
                }
            }
            Message::NewWindow => {
                let folder = match self.selected.iter().collect::<Vec<_>>()[..] {
                    [path] if self.is_folder(path) && !self.bin_origins.contains_key(path) => path.clone(),
                    _ => self.path.clone(),
                };
                let opened = std::env::current_exe()
                    .and_then(|exe| std::process::Command::new(exe).arg(&folder).spawn());
                self.has_error = opened.is_err();
                self.status = match opened {
                    Ok(_) => format!("{}: {}", tr("Opened in a new window"), folder.display()),
                    Err(error) => format!("{}: {error}", tr("New window failed")),
                };
            }
            Message::ToggleRecursive => {
                if !matches!(self.view, Place::Folder | Place::Search) {
                    return;
                }
                self.recursive = !self.recursive;
                self.selected.clear();
                self.entries.clear();
                self.status = tr("Loading folder…").to_owned();
                self.loaded = false;
                self.queue_load(self.path.clone(), context);
            }
            Message::CycleLayout => {
                self.layout = self.layout.next();
                self.request_thumbs(context);
                self.save_settings();
            }
            Message::Tag(add) => {
                let names: Vec<String> = self.new_folder_name.split(',').map(|tag| tag.trim().to_owned()).filter(|tag| !tag.is_empty()).collect();
                if add && names.is_empty() {
                    self.status = tr("Type at least one tag").to_owned();
                    return;
                }
                let chosen = self.selected.clone();
                self.store(|saved| {
                    for path in chosen {
                        if !add {
                            saved.tags.remove(&path);
                            continue;
                        }
                        let current = saved.tags.entry(path).or_default();
                        for name in &names {
                            if !current.iter().any(|tag| tag.eq_ignore_ascii_case(name)) {
                                current.push(name.clone());
                            }
                        }
                    }
                });
                if add {
                    self.new_folder_name.clear();
                }
                self.refresh_status();
            }
            Message::Share => {
                let files: Vec<PathBuf> = self.selected.iter().filter(|path| path.is_file()).cloned().collect();
                if files.is_empty() {
                    self.status = tr("Select files to share").to_owned();
                } else if let Err(error) = shell::share(&files) {
                    self.status = format!("{}: {error}", tr("Could not share"));
                    self.has_error = true;
                }
            }
            Message::CycleGroup => {
                self.group = self.group.next();
                self.save_settings();
            }
            Message::CycleLanguage => {
                let choices = i18n::choices();
                let next = choices.iter().position(|c| *c == self.language).map_or(0, |i| (i + 1) % choices.len());
                i18n::set_choice(choices[next]);
                self.language = i18n::choice();
                self.save_settings();
                self.refresh_status();
            }
            Message::Archive(message) => self.archive_message(message, context),
            Message::FocusDialog(back) => self.focus_dialog(back, context),
            Message::Ignore => {}
            Message::OpenWithApp(exe) => {
                if let [file] = &self.selected.iter().collect::<Vec<_>>()[..] {
                    let result = shell::execute("open", &exe.to_string_lossy(), Some(&format!("\"{}\"", file.display())));
                    self.has_error = result.is_err();
                    if let Err(error) = result {
                        self.status = format!("{}: {error}", tr("Could not run"));
                    }
                }
                self.open_with.clear();
            }
            Message::RunVerb(verb) => {
                let target = match &self.selected.iter().collect::<Vec<_>>()[..] {
                    [one] => (*one).clone(),
                    _ => self.path.clone(),
                };
                let result = match verb {
                    "notepad" => shell::execute("open", "notepad.exe", Some(&format!("\"{}\"", target.display()))),
                    "admin-terminal" => shell::execute("runas", "wt.exe", Some(&format!("-d \"{}\"", self.path.display())))
                        .or_else(|_| shell::execute("runas", "cmd.exe", Some(&format!("/k cd /d \"{}\"", self.path.display())))),
                    other => shell::execute(other, &target.to_string_lossy(), None),
                };
                self.has_error = result.is_err();
                if let Err(error) = result {
                    self.status = format!("{}: {error}", tr("Could not run"));
                }
            }
            Message::GitBranch(path, branch) => {
                if path == self.path {
                    self.git_branch = branch;
                }
            }
            Message::Git(action) => {
                if self.transferring {
                    return;
                }
                let url = self.new_folder_name.trim().to_owned();
                if action == "clone" && (url.is_empty() || url.starts_with('-')) {
                    self.status = tr("Type the repository URL").to_owned();
                    self.has_error = true;
                    return;
                }
                let dir = self.path.clone();
                self.transferring = true;
                self.has_error = false;
                self.status = format!("git {action}…");
                let _task = context.spawn_background(move |_| {
                    let result = match action {
                        "clone" => shell::git(&["clone", "--", &url], &dir),
                        other => shell::git(&[other], &dir),
                    };
                    Message::GitDone(action, result)
                });
            }
            Message::GitDone(action, result) => {
                self.transferring = false;
                match result {
                    Ok(output) => {
                        self.load_path(self.path.clone(), context);
                        self.notice = Some(format!("git {action}: {}", output.lines().last().unwrap_or("OK")));
                    }
                    Err(error) => {
                        self.status = format!("git {action}: {}", error.lines().last().unwrap_or_default());
                        self.has_error = true;
                    }
                }
            }
            Message::OpenRecycleBin => self.update(Message::OpenView(Place::RecycleBin), context),
            Message::EmptyRecycleBin => {
                if self.asking.is_none() {
                    self.ask_before_erasing(Erase::Everything, context);
                }
            }
            Message::Thumbs(generation, ready, rest) => {
                if generation != self.load_generation {
                    return;
                }
                if !ready.is_empty() {
                    let mut map = (*self.thumbs).clone();
                    map.extend(ready);
                    self.thumbs = std::sync::Arc::new(map);
                }
                self.render_thumbs(generation, rest, context);
            }
            Message::Hash => {
                let Some(path) = self.selected.iter().next().filter(|path| self.selected.len() == 1 && path.is_file()).cloned() else { return };
                self.status = tr("Calculating SHA-256…").to_owned();
                self.has_error = false;
                let _task = context.spawn_background(move |_| {
                    use std::os::windows::process::CommandExt;
                    let output = std::process::Command::new("certutil").args(["-hashfile"]).arg(&path).arg("SHA256").creation_flags(0x0800_0000).output();
                    let hash = output.map_err(|error| error.to_string()).and_then(|output| {
                        let text = String::from_utf8_lossy(&output.stdout).into_owned();
                        text.lines().nth(1).map(|line| line.replace(' ', "")).filter(|line| line.len() == 64).ok_or_else(|| text.trim().to_owned())
                    });
                    Message::Hashed(path, hash)
                });
            }
            Message::Hashed(path, hash) => match hash {
                Ok(hash) => {
                    let _ = clipboard::set_text(&hash);
                    self.status = format!("SHA-256 {}: {hash}", file_label(&path).unwrap_or_default());
                }
                Err(error) => {
                    self.status = format!("SHA-256: {error}");
                    self.has_error = true;
                }
            },
            Message::FolderSize => {
                let target = match self.selected.iter().next() {
                    Some(path) if self.selected.len() == 1 && path.is_dir() => path.clone(),
                    _ => self.path.clone(),
                };
                self.status = tr("Calculating folder size…").to_owned();
                self.has_error = false;
                let _task = context.spawn_background(move |_| {
                    let (bytes, files) = directory::tree_size(&target);
                    Message::FolderSized(target, bytes, files)
                });
            }
            Message::FolderSized(path, bytes, files) => {
                self.status = format!("{}: {} · {files} {}", file_label(&path).unwrap_or_else(|| path.display().to_string()), directory::format_bytes(bytes), tr(if files == 1 { "file" } else { "files" }));
            }
            Message::RestoreSelected => {
                let items = self.selected.iter().cloned().collect();
                self.restore_items(items, None, context);
            }
            Message::RestoreAll => {
                let items = self.entries.iter().map(|entry| entry.path.clone()).collect();
                self.restore_items(items, None, context);
            }
            Message::ConfirmPurge => {
                let paths: Vec<PathBuf> = match self.asking.take() {
                    Some(Erase::Items(items)) => items.into_iter().filter(|path| self.bin_origins.contains_key(path)).collect(),
                    Some(Erase::Inside(edit)) => {
                        self.edit_archive(Some(*edit), context);
                        return;
                    }
                    Some(Erase::Everything) if !(self.deleting || self.transferring) => {
                        if let Err(error) = shell::empty_recycle_bin() {
                            self.status = format!("{}: {error}", tr("Could not run"));
                            self.has_error = true;
                        } else if self.view == Place::RecycleBin {
                            self.update(Message::OpenView(Place::RecycleBin), context);
                        }
                        return;
                    }
                    Some(Erase::Everything) | None => return,
                };
                if paths.is_empty() || self.deleting || self.transferring {
                    return;
                }
                self.deleting = true;
                self.status = tr("Deleting permanently…").to_owned();
                self.has_error = false;
                let _task = context.spawn_background(move |_| Message::Purged(paths.iter().filter_map(|data| directory::purge(data).err()).collect()));
            }
            Message::Convert(preset) => {
                let Some(records) = copy::records().filter(|_| self.converting.is_none()) else { return };
                let paths: Vec<PathBuf> = self.selected.iter().cloned().collect();
                let progress = std::sync::Arc::new(media::Progress::default());
                self.converting = Some(Converting { progress: progress.clone(), total: paths.len(), close_asked: false });
                shell::guard_close(true);
                let _task = context.spawn_background(move |_| {
                    let mut failures = Vec::new();
                    for (index, path) in paths.iter().enumerate() {
                        progress.file.store(index, Relaxed);
                        progress.permille.store(0, Relaxed);
                        match media::convert(path, preset, &records, &progress) {
                            Ok(Some(_)) => {}
                            Ok(None) => break,
                            Err(error) => failures.push(format!("{}: {error}", path.file_name().unwrap_or_default().to_string_lossy())),
                        }
                    }
                    Message::Converted(failures)
                });
                self.convert_tick(context);
            }
            Message::ConvertTick => {
                let busy = self.archives.busy();
                let Some(converting) = &mut self.converting else { return };
                // with archive work going on, its own question about closing comes first
                if shell::close_requested() && !busy && !self.archives.asking_to_close() {
                    if converting.close_asked {
                        converting.progress.cancel.store(true, Relaxed);
                    } else {
                        converting.close_asked = true;
                        shell::stay_open();
                    }
                }
                self.convert_tick(context);
            }
            Message::CancelConvert => {
                if let Some(converting) = &mut self.converting {
                    converting.progress.cancel.store(true, Relaxed);
                    // canceled from the strip, so an earlier try at closing no longer counts
                    converting.close_asked = false;
                }
            }
            Message::Converted(failures) => {
                let Some(converting) = self.converting.take() else { return };
                let canceled = converting.progress.cancel.load(Relaxed);
                self.refresh_status();
                self.has_error = !failures.is_empty();
                if self.has_error {
                    self.status = failures.join(" · ");
                } else if canceled {
                    self.status = tr("Conversion canceled").to_owned();
                }
                // an error nobody saw, or a question still waiting, would be lost with the window
                let stay = self.archives.must_stay();
                if self.has_error && (self.archives.hidden() || self.archives.asking_to_close()) || stay {
                    self.archives.shown_again();
                    shell::show_window(true);
                    shell::stay_open();
                }
                if !self.archives.busy() && !stay {
                    // a second close asked for the cancel, or one arrived just as the work ended
                    let closing = shell::close_requested() || canceled && converting.close_asked;
                    let hidden = self.archives.hidden();
                    shell::guard_close(false);
                    if closing || hidden {
                        shell::close_window();
                    }
                }
            }
            Message::CancelPurge => self.asking = None,
            Message::FocusPurge => {
                // a dialog already closed leaves the reference unbound
                let _ = self.cancel_ref.request_focus();
            }
            Message::Purged(failures) => {
                self.deleting = false;
                if self.view == Place::RecycleBin {
                    self.update(Message::OpenView(Place::RecycleBin), context);
                } else {
                    self.refresh_status();
                }
                self.has_error = !failures.is_empty();
                if self.has_error {
                    self.status = failures.join(" · ");
                }
            }
            Message::Crumb(label) => {
                let index = label.chars().rev().take_while(|c| *c == ZERO_WIDTH).count();
                if let Some((_, path)) = self.crumbs().into_iter().nth(index)
                    && matches!(self.view, Place::Folder | Place::Search)
                {
                    self.navigate(path, context);
                }
            }
            Message::Command(label) => {
                if let Some(command) = self.commands().into_iter().find(|c| c.label == label && c.enabled)
                    && let Some(message) = command.message
                {
                    self.update(message, context);
                }
            }
            Message::ToggleExtensions => {
                self.hide_extensions = !self.hide_extensions;
                self.save_settings();
            }
            Message::ToggleFastCopy => {
                let on = !self.fast_copy;
                self.fast_copy = on;
                self.store(|saved| saved.fast_copy = on);
            }
            Message::ToggleExtractOnOpen => {
                let on = !self.extract_on_open;
                self.extract_on_open = on;
                self.store(|saved| saved.extract_on_open = on);
            }
            Message::UseForArchives => {
                let page = format!("ms-settings:defaultapps?registeredAppUser={}", handler::APP_NAME.replace(' ', "%20"));
                let done = std::env::current_exe().map_err(|error| error.to_string()).and_then(|exe| handler::register_archives(&exe));
                let done = done.and_then(|()| if shell::explorer_is_shell() { shell::execute("open", &page, None) } else { Ok(()) });
                self.has_error = done.is_err();
                match done {
                    Err(error) => self.status = format!("{}: {error}", tr("Could not run")),
                    // Settings does not open without Explorer
                    Ok(()) if !shell::explorer_is_shell() => self.status = tr("Files is in the list of Open with. To make it the default, choose it in Settings > Default apps from a session with Explorer").to_owned(),
                    Ok(()) => {}
                }
            }
            Message::SelectNone => {
                self.selected.clear();
                self.refresh_status();
            }
            Message::InvertSelection => {
                let needle = self.filter.to_lowercase();
                self.selected = self
                    .entries
                    .iter()
                    .filter(|entry| self.matches(entry, &needle) && !self.selected.contains(&entry.path))
                    .map(|entry| entry.path.clone())
                    .collect();
                self.refresh_status();
            }
            Message::ToggleHidden => {
                self.show_hidden = !self.show_hidden;
                self.save_settings();
                self.selected.clear();
                self.refresh_status();
            }
            Message::UndoComplete(result) => {
                self.transferring = false;
                self.entries.clear();
                match result {
                    Ok(true) => {
                        if let Some(inverse) = self.pending_inverse.take() {
                            self.follow_moved(&inverse);
                            if self.redoing {
                                self.undo.push(inverse);
                            } else {
                                self.redo.push(inverse);
                            }
                        }
                        self.status = tr(if self.redoing { "Redone" } else { "Undone" }).to_owned();
                        self.has_error = false;
                    }
                    Ok(false) => {
                        self.pending_inverse = None;
                        self.status = tr("Undo canceled").to_owned();
                        self.has_error = true;
                    }
                    Err(error) => {
                        self.pending_inverse = None;
                        self.status = format!("{}: {error}", tr("Undo failed"));
                        self.has_error = true;
                    }
                }
                self.queue_load(self.path.clone(), context);
            }
            Message::Key(receiver, key) => {
                if let Some(key) = key {
                    self.watch_keys(receiver, context);
                    self.handle_key(key, context);
                }
            }
            Message::MarqueeStart(x, y) => {
                let start = shell::cursor_pos();
                let names: HashSet<&str> = self.entries.iter().map(|entry| entry.name.as_str()).collect();
                let mut rows = scroll::row_rects(!matches!(self.layout, Layout::Tiles | Layout::Grid));
                rows.retain(|(name, _)| names.contains(name.as_str()));
                let on_row = rows.iter().any(|(_, rect)| rect.0 <= start.0 && start.0 < rect.2 && rect.1 <= start.1 && start.1 < rect.3);
                if !on_row {
                    let keep = keys::ctrl_down() || keys::shift_down();
                    if !keep && !self.selected.is_empty() {
                        self.selected.clear();
                        self.refresh_status();
                    }
                    self.marquee = Some(Marquee { origin: (x, y), current: (x, y), screen: start, rows, base: if keep { self.selected.clone() } else { HashSet::new() } });
                }
            }
            Message::MarqueeMove(pressed) => {
                if !pressed {
                    self.marquee = None;
                } else if let Some(marquee) = self.marquee.as_mut() {
                    let now = shell::cursor_pos();
                    let scale = shell::dip_scale();
                    marquee.current = (marquee.origin.0 + f64::from(now.0 - marquee.screen.0) / scale, marquee.origin.1 + f64::from(now.1 - marquee.screen.1) / scale);
                    let (left, top, right, bottom) = (marquee.screen.0.min(now.0), marquee.screen.1.min(now.1), marquee.screen.0.max(now.0), marquee.screen.1.max(now.1));
                    // shortcut: rows are told apart by name, so namesakes are left to Ctrl+click until rows carry their path
                    let hit: HashSet<&str> = marquee.rows.iter().filter(|(_, rect)| rect.0 < right && rect.2 > left && rect.1 < bottom && rect.3 > top).map(|(name, _)| name.as_str()).filter(|name| self.entries.iter().filter(|entry| entry.name == *name).count() == 1).collect();
                    let mut selected = marquee.base.clone();
                    selected.extend(self.entries.iter().filter(|entry| hit.contains(entry.name.as_str())).map(|entry| entry.path.clone()));
                    if selected != self.selected {
                        self.selected = selected;
                        self.refresh_status();
                    }
                }
            }
            Message::MarqueeEnd => self.marquee = None,
            Message::ResizeStart(column, x) => self.drag = Some((column, x, self.columns.get(column))),
            Message::ResizeDrag(x, pressed) => {
                if let (Some((column, start_x, start_width)), true) = (self.drag, pressed) {
                    self.columns.set(column, start_width + start_x - x);
                }
            }
            Message::HandleHover(column) => self.hovered_handle = column,
            Message::CloseHover(index) => self.hovered_close = index,
            Message::SubfoldersHover(hovered) => self.hovered_subfolders = hovered,
            Message::ResizeEnd => {
                if self.drag.take().is_some() {
                    self.save_settings();
                }
            }
            Message::ContextItem(path, x, y) => {
                self.menu_focus = None;
                if !self.selected.contains(&path) {
                    self.selected = HashSet::from([path.clone()]);
                    self.refresh_status();
                }
                self.menu = Some((x, y, MenuKind::Item));
            }
            Message::ContextSide(path, x, y) => {
                self.menu_focus = None;
                self.selected = HashSet::from([path]);
                self.refresh_status();
                self.menu = Some((x, y, MenuKind::Side));
            }
            Message::ContextBackground(x, y) => {
                if self.menu.is_none() {
                    self.menu_focus = None;
                    self.selected.clear();
                    self.refresh_status();
                    self.menu = Some((x, y, MenuKind::Background));
                }
            }
            // A button swallows pointer presses, so the bar remembers where the pointer entered it to anchor the dropdown.
            Message::BarAnchor(x, y) => self.bar_anchor = (x, y),
            Message::OpenDropdown(kind) => {
                self.menu_focus = None;
                let (x, y) = self.bar_anchor;
                self.menu = if self.menu.as_ref().is_some_and(|(_, _, open)| *open == kind) { None } else { Some((x, y + BAR_BUTTON_HEIGHT, kind)) };
            }
            Message::CloseMenu => self.close_side_menu(),
            Message::MenuCommand(label) => {
                if label == tr_dynamic(OPEN_WITH) {
                    if let (Some((x, y, _)), [file]) = (self.menu, &self.selected.iter().collect::<Vec<_>>()[..]) {
                        self.open_with = shell::open_with_handlers(file)
                            .into_iter()
                            .map(|(name, exe)| {
                                let job = (exe.clone(), None, 0);
                                let image = thumbs::ensure(&job);
                                (name, exe, image)
                            })
                            .collect();
                        self.menu = Some((x, y, MenuKind::OpenWith));
                        self.menu_focus = None;
                    }
                    return;
                }
                let submenu = [(ORGANIZE, MenuKind::Organize), (CONVERT, MenuKind::Convert), (VIEW, MenuKind::View), (ALL_COMMANDS, MenuKind::All)].into_iter().find(|(name, _)| label == tr_dynamic(name));
                if let Some((_, kind)) = submenu {
                    if let Some((x, y, _)) = self.menu {
                        self.menu = Some((x, y, kind));
                        self.menu_focus = None;
                    }
                    return;
                }
                let side = self.menu.is_some_and(|(_, _, kind)| kind == MenuKind::Side);
                self.close_menu();
                self.update(Message::Command(label), context);
                if side {
                    self.selected.clear();
                    self.refresh_status();
                }
            }
            Message::SidebarStart(x) => self.sidebar_drag = Some((x, self.sidebar_width)),
            Message::SidebarDrag(x, pressed) => {
                if let (Some((start_x, start_width)), true) = (self.sidebar_drag, pressed) {
                    self.sidebar_width = (start_width + x - start_x).clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
                    self.fit_list_width();
                }
            }
            Message::SidebarEnd => {
                if self.sidebar_drag.take().is_some() {
                    self.save_settings();
                }
            }
            Message::ResetColumns => {
                self.columns = Columns::DEFAULT;
                self.save_settings();
            }
            Message::Resize(size) => {
                self.window_width = size.width;
                self.window_height = size.height;
                self.fit_list_width();
                if !self.caption_styled {
                    self.caption_styled = self.theme.as_ref().and_then(Theme::icon_colors).is_none_or(shell::style_caption_buttons);
                }
            }
            Message::TogglePane => {
                self.hide_pane = !self.hide_pane;
                self.fit_list_width();
                self.save_settings();
            }
            Message::Ask(prompt) => {
                if !prompt.uses_destination() {
                    self.new_folder_name = if prompt == Prompt::Rename {
                        self.selected.iter().next().and_then(|path| path.file_name()).map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
                    } else {
                        String::new()
                    };
                }
                self.prompt = Some(prompt);
                self.focus_prompt = true;
                self.focus_attempts = 0;
                self.retry_focus_soon(context);
            }
            Message::Confirm => {
                if self.editing_address {
                    self.leave_prompt(context);
                    self.update(Message::Go, context);
                } else if let Some(prompt) = self.prompt {
                    self.has_error = false;
                    self.update(prompt.message(), context);
                    // a command run from the palette may have opened another prompt
                    if !self.has_error && self.prompt == Some(prompt) {
                        self.leave_prompt(context);
                    }
                }
            }
            Message::CancelPrompt => {
                self.close_menu();
                self.leave_prompt(context);
                self.address = self.path.to_string_lossy().into_owned();
                self.new_folder_name.clear();
            }
            Message::FocusList => {
                if self.prompt.is_none() && self.asking.is_none() && self.menu.is_none() && !self.editing_address {
                    let _task = context.spawn_background(|_| {
                        scroll::focus_row();
                        Message::Focus(true)
                    });
                }
            }
            Message::EditAddress => {
                self.editing_address = true;
                self.prompt = None;
                self.focus_prompt = false;
                self.focus_attempts = 0;
                self.retry_focus_soon(context);
            }
            Message::PromptFocused if self.prompt == Some(Prompt::Rename) => {
                // with several items the typed name is a stem shared by all, so nothing is kept
                let folder = self.entries.iter().any(|entry| entry.is_directory && self.selected.contains(&entry.path));
                let kept = if self.selected.len() == 1 { extension_length(&self.new_folder_name, folder) } else { 0 };
                let _task = context.spawn_background(move |_| {
                    // a field without a text pattern only loses the preselection
                    let _ = keys::select_all_but(kept);
                    Message::Focus(true)
                });
            }
            Message::PromptFocused | Message::Focus(true) | Message::RefreshDrives => self.drives = directory::drives(),
            Message::Focus(false) => {
                if self.focus_attempts < 10 {
                    let _task = context.spawn_background(|_| {
                        std::thread::sleep(std::time::Duration::from_millis(200));
                        Message::RetryFocus
                    });
                }
            }
            Message::RetryFocus => self.request_address_focus(context),
            Message::Refresh if self.view != Place::Folder => self.update(Message::OpenView(self.view), context),
            Message::Refresh if self.view == Place::Search => {}
            Message::Refresh => self.navigate(self.path.clone(), context),
            Message::Sort(key) => {
                self.descending = self.sort == key && !self.descending;
                self.sort = key;
                self.apply_sort();
                self.save_settings();
            }
            Message::NewFolderName(name) => self.new_folder_name = name,
            Message::CreateFolder => self.create_folder(context),
            Message::Selection(path, true) => {
                self.selected.insert(path);
                self.refresh_status();
            }
            Message::Selection(path, false) => {
                self.selected.remove(&path);
                self.refresh_status();
            }
            Message::RenameSelected => self.rename_selected(context),
            Message::DeleteSelected => self.delete_selected(false, context),
            Message::DeletePermanently => self.delete_selected(true, context),
            Message::ShowInFolder => {
                if let [path] = self.selected.iter().collect::<Vec<_>>()[..]
                    && let Some(parent) = path.parent().map(PathBuf::from)
                {
                    self.navigate(parent, context);
                }
            }
            Message::PasteShortcut => {
                if self.deleting || self.transferring {
                    return;
                }
                let files = match clipboard::get_files() {
                    Ok(Some((files, _))) => files,
                    Ok(None) => return,
                    Err(error) => {
                        self.status = format!("{}: {error}", tr("Clipboard failed"));
                        self.has_error = true;
                        return;
                    }
                };
                let mut failure = None;
                for target in files {
                    let Some(name) = target.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
                    let link = shell::free_name(&self.path, &format!("{name} - {}", tr("Shortcut")), "lnk");
                    match shell::create_shortcut(&target, &link) {
                        Ok(()) => self.record(Undo::RemoveFile(link)),
                        Err(error) => failure = Some(format!("{}: {error}", tr("Could not create shortcut"))),
                    }
                }
                self.load_path(self.path.clone(), context);
                self.notice = failure;
            }
            Message::CreateShortcut => {
                let Some(target) = self.selected.iter().next().filter(|_| self.selected.len() == 1).cloned() else { return };
                let Some(name) = target.file_name().map(|n| n.to_string_lossy().into_owned()) else { return };
                let link = shell::free_name(&self.path, &format!("{name} - {}", tr("Shortcut")), "lnk");
                match shell::create_shortcut(&target, &link) {
                    Ok(()) => {
                        self.record(Undo::RemoveFile(link));
                        self.load_path(self.path.clone(), context);
                    }
                    Err(error) => {
                        self.status = format!("{}: {error}", tr("Could not create shortcut"));
                        self.has_error = true;
                    }
                }
            }
            Message::DeleteComplete(parent, result) => {
                self.delete_complete(parent, result, context)
            }
            Message::TransferDestination(destination) => self.transfer_destination = destination,
            Message::TransferSelected(move_items) => self.transfer_selected(move_items, context),
            Message::TransferComplete(move_items, result, undo) => {
                self.transfer_complete(move_items, result, undo, context)
            }
            #[cfg(windows)]
            Message::ThemeChanged(Ok(handle)) => {
                if let Err(error) = Theme::rearm_watcher(handle) {
                    Theme::close_watcher(handle);
                    self.status = format!("{}: {error}", tr("Theme watch failed"));
                    self.has_error = true;
                } else {
                    self.watch_theme_handle(handle, context);
                    match Theme::load() {
                        Ok(Some(theme)) => {
                            shell::apply_window_icon(theme.icon_colors(), false);
                            theme.icon_colors().map(shell::style_caption_buttons);
                            self.theme = Some(theme);
                            self.theme_version += 1;
                            self.has_error = false;
                            self.refresh_status();
                        }
                        Ok(None) => {
                            self.status = tr("Winarchy theme file is missing").to_owned();
                            self.has_error = true;
                        }
                        Err(error) => {
                            self.status = format!("{}: {error}", tr("Winarchy theme could not be loaded"));
                            self.has_error = true;
                        }
                    }
                }
            }
            #[cfg(windows)]
            Message::ThemeChanged(Err(error)) => {
                self.status = format!("{}: {error}", tr("Theme watch failed"));
                self.has_error = true;
            }
            Message::RenameComplete(parent, name, result) => {
                self.rename_complete(parent, name, result, context)
            }
            Message::FolderCreated(parent, name, result) => {
                self.folder_created(parent, name, result, context)
            }
            Message::Go => self.navigate(shell::resolve_address(&self.address), context),
            Message::RowClick(path) => {
                // Enter on a keyboard-driven menu also clicks the row that still holds focus; that click must not change the selection.
                if self.menu.is_some() || self.menu_closed_at.is_some_and(|at| at.elapsed() < MENU_CLICK_GUARD) {
                    return;
                }
                if keys::clicked_with_enter() {
                    // the same Enter arrives next as Key::Open, which opens what is selected
                    if keys::tabbed() {
                        self.selected = [path.clone()].into();
                        self.anchor = Some(path.clone());
                        self.cursor = Some(path);
                        self.refresh_status();
                    }
                    return;
                }
                keys::clear_tabbed();
                let now = std::time::Instant::now();
                let window = std::time::Duration::from_millis(u64::from(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() }));
                let double = self.last_click.take().is_some_and(|(last, at)| last == path && now.duration_since(at) < window);
                if double {
                    let open = if self.is_folder(&path) { Message::OpenFolder(path) } else { Message::OpenFile(path) };
                    self.update(open, context);
                    return;
                }
                self.last_click = Some((path.clone(), now));
                let ctrl = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL.0 as i32) } < 0;
                if keys::shift_down() {
                    let visible = self.visible_entries();
                    if let Some(target) = visible.iter().position(|entry| entry.path == path) {
                        self.select_span(&visible, target, true);
                    }
                } else {
                    if !ctrl {
                        self.selected.clear();
                    }
                    if !self.selected.remove(&path) || !ctrl {
                        self.selected.insert(path.clone());
                    }
                    self.anchor = Some(path.clone());
                }
                self.cursor = Some(path);
                self.refresh_status();
            }
            Message::OpenInTab(path) => {
                let path = self.pin_links.get(&path).cloned().unwrap_or(path);
                if self.is_folder(&path) || archive_view::is_archive(&path) {
                    self.tabs.push(path);
                    self.save_settings();
                }
            }
            Message::SelectAll(all) => {
                let needle = self.filter.to_lowercase();
                self.selected = if all {
                    self.entries.iter().filter(|entry| self.matches(entry, &needle)).map(|entry| entry.path.clone()).collect()
                } else {
                    HashSet::new()
                };
                self.refresh_status();
            }
            Message::RowHover(path) => self.hovered_row = path,
            // A button captures the pointer, so only its first move reaches the row; that move starts the poll that follows the drag.
            Message::RowDrag(path) => {
                if self.drag_polling || self.deleting || self.transferring {
                    return;
                }
                self.drag_polling = true;
                let _task = context.spawn_background(move |_| Message::DragStarted(path, shell::drag_started()));
            }
            Message::PinDrag(path) => {
                if self.drag_polling || self.deleting || self.transferring {
                    return;
                }
                self.drag_polling = true;
                self.pin_drag = Some(path.clone());
                let _task = context.spawn_background(move |_| Message::DragStarted(path, shell::drag_started()));
            }
            Message::DragStarted(origin, started) => {
                if !started {
                    self.drag_polling = false;
                    self.pin_drag = None;
                    return;
                }
                if self.pin_drag.is_some() {
                    // the release that ends this drag must not count as a click on the pin
                    self.pin_armed = None;
                    let label = self.pin_label(&origin);
                    let colors = self.theme.as_ref().and_then(Theme::icon_colors);
                    let _task = context.spawn_background(move |_| {
                        let (point, copy) = shell::follow_drag(Some((&label, colors)));
                        Message::DragEnded(point, copy)
                    });
                    return;
                }
                if !self.selected.contains(&origin) {
                    self.selected = HashSet::from([origin.clone()]);
                    self.refresh_status();
                }
                self.dragged = self.selected.clone();
                let mut paths: Vec<PathBuf> = self.selected.iter().cloned().collect();
                // `$R…` files never leave the bin: no system drag, only a drop on one of our folders, which restores
                let mut ghost = self.view == Place::RecycleBin;
                if self.acts_inside() {
                    // Windows wants the files to exist when the drag starts
                    match self.copies_for_drag() {
                        Some(copies) => paths = copies,
                        None => ghost = true,
                    }
                }
                if !ghost && let Err(error) = shell::xaml_drag(&paths) {
                    self.status = format!("{}: {error}", tr("Drag failed"));
                    self.has_error = true;
                    ghost = true;
                }
                let label = ghost.then(|| self.shown_name(&origin));
                let colors = self.theme.as_ref().and_then(Theme::icon_colors);
                let _task = context.spawn_background(move |_| {
                    let (point, copy) = shell::follow_drag(label.as_deref().map(|label| (label, colors)));
                    Message::DragEnded(point, copy)
                });
            }
            Message::DragEnded((x, y), copy) => {
                self.drag_polling = false;
                self.dragged.clear();
                self.last_drag_end = Some(std::time::Instant::now());
                if let Some(pin) = self.pin_drag.take() {
                    let Some((_, _, name, fraction)) = scroll::locate(x, y) else { return };
                    self.pinned = settings::load().pinned;
                    let target = self.pinned.iter().position(|path| *path != pin && self.pin_label(path) == name);
                    if let (Some(from), Some(target)) = (self.pinned.iter().position(|path| *path == pin), target) {
                        let mut to = target + usize::from(fraction >= 0.5);
                        if from < to {
                            to -= 1;
                        }
                        let moved = self.pinned.remove(from);
                        self.pinned.insert(to, moved);
                        let pinned = self.pinned.clone();
                        self.store(|saved| saved.pinned = pinned);
                    }
                    return;
                }
                if self.view == Place::RecycleBin {
                    if let Some((dip_x, _, name, _)) = scroll::locate(x, y)
                        && dip_x >= 0.0 && dip_x < self.sidebar_width
                        // nothing can be pinned from the bin, so the whole folder row restores into it
                        && let SidebarDrop::Into(folder) = self.sidebar_drop(&name, 0.5)
                    {
                        let items = self.selected.iter().cloned().collect();
                        self.restore_items(items, Some(folder), context);
                    }
                    return;
                }
                if self.acts_inside() {
                    self.drop_from_inside((x, y), context);
                    return;
                }
                // the target app finishes the move after the release; refreshing sooner would cancel the drag still in flight
                let _task = context.spawn_background(|_| {
                    std::thread::sleep(std::time::Duration::from_millis(DRAG_REFRESH_DELAY_MS));
                    Message::Refresh
                });
                let dragged: Vec<PathBuf> = self.selected.iter().cloned().collect();
                let Some((dip_x, _, name, fraction)) = scroll::locate(x, y) else { return };
                if dip_x >= 0.0 && dip_x < self.sidebar_width {
                    self.pinned = settings::load().pinned;
                    match self.sidebar_drop(&name, fraction) {
                        SidebarDrop::Into(destination) if !dragged.contains(&destination) => {
                            let (cut, label) = if copy { (false, tr("Copying selected items…")) } else { (true, tr("Moving selected items…")) };
                            self.begin_transfer(dragged, cut, destination, label, context);
                        }
                        SidebarDrop::Into(_) => {}
                        SidebarDrop::Pin(mut index) => {
                            for path in dragged {
                                if !self.pinned.contains(&path) {
                                    self.pinned.insert(index.min(self.pinned.len()), path);
                                    index += 1;
                                }
                            }
                            let pinned = self.pinned.clone();
                            self.store(|saved| saved.pinned = pinned);
                        }
                    }
                } else if let Ok(Some(taker)) = self.taker(&name)
                    && !dragged.contains(&taker.path)
                {
                    if taker.is_directory {
                        self.begin_transfer(dragged, true, taker.path.clone(), tr("Moving selected items…"), context);
                    } else {
                        self.edit_archive(Some(Edit::new(taker.path.clone(), PathBuf::new(), Change::Add { sources: dragged, recycle: false })), context);
                    }
                }
            }
            // a drag that started in this window is resolved by DragEnded, which knows where in the sidebar it ended
            Message::DroppedOnSidebar(_) if self.own_drag() => {}
            Message::DroppedOnSidebar(DroppedData::StorageItems(items)) => {
                self.pinned = settings::load().pinned;
                for item in items {
                    let path = PathBuf::from(item.path);
                    if !self.pinned.contains(&path) {
                        self.pinned.push(path);
                    }
                }
                let pinned = self.pinned.clone();
                self.store(|saved| saved.pinned = pinned);
            }
            Message::DroppedOnSidebar(_) => {}
            // The shell menu blocks until it closes, so our own menu is dismissed and repainted first.
            // shortcut: without a selected row the menu opens at a fixed spot below the toolbar.
            Message::ContextKey(target, at) => {
                let (x, y) = at.unwrap_or((self.sidebar_width + SPLITTER_WIDTH + WINDOW_MARGIN + CHECK_WIDTH, MENU_ANCHOR_Y));
                let message = match target {
                    Some(path) => Message::ContextItem(path, x, y),
                    None => Message::ContextBackground(x, y),
                };
                self.update(message, context);
            }
            Message::NativeMenu => {
                self.close_menu();
                let _task = context.spawn_background(|_| {
                    std::thread::sleep(std::time::Duration::from_millis(80));
                    Message::NativeMenuRun
                });
            }
            Message::NativeMenuRun => {
                let paths: Vec<PathBuf> = if self.selected.is_empty() { vec![self.path.clone()] } else { self.selected.iter().cloned().collect() };
                match shell::native_menu(&paths, self.selected.is_empty()) {
                    Ok(true) => self.update(Message::Refresh, context),
                    Ok(false) => {}
                    Err(error) => {
                        self.status = error;
                        self.has_error = true;
                    }
                }
            }
            Message::OpenFolder(path) => self.navigate(path, context),
            Message::OpenFile(path) if archive_view::is_archive(&path) && (self.acts_inside() || path.is_file()) => self.navigate(path, context),
            Message::OpenFile(path) if self.acts_inside() => self.open_from_inside(path, context),
            // como Explorer, un acceso directo a carpeta navega en esta ventana en vez de lanzar otra
            Message::OpenFile(path) if shell::is_link(&path) => {
                let from = (self.active_tab, self.view, self.path.clone());
                // en segundo plano: un Drive trabado no puede congelar la ventana
                let origin = from.clone();
                let rejected = Message::LinkFailed(from.clone(), format!("{}: {}", path.display(), tr("Could not run")));
                let _task = context.spawn_background_with_rejection(move |_| match shell::folder_link(&path) {
                    Ok(Some(folder)) => Message::FollowLink(from, folder),
                    Ok(None) => Message::OpenTarget(origin, path),
                    Err(error) => Message::LinkFailed(from, format!("{}: {error}", path.display())),
                }, rejected);
            }
            Message::FollowLink(from, folder) => {
                // si mientras tanto cambió de pestaña, vista o carpeta, el resultado ya no es para esta
                if from == (self.active_tab, self.view, self.path.clone()) {
                    self.navigate(folder, context);
                }
            }
            Message::LinkFailed(from, error) => {
                if from == (self.active_tab, self.view, self.path.clone()) {
                    self.status = error;
                    self.has_error = true;
                }
            }
            Message::OpenFile(path) => {
                let opened = shell::open(&path);
                self.show_open(&path, opened);
            }
            // se abre igual aunque llegue tarde, pero sin tocar el estado de otra vista
            Message::OpenTarget(from, path) => {
                let opened = shell::open(&path);
                if from == (self.active_tab, self.view, self.path.clone()) {
                    self.show_open(&path, opened);
                }
            }
            Message::Parent => {
                if let Some(parent) = self.path.parent().map(PathBuf::from) {
                    self.navigate(parent, context);
                }
            }
            Message::Loaded(generation, path, result)
                if generation == self.load_generation && path == self.path =>
            {
                self.loaded = !matches!(result, Ok(inside::Listing::Slow));
                match result {
                    Ok(inside::Listing::Slow) => self.open_slowly(context),
                    Ok(listing) => {
                        let entries = self.take_listing(listing);
                        if !self.focus_requested {
                            self.focus_requested = true;
                            self.request_address_focus(context);
                        }
                        self.entries = entries.into_iter().map(std::sync::Arc::new).collect();
                        self.selected.retain(|selected| self.entries.iter().any(|entry| entry.path == *selected));
                        self.apply_sort();
                        self.request_thumbs(context);
                        self.refresh_status();
                        self.show_revealed(context);
                        if mark("listed") {
                            let _task = context.spawn_background(|_| Message::Settled(false));
                        }
                        if let Some(notice) = self.notice.take() {
                            self.status = notice;
                        }
                    }
                    Err(error) if inside::locate(&self.path).is_some() => self.turn_back(error, true, context),
                    Err(error) => {
                        self.status = error;
                        self.has_error = true;
                    }
                }
            }
            Message::Loaded(_, _, _) => {}
            Message::Peeked(path, copy) => self.peeked(path, copy),
            Message::Settled(false) => {
                let _task = context.spawn_background(|_| {
                    shell::wait_frames(2);
                    Message::Settled(true)
                });
            }
            Message::Settled(true) => {
                mark("ready");
            }
            // the drag's own delayed refresh covers moves made by the target app; reloading mid-drag would cancel it
            Message::DirChanged(path, changed) => {
                if !changed || path != self.path || self.recursive || self.view != Place::Folder {
                    return;
                }
                if self.own_drag() {
                    let _task = context.spawn_background(move |_| {
                        std::thread::sleep(OWN_DROP_WINDOW);
                        Message::DirChanged(path, true)
                    });
                } else {
                    self.queue_load(path, context);
                }
            }
            Message::Searched(generation, path, batch) if generation == self.load_generation && path == self.path => {
                self.loaded = true;
                if let Some(error) = batch.error {
                    self.status = error;
                    self.has_error = true;
                    self.searching = false;
                    return;
                }
                self.entries.extend(batch.entries.into_iter().map(std::sync::Arc::new));
                if batch.finished {
                    self.searching = false;
                    self.apply_sort();
                } else if let Some(walk) = self.walk.clone() {
                    self.wait_for_batch(generation, path, walk, context);
                }
                self.refresh_status();
            }
            Message::Searched(..) => {}
        }
    }

    fn draw(&self, context: &mut ViewContext<Self>) -> View {
        let place = self.path.file_name().map_or_else(|| self.path.display().to_string(), |name| name.to_string_lossy().into_owned());
        context.window_title(format!("{place} - Winarchy Files"));
        let pane = if self.pane_hidden() { 0.0 } else { PANE_WIDTH };
        let limits = WindowConstraints { min_width: Some(self.chrome_width() + pane + MIN_LIST_WIDTH), ..Default::default() };
        let visuals = WindowVisuals::new().constraints(limits);
        context.window_visuals(match &self.theme {
            Some(theme) => visuals.theme(theme.window_theme()).backdrop(theme.backdrop()),
            None => visuals,
        });
        context.on_window_size(context.callback(Message::Resize));
        let address_changed = context.callback(Message::Address);
        let folder_name_changed = context.callback(Message::NewFolderName);
        let transfer_destination_changed = context.callback(Message::TransferDestination);
        let needle = self.filter.to_lowercase();
        let now = std::time::SystemTime::now();
        let visible = self.visible_entries();
        let revision = self.list_revision(&needle, visible.len());
        keys::set_menu_open(self.menu.is_some());
        keys::set_dialog_open(self.archive_dialog());
        let selected = self.selected.iter().next().and_then(|path| path.file_name()).map(|name| name.to_string_lossy().into_owned());
        keys::set_modal(self.archive_dialog() || self.asking.is_some(), selected);
        let hovered = self.hovered_row.clone();
        let moving = self.dragged.clone();
        let (selected, theme, sender, busy) = (
            self.selected.clone(),
            self.theme.clone(),
            context.sender(),
            self.deleting || self.transferring,
        );
        let width = self.list_width;
        let hide_extensions = self.hide_extensions;
        let layout = self.layout;
        let thumbs = self.thumbs.clone();
        let per_row = layout.cell_width().map_or(1, |cell| ((width / cell) as usize).max(1));
        let group = self.group;
        let in_bin = self.view == Place::RecycleBin;
        let columns = if in_bin { Columns { size: BIN_LOCATION_WIDTH, ..self.columns } } else { self.columns };
        let origins = if in_bin { self.bin_origins.clone() } else { Default::default() };
        let compact = self.layout == Layout::List || (self.layout == Layout::Details && self.list_width < COMPACT_BELOW);
        let lines = group::lines(&visible, group, per_row, now);
        let source = VirtualSource::new(
            revision,
            lines.len(),
            |index| index,
            move |index| {
                let entries = match &lines[index] {
                    Line::Header(title) => return group_header(title, theme.as_ref()),
                    Line::Row(entries) => entries,
                };
                let build = |entry: &Entry| match layout {
                    Layout::Details | Layout::List => row(
                        entry,
                        selected.contains(&entry.path),
                        hovered.as_ref() == Some(&entry.path),
                        theme.as_ref(),
                        &sender,
                        busy,
                        width,
                        columns,
                        hide_extensions,
                        compact,
                        layout == Layout::Details,
                        origins.get(&entry.path).and_then(|original| original.parent()).map(|folder| file_label(folder).unwrap_or_else(|| folder.display().to_string())).as_deref(),
                        thumbs.get(&entry.path).map(PathBuf::as_path),
                    ),
                    Layout::Tiles | Layout::Grid => {
                        let thumb = thumbs.get(&entry.path).map(PathBuf::as_path);
                        tile(entry, selected.contains(&entry.path), hovered.as_ref() == Some(&entry.path), theme.as_ref(), &sender, busy, layout, hide_extensions, thumb)
                    }
                };
                let build = |entry: &Entry| -> View {
                    let path = entry.path.clone();
                    let entered = entry.path.clone();
                    let dragged = entry.path.clone();
                    let drag_sender = sender.clone();
                    let opacity = if moving.contains(&entry.path) { DRAG_SOURCE_OPACITY } else { 1.0 };
                    Border::new()
                        .opacity(opacity)
                        .on_pointer_moved(move |info: PointerEventInfo| {
                            if info.is_left_button_pressed {
                                let _ = drag_sender.send(Message::RowDrag(dragged.clone()));
                            }
                        })
                        .on_pointer_entered(sender.callback(move |_: PointerEventInfo| Message::RowHover(Some(entered.clone()))))
                        .on_pointer_exited(sender.callback(|_: PointerEventInfo| Message::RowHover(None)))
                        .on_pointer_pressed(sender.callback(move |info: PointerEventInfo| {
                            if info.is_right_button_pressed {
                                Message::ContextItem(path.clone(), info.window_x, info.window_y)
                            } else if info.is_middle_button_pressed {
                                Message::OpenInTab(path.clone())
                            } else {
                                Message::CloseMenu
                            }
                        }))
                        .content(build(entry))
                };
                if per_row == 1 {
                    return build(&entries[0]);
                }
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .keyed_children(
                        entries
                            .iter()
                            .enumerate()
                            .map(|(slot, entry)| KeyedView::new(slot, build(entry)))
                            .collect::<Vec<_>>(),
                    )
            },
        );

        let theme = self.theme.as_ref();
        let tab_strip = {
            let closable = self.tabs.len() > 1;
            let mut tabs: Vec<View> = self
                .tabs
                .iter()
                .enumerate()
                .map(|(index, path)| {
                    let active = index == self.active_tab;
                    let name = if active && !matches!(self.view, Place::Folder | Place::Search) {
                        tr(self.view.title()).to_owned()
                    } else {
                        path.file_name().map_or_else(|| path.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
                    };
                    let title = Button::new()
                        .style(ButtonStyle::Subtle)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Left)
                        .automation_name(name.clone())
                        .on_click(context.message(Message::SwitchTab(index)))
                        .content(
                            Border::new().margin(Thickness::new(0.0, 0.0, if closable { TAB_CLOSE_SPACE } else { 0.0 }, 0.0)).content(text(&name, theme.map(if active { Theme::foreground } else { Theme::muted }))),
                        )
                        .tooltip(path.to_string_lossy().into_owned());
                    // A Button's template padding clips a fixed-size icon, so the close target is a Border that tracks its own hover.
                    let close = closable.then(|| {
                        let tab_fill = if active { theme.map(Theme::surface) } else { theme.map(Theme::background) };
                        Border::new()
                            .horizontal_alignment(HorizontalAlignment::Right)
                            .vertical_alignment(VerticalAlignment::Center)
                            .width(TAB_CLOSE_SIZE)
                            .height(TAB_CLOSE_SIZE)
                            .margin(Thickness::new(0.0, 0.0, TAB_CLOSE_INSET, 0.0))
                            .corner_radius(radius(CARD_RADIUS))
                            .background_optional(if self.hovered_close == Some(index) { theme.and_then(Theme::selection) } else { tab_fill })
                            .on_pointer_entered(context.callback(move |_: PointerEventInfo| Message::CloseHover(Some(index))))
                            .on_pointer_exited(context.callback(|_: PointerEventInfo| Message::CloseHover(None)))
                            .on_pointer_pressed(context.callback(move |_: PointerEventInfo| Message::CloseTabAt(index)))
                            .content(Border::new().horizontal_alignment(HorizontalAlignment::Center).vertical_alignment(VerticalAlignment::Center).content(icon(icons::Icon::X, ICON_SIZE_SMALL, theme)))
                            .tooltip(tr("Close tab"))
                    });
                    Border::new()
                        .on_pointer_pressed(context.callback(move |info: PointerEventInfo| if info.is_middle_button_pressed { Message::CloseTabAt(index) } else { Message::CloseMenu }))
                        .max_width(TAB_MAX_WIDTH)
                        .corner_radius(top_radius(CONTENT_RADIUS))
                        .background_optional(if active { theme.map(Theme::surface) } else { None })
                        .content(Grid::new().children((title, close.unwrap_or_else(|| StackPanel::new().into()))))
                })
                .collect();
            tabs.push(
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name(tr("New tab"))
                    .on_click(context.message(Message::NewTab))
                    .content(icon(icons::Icon::Plus, ICON_SIZE_SMALL, theme))
                    .tooltip(tr("New tab")),
            );
            // the title bar centers its content, so the strip takes the full width left of the caption buttons to stay at the left edge
            Grid::new().width((self.window_width - CAPTION_BUTTONS_WIDTH).max(0.0)).children((StackPanel::new().orientation(Orientation::Horizontal).horizontal_alignment(HorizontalAlignment::Left).keyed_children(tabs.into_iter().enumerate().map(|(index, view)| KeyedView::new(index, view)).collect::<Vec<_>>()),))
        };
        let command_bar = self.command_bar(context);
        let muted = self.theme.as_ref().map(Theme::muted);
        let mut info_items = Vec::new();
        if !self.details.is_empty() {
            let name = self.selected.iter().next().map(|path| self.shown_name(path)).unwrap_or_default();
            info_items.push(KeyedView::new(4usize, title(&name, self.theme.as_ref().map(Theme::foreground))));
            info_items.push(KeyedView::new(0usize, wrapped_text(&self.details, muted, DETAILS_LINES)));
        }
        if !self.preview.is_empty() {
            info_items.push(KeyedView::new(1usize, wrapped_text(&self.preview, self.theme.as_ref().map(Theme::foreground), PREVIEW_LINES)));
        }
        if let Some(branch) = &self.git_branch {
            info_items.push(KeyedView::new(3usize, caption(&format!("Git: {branch}"), self.theme.as_ref().map(Theme::accent))));
        }
        if let Some(image) = self.preview_image.as_ref().and_then(|path| Image::new().source_file(path).ok()) {
            info_items.push(KeyedView::new(
                2usize,
                image.stretch(Stretch::Uniform).horizontal_alignment(HorizontalAlignment::Left).height(PREVIEW_HEIGHT),
            ));
        }
        let header: View = if self.layout == Layout::Details && !compact {
            Grid::new()
                .width(self.list_width - ROW_INSET)
                .horizontal_alignment(HorizontalAlignment::Left)
                .columns([
                    GridLength::Pixel(CHECK_WIDTH),
                    GridLength::STAR,
                    GridLength::Pixel(columns.size),
                    GridLength::Pixel(columns.modified + ROW_TRAILING),
                ])
                .column_spacing(COLUMN_GAP)
                .children((
                    CheckBox::new()
                        .automation_name(tr("Select all"))
                        .min_width(0.0)
                        .width(CHECK_WIDTH)
                        .is_enabled(!self.deleting && !self.transferring)
                        .is_checked(!self.entries.is_empty() && self.selected.len() >= self.entries.len())
                        .on_is_checked_changed(context.callback(Message::SelectAll))
                        .tooltip(tr("Select all").to_owned()),
                    self.sort_button(context, SortKey::Name, tr("Name"), 1, HorizontalAlignment::Left),
                    if in_bin {
                        View::from(caption(tr("Original location"), self.theme.as_ref().map(Theme::muted)).grid_column(2).vertical_alignment(VerticalAlignment::Center))
                    } else {
                        self.sort_button(context, SortKey::Size, tr("Size"), 2, HorizontalAlignment::Right)
                    },
                    self.sort_button(context, SortKey::Modified, tr(if in_bin { "Deleted" } else { "Modified" }), 3, HorizontalAlignment::Right),
                    if in_bin { View::from(StackPanel::new()) } else { self.resize_handle(context, Column::Size, 2) },
                    self.resize_handle(context, Column::Modified, 3),
                ))
        } else {
            StackPanel::new().into()
        };
        let mut body_items = vec![KeyedView::new(
            // results get a list of their own, so they start at the top whatever the folder was scrolled to
            if self.view == Place::Search { 10usize } else { 0usize },
            Border::new()
                .grid_column(0)
                .background_optional(self.theme.as_ref().map(Theme::surface))
                .capture_pointer_on_press(true)
                .on_pointer_pressed(context.callback(|info: PointerEventInfo| {
                    if info.is_right_button_pressed {
                        Message::ContextBackground(info.window_x, info.window_y)
                    } else if info.is_left_button_pressed {
                        Message::MarqueeStart(info.x, info.y)
                    } else {
                        Message::CloseMenu
                    }
                }))
                .on_pointer_moved(context.callback(|info: PointerEventInfo| Message::MarqueeMove(info.is_left_button_pressed)))
                .on_pointer_released(context.callback(|_: PointerEventInfo| Message::MarqueeEnd))
                .content(
                    ScrollViewer::new()
                        .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
                        .content(ItemsRepeater::new().horizontal_alignment(HorizontalAlignment::Stretch).virtual_source(source)),
                ),
        )];
        if let Some(marquee) = &self.marquee {
            let (left, top) = (marquee.origin.0.min(marquee.current.0), marquee.origin.1.min(marquee.current.1));
            body_items.push(KeyedView::new(
                3usize,
                Border::new()
                    .grid_column(0)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .vertical_alignment(VerticalAlignment::Top)
                    .margin(Thickness::new(left, top, 0.0, 0.0))
                    .width((marquee.origin.0 - marquee.current.0).abs())
                    .height((marquee.origin.1 - marquee.current.1).abs())
                    .opacity(MARQUEE_OPACITY)
                    .background_optional(self.theme.as_ref().map(Theme::accent)),
            ));
        }
        if self.loaded && !self.has_error && visible.is_empty() {
            let message = match (self.filter.is_empty(), self.entries.is_empty()) {
                (true, true) if self.acts_inside() => "There is nothing in here",
                (true, true) => "This folder is empty",
                (true, false) => "All items here are hidden",
                _ => "No items match the filter",
            };
            body_items.push(KeyedView::new(
                2usize,
                text(tr(message), self.theme.as_ref().map(Theme::muted))
                    .grid_column(0)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .vertical_alignment(VerticalAlignment::Center),
            ));
        }
        if !self.pane_hidden() {
            body_items.push(KeyedView::new(
                1usize,
                ScrollViewer::new()
                    .grid_column(1)
                    .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
                    .content(
                        StackPanel::new()
                            .spacing(STACK_GAP)
                            .margin(Thickness::new(CONTENT_MARGIN, STACK_GAP, CONTENT_MARGIN, 0.0))
                            .keyed_children(info_items),
                    ),
            ));
        }
        let footer = StackPanel::new()
            .spacing(STACK_GAP)
            .margin(Thickness::new(CARD_PADDING, FOOTER_GAP, CONTENT_MARGIN, FOOTER_GAP))
            .keyed_children(self.archive_strip(context).map(|strip| KeyedView::new(0usize, strip)).into_iter().chain(self.convert_strip(context).map(|strip| KeyedView::new(2usize, strip))).chain([KeyedView::new(
                1usize,
                caption(&self.status, self.theme.as_ref().map(|theme| if self.has_error { theme.urgent() } else { theme.muted() })),
            )]));
        let mut prompt_items = Vec::new();
        if let Some(prompt) = self.prompt {
            let (field, changed) = if prompt.uses_destination() {
                (&self.transfer_destination, transfer_destination_changed)
            } else {
                (&self.new_folder_name, folder_name_changed)
            };
            prompt_items.push(KeyedView::new(
                0usize,
                text(tr(prompt.label()), self.theme.as_ref().map(Theme::muted)).grid_column(0).vertical_alignment(VerticalAlignment::Center),
            ));
            prompt_items.push(KeyedView::new(
                1usize,
                TextBox::new()
                    .element_ref(&self.prompt_ref)
                    .grid_column(1)
                    .text(field)
                    .automation_name(tr(prompt.label()))
                    .on_text_changed(changed),
            ));
            prompt_items.push(KeyedView::new(
                2usize,
                Button::new().grid_column(2).style(ButtonStyle::Accent).on_click(context.message(Message::Confirm)).content(tr("OK")),
            ));
            prompt_items.push(KeyedView::new(
                3usize,
                Button::new().grid_column(3).on_click(context.message(Message::CancelPrompt)).content(tr("Cancel")),
            ));
        }
        let ui_theme = self.theme.as_ref();
        let icon_button = |glyph: icons::Icon, name: &str, enabled: bool, column: i32, message: Message| {
            let button = Button::new().grid_column(column);
            let button = if matches!(message, Message::Refresh) { button.element_ref(&self.refresh_ref) } else { button };
            button
                .automation_name(name)
                .style(ButtonStyle::Subtle)
                .is_enabled(enabled)
                .on_click(context.message(message))
                .content(icon_state(glyph, ICON_SIZE, ui_theme, enabled))
                .tooltip(name)
        };
        let address_view: View = if self.editing_address {
            TextBox::new()
                .element_ref(&self.address_ref)
                .automation_name(tr("Address"))
                .text(&self.address)
                .grid_column(4)
                .vertical_alignment(VerticalAlignment::Center)
                .on_text_changed(address_changed)
                .into()
        } else {
            Grid::new()
                .grid_column(4)
                .columns([GridLength::Auto, GridLength::STAR])
                .children((
                    BreadcrumbBar::new()
                        .grid_column(0)
                        .vertical_alignment(VerticalAlignment::Center)
                        .items_source(
                            self.crumbs()
                                .into_iter()
                                .enumerate()
                                .map(|(index, (label, _))| format!("{label}{}", ZERO_WIDTH.to_string().repeat(index)))
                                .collect::<Vec<_>>(),
                        )
                        .on_item_clicked(context.callback(Message::Crumb)),
                    Border::new()
                        .grid_column(1)
                        .opacity(MENU_DIM)
                        .background_optional(self.theme.as_ref().map(Theme::background))
                        .on_pointer_pressed(context.callback(|_: PointerEventInfo| Message::EditAddress)),
                ))
        };
        let top = StackPanel::new().spacing(BAR_GAP).children((
            Grid::new()
                .columns([
                    GridLength::Auto,
                    GridLength::Auto,
                    GridLength::Auto,
                    GridLength::Auto,
                    GridLength::STAR,
                    GridLength::Pixel(if self.list_width < COMPACT_BELOW { FILTER_COMPACT_WIDTH } else { FILTER_WIDTH }),
                ])
                .column_spacing(ROW_GAP)
                .children((
                    icon_button(icons::Icon::ArrowLeft, tr("Back"), !self.back.is_empty(), 0, Message::Back),
                    icon_button(icons::Icon::ArrowRight, tr("Forward"), !self.forward.is_empty(), 1, Message::Forward),
                    icon_button(icons::Icon::ArrowUp, tr("Up"), true, 2, Message::Parent),
                    icon_button(icons::Icon::ArrowClockwise, tr("Refresh"), true, 3, Message::Refresh),
                    address_view,
                    Grid::new().grid_column(5).vertical_alignment(VerticalAlignment::Center).children((
                        TextBox::new()
                            .text(&self.filter)
                            .automation_name(tr("Filter by name"))
                            .placeholder_text(tr("Filter by name"))
                            .element_ref(&self.filter_ref)
                            .on_text_changed(context.callback(Message::Filter)),
                        if matches!(self.view, Place::Folder | Place::Search) { self.subfolders_toggle(context) } else { View::from(StackPanel::new()) },
                    )),
                )),
            command_bar,
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(ROW_GAP)
                .keyed_children(prompt_items),
        ));
        let content = Grid::new()
            .key_accelerators(KeyAccelerators::new([KeyAccelerator::new(
                AcceleratorKey::R,
                AcceleratorModifiers::Control,
                context.message(Message::Refresh),
            )]))
            .rows([GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .children((
                Grid::new().grid_row(0).margin(Thickness::new(CARD_PADDING + ROW_INSET, 0.0, 0.0, 0.0)).children((header,)),
                Border::new()
                    .grid_row(1)
                    .corner_radius(radius(CONTENT_RADIUS))
                    .background_optional(self.theme.as_ref().map(Theme::surface))
                    .border_thickness(Thickness::uniform(if square() { FRAME_WIDTH } else { 0.0 }))
                    .border_brush_optional(self.theme.as_ref().filter(|_| square()).map(Theme::accent))
                    .padding(Thickness::new(CARD_PADDING, CARD_PADDING, CARD_PADDING, CARD_PADDING))
                    .content(
                        Grid::new()
                            .columns(if self.pane_hidden() { vec![GridLength::STAR] } else { vec![GridLength::STAR, GridLength::Pixel(PANE_WIDTH)] })
                            .keyed_children(body_items),
                    ),
                Grid::new().grid_row(2).children((footer,)),
            ));
        let theme = self.theme.as_ref();
        let place = |label: &str, glyph: icons::Icon, current: bool, tooltip: String, message: Message, middle: Option<PathBuf>, eject: Option<PathBuf>| {
            let button = Button::new()
                .grid_column(1)
                .automation_name(label.to_owned())
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Left)
                .style(ButtonStyle::Subtle)
                .on_click(context.message(message))
                .content(StackPanel::new().orientation(Orientation::Horizontal).spacing(ROW_GAP).children((
                    icon(glyph, ICON_SIZE, theme),
                    text(label, theme.map(Theme::foreground)),
                )))
                .tooltip(tooltip);
            let bar = Border::new()
                .grid_column(0)
                .width(ACCENT_BAR_WIDTH)
                .height(ACCENT_BAR_HEIGHT)
                .corner_radius(CornerRadius::uniform(ACCENT_BAR_WIDTH))
                .background_optional(if current { theme.map(Theme::accent) } else { None });
            let eject_cell: View = match eject {
                Some(path) => Border::new()
                    .grid_column(2)
                    .content(
                        Button::new()
                            .automation_name(format!("{} {label}", tr("Eject")))
                            .style(ButtonStyle::Subtle)
                            .on_click(context.message(Message::Eject(path)))
                            .content(icon(icons::Icon::Eject, ICON_SIZE, theme))
                            .tooltip(tr("Eject").to_owned()),
                    ),
                None => Border::new().grid_column(2).into(),
            };
            Border::new()
                .on_pointer_pressed(context.callback(move |info: PointerEventInfo| match (&middle, info.is_middle_button_pressed, info.is_right_button_pressed) {
                    (Some(path), true, _) => Message::OpenInTab(path.clone()),
                    (Some(path), _, true) => Message::ContextSide(path.clone(), info.window_x, info.window_y),
                    _ => Message::CloseMenu,
                }))
                .corner_radius(radius(CARD_RADIUS))
                .background_optional(if current { theme.and_then(Theme::selection) } else { None })
                .content(Grid::new().columns([GridLength::Pixel(ACCENT_BAR_WIDTH + ROW_GAP), GridLength::STAR, GridLength::Auto]).children((bar, button, eject_cell)))
        };
        let mut sidebar_items: Vec<KeyedView> = Vec::new();
        let mut defaults: Vec<(String, icons::Icon, bool, String, Message, Option<PathBuf>)> = [
            ("Favorites", icons::Icon::Star, Place::Favorites),
            ("Recent", icons::Icon::Clock, Place::Recent),
            ("Recycle Bin", icons::Icon::Trash, Place::RecycleBin),
            ("This PC", icons::Icon::DesktopTower, Place::ThisPc),
        ]
        .into_iter()
        .map(|(key, glyph, view)| (tr(key).to_owned(), glyph, self.view == view, tr(key).to_owned(), Message::OpenView(view), None))
        .collect();
        defaults.extend(self.places.iter().map(|(label, path)| {
            let current = self.view == Place::Folder && *path == self.path;
            (label.clone(), place_icon(path, false), current, path.to_string_lossy().into_owned(), Message::OpenFolder(path.clone()), Some(path.clone()))
        }));
        if self.places_list {
            for (index, (label, glyph, current, tooltip, message, middle)) in defaults.into_iter().enumerate() {
                sidebar_items.push(KeyedView::new(index, place(&label, glyph, current, tooltip, message, middle, None)));
            }
        } else {
            let per_row = (((self.sidebar_width - SCROLL_ALLOWANCE) / (PLACE_TILE + TIGHT_GAP)) as usize).max(1);
            let rows = defaults.chunks(per_row).enumerate().map(|(row, tiles)| {
                let tiles = tiles.iter().enumerate().map(|(slot, (label, glyph, current, _, message, middle))| {
                    let (message, middle) = (message.clone(), middle.clone());
                    KeyedView::new(
                        slot,
                        Border::new()
                            .corner_radius(radius(CARD_RADIUS))
                            .background_optional(if *current { theme.and_then(Theme::selection) } else { None })
                            .on_pointer_pressed(context.callback(move |info: PointerEventInfo| match (&middle, info.is_middle_button_pressed, info.is_right_button_pressed) {
                                (Some(path), true, _) => Message::OpenInTab(path.clone()),
                                (Some(path), _, true) => Message::ContextSide(path.clone(), info.window_x, info.window_y),
                                _ => Message::CloseMenu,
                            }))
                            .content(
                                Button::new()
                                    .automation_name(label.clone())
                                    .width(PLACE_TILE)
                                    .height(PLACE_TILE)
                                    .style(ButtonStyle::Subtle)
                                    .on_click(context.message(message))
                                    .content(icon(*glyph, ICON_SIZE, theme))
                                    .tooltip(label.clone()),
                            ),
                    )
                });
                KeyedView::new(row, StackPanel::new().orientation(Orientation::Horizontal).spacing(TIGHT_GAP).keyed_children(tiles.collect::<Vec<_>>()))
            });
            sidebar_items.push(KeyedView::new(PLACES_KEY, StackPanel::new().spacing(TIGHT_GAP).margin(Thickness::new(0.0, 0.0, 0.0, CARD_PADDING)).keyed_children(rows.collect::<Vec<_>>())));
        }
        if !self.pinned.is_empty() {
            let pins = self.pinned.iter().map(|path| {
                let label = self.pin_label(path);
                let folder = self.pin_links.get(path).unwrap_or(path);
                let current = self.view == Place::Folder && *folder == self.path;
                let (opened, new_tab, armed, entered) = (path.clone(), folder.clone(), path.clone(), path.clone());
                // a resolved link is known to be a folder: no stat on a possibly stalled target
                let glyph = if self.pin_links.contains_key(path) || folder.is_dir() { place_icon(folder, true) } else { icons::Icon::File };
                let hovered = self.hovered_pin.as_ref() == Some(path);
                KeyedView::new(
                    path.to_string_lossy().into_owned(),
                    {
                        Border::new()
                            .automation_name(label.clone())
                            .corner_radius(radius(CARD_RADIUS))
                            // a transparent brush still takes pointer hits across the whole row
                            .background(if current || hovered { theme.and_then(Theme::selection).unwrap_or(Brush::Solid(Color::transparent())) } else { Brush::Solid(Color::transparent()) })
                            .on_pointer_entered(context.callback(move |_: PointerEventInfo| Message::PinHover(Some(entered.clone()))))
                            .on_pointer_exited(context.callback(|_: PointerEventInfo| Message::PinHover(None)))
                            .padding(Thickness::new(ACCENT_BAR_WIDTH + ROW_GAP - PIN_INDENT_TRIM + PIN_ITEM_INSET, PIN_PADDING, 0.0, PIN_PADDING))
                            .on_pointer_pressed(context.callback(move |info: PointerEventInfo| {
                                if info.is_middle_button_pressed {
                                    Message::OpenInTab(new_tab.clone())
                                } else if info.is_right_button_pressed {
                                    Message::ContextSide(armed.clone(), info.window_x, info.window_y)
                                } else {
                                    Message::PinDown(armed.clone())
                                }
                            }))
                            .on_pointer_released(context.callback(move |_: PointerEventInfo| Message::OpenPin(opened.clone())))
                            .content(StackPanel::new().orientation(Orientation::Horizontal).spacing(ROW_GAP).children((
                                icon(glyph, ICON_SIZE, theme),
                                text(&label, theme.map(Theme::foreground)),
                            ))
                            .tooltip(path.to_string_lossy().into_owned()))
                    },
                )
            });
            sidebar_items.push(KeyedView::new(
                PINS_KEY,
                StackPanel::new().spacing(TIGHT_GAP).keyed_children(pins),
            ));
        }
        let mut device_items: Vec<KeyedView> = Vec::new();
        if !self.drives.is_empty() {
            device_items.push(KeyedView::new(
                DEVICES_HEADER_KEY,
                StackPanel::new().margin(Thickness::new(0.0, DEVICES_HEADER_GAP, 0.0, 0.0)).children((
                    Border::new().height(1.0).opacity(DEVICES_RULE_OPACITY).background_optional(theme.map(Theme::muted)),
                    caption(tr("Devices"), theme.map(Theme::muted)).margin(Thickness::new(ACCENT_BAR_WIDTH + ROW_GAP + BUTTON_INSET, DEVICES_HEADER_GAP, 0.0, 0.0)),
                )),
            ));
            for (index, drive) in self.drives.iter().enumerate() {
                let glyph = match drive.kind {
                    directory::DriveKind::Removable => icons::Icon::Usb,
                    directory::DriveKind::Optical => icons::Icon::Disc,
                    directory::DriveKind::Network => icons::Icon::HardDrives,
                    directory::DriveKind::Fixed => icons::Icon::HardDrive,
                };
                let ejectable = matches!(drive.kind, directory::DriveKind::Removable | directory::DriveKind::Optical);
                device_items.push(KeyedView::new(
                    DEVICES_KEY + index,
                    place(
                        &drive.label,
                        glyph,
                        self.view == Place::Folder && drive.path == self.path,
                        drive.path.to_string_lossy().into_owned(),
                        Message::OpenFolder(drive.path.clone()),
                        Some(drive.path.clone()),
                        ejectable.then(|| drive.path.clone()),
                    ),
                ));
            }
        }
        let splitter = Border::new()
            .grid_column(1)
            .width(SPLITTER_WIDTH)
            .background_optional(self.theme.as_ref().map(Theme::background))
            .capture_pointer_on_press(true)
            .on_pointer_pressed(context.callback(|_: PointerEventInfo| Message::SidebarStart(shell::cursor_x())))
            .on_pointer_moved(context.callback(|info: PointerEventInfo| Message::SidebarDrag(shell::cursor_x(), info.is_left_button_pressed)))
            .on_pointer_released(context.callback(|_: PointerEventInfo| Message::SidebarEnd))
            .content(
                Border::new()
                    .width(HANDLE_WIDTH)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .background_optional(self.theme.as_ref().map(Theme::muted)),
            );
        let body = Grid::new()
            .grid_row(1)
            .columns([GridLength::Auto, GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .grid_column(0)
                    .width(self.sidebar_width)
                    .drop_policy(DragDropPolicy::new().storage_items(DragDropAction::new(DragDropOperation::Link).caption(tr("Pin to sidebar"))))
                    .on_drop(context.callback(Message::DroppedOnSidebar))
                    .content(Grid::new().rows([GridLength::STAR, GridLength::Auto]).children((
                        ScrollViewer::new().grid_row(0).content(StackPanel::new().spacing(TIGHT_GAP).keyed_children(sidebar_items)),
                        StackPanel::new().grid_row(1).spacing(TIGHT_GAP).margin(Thickness::new(0.0, 0.0, 0.0, CARD_PADDING)).keyed_children(device_items),
                    ))),
                splitter,
                Border::new()
                    .grid_column(2)
                    .background_optional(self.theme.as_ref().map(Theme::background))
                    .drop_policy(
                        DragDropPolicy::new().storage_items(
                            DragDropAction::new(DragDropOperation::Copy).caption(tr("Copy here")),
                        ),
                    )
                    .on_drop(context.callback(Message::Dropped))
                    .content(content),
            ));
        let background = self.theme.as_ref().map(Theme::background);
        let page = Grid::new()
            .margin(Thickness::new(WINDOW_MARGIN, TITLE_BAR_HEIGHT, WINDOW_MARGIN, WINDOW_MARGIN))
            .rows([GridLength::Auto, GridLength::STAR])
            .children((Grid::new().grid_row(0).margin(Thickness::new(0.0, 0.0, 0.0, BAR_GAP)).children((top,)), body));
        let mut items = vec![KeyedView::new(0usize, page)];
        // the tabs live in the title bar, next to the caption buttons
        items.push(KeyedView::new(2usize, TitleBar::new().title("").vertical_alignment(VerticalAlignment::Top).slot(TitleBarSlot::Content, tab_strip)));
        if let Some((x, y, target)) = &self.menu {
            items.push(KeyedView::new(1usize, self.context_menu(context, *x, *y, *target)));
        }
        if let Some(erase) = &self.asking {
            // keyed per question, so a focused button is never carried from one to the other
            let key = if matches!(erase, Erase::Everything) { 4usize } else { 3 };
            items.push(KeyedView::new(key, self.erase_dialog(erase, context)));
        }
        if let Some(dialog) = self.archive_dialog_view(context) {
            items.push(KeyedView::new(5usize, dialog));
        }
        Grid::new().background_optional(background).keyed_children(items)
    }
}

impl Explorer {
    // A sidebar menu borrows the selection for its target, so closing it without a command gives the selection back.
    fn close_side_menu(&mut self) {
        let side = self.menu.is_some_and(|(_, _, kind)| kind == MenuKind::Side);
        self.close_menu();
        if side {
            self.selected.clear();
            self.refresh_status();
        }
    }

    fn close_menu(&mut self) {
        if self.menu.take().is_some() {
            self.menu_closed_at = Some(std::time::Instant::now());
        }
        self.menu_focus = None;
    }

    fn menu_items(&self, kind: MenuKind) -> Vec<(String, bool)> {
        let commands = self.commands();
        self.menu_entries(&commands, kind).into_iter().map(|command| (command.label.clone(), command.enabled && command.message.is_some())).collect()
    }

    fn move_menu_focus(&mut self, down: bool) {
        let Some((_, _, kind)) = self.menu else { return };
        let items = self.menu_items(kind);
        let count = items.len();
        let mut index = self.menu_focus;
        for _ in 0..count {
            let next = match (index, down) {
                (None, true) => 0,
                (None, false) => count - 1,
                (Some(current), true) => (current + 1) % count,
                (Some(current), false) => (current + count - 1) % count,
            };
            index = Some(next);
            if items[next].1 {
                self.menu_focus = index;
                return;
            }
        }
    }

    // Selects the entry at `target`, or the span from the anchor to it when extending.
    fn select_span(&mut self, visible: &[std::sync::Arc<Entry>], target: usize, extend: bool) {
        let path = visible[target].path.clone();
        if extend {
            let from = self.anchor.clone().or_else(|| self.cursor.clone()).unwrap_or_else(|| path.clone());
            let start = visible.iter().position(|entry| entry.path == from).unwrap_or(target);
            self.anchor = Some(from);
            self.selected = visible[start.min(target)..=start.max(target)].iter().map(|entry| entry.path.clone()).collect();
        } else {
            self.anchor = Some(path.clone());
            self.selected = HashSet::from([path]);
        }
    }

    fn focus_entry(&mut self, visible: &[std::sync::Arc<Entry>], target: usize, extend: bool, context: &ComponentContext<Self>) {
        self.select_span(visible, target, extend);
        self.cursor = Some(visible[target].path.clone());
        self.refresh_status();
        let name = visible[target].name.clone();
        let fraction = target as f64 / visible.len().saturating_sub(1).max(1) as f64;
        let _task = context.spawn_background(move |_| {
            scroll::reveal(&name, fraction);
            Message::Focus(true)
        });
    }

    fn move_selection(&mut self, key: keys::Key, context: &ComponentContext<Self>) {
        let visible = self.visible_entries();
        if visible.is_empty() {
            return;
        }
        let last = visible.len() - 1;
        let per_row = self.layout.cell_width().map_or(1, |cell| ((self.list_width / cell) as usize).max(1));
        let backwards = matches!(key, keys::Key::MoveUp | keys::Key::MoveLeft | keys::Key::Home);
        let current = self.cursor.as_ref().and_then(|cursor| visible.iter().position(|entry| entry.path == *cursor)).or_else(|| {
            let mut chosen = visible.iter().enumerate().filter(|(_, entry)| self.selected.contains(&entry.path)).map(|(index, _)| index);
            if backwards { chosen.next() } else { chosen.next_back() }
        });
        let target = match (key, current) {
            (keys::Key::Home, _) => 0,
            (keys::Key::End, _) => last,
            (keys::Key::MoveDown, Some(index)) => (index + per_row).min(last),
            (keys::Key::MoveDown, None) => 0,
            (keys::Key::MoveUp, Some(index)) => index.saturating_sub(per_row),
            (keys::Key::MoveUp, None) => last,
            (keys::Key::MoveRight, Some(index)) if per_row > 1 => (index + 1).min(last),
            (keys::Key::MoveLeft, Some(index)) if per_row > 1 => index.saturating_sub(1),
            (_, Some(index)) => index,
            (_, None) => 0,
        };
        self.focus_entry(&visible, target, keys::shift_down(), context);
    }

    fn menu_entries<'a>(&self, commands: &'a [Command], kind: MenuKind) -> Vec<&'a Command> {
        let find = |label: &str| {
            let label = tr_dynamic(label);
            commands.iter().find(|command| command.label == label)
        };
        let pick = |labels: &[&str]| -> Vec<&'a Command> { labels.iter().filter_map(|label| find(label)).collect() };
        match kind {
            MenuKind::Item if self.view == Place::RecycleBin => pick(&["Restore", "Delete permanently"]),
            MenuKind::Background if self.view == Place::RecycleBin => pick(&["Restore all", "Empty Recycle Bin"]),
            MenuKind::Item if self.acts_inside() => pick(&["Copy", "Extract here", "Extract into folder", "Extract to…", "Rename selected", "Delete permanently", "Copy path"]),
            MenuKind::Background if self.acts_inside() => pick(&["Paste here", "Create folder", "Extract here", "Extract into folder", "Extract to…", "Test archive", "Copy path"]),
            MenuKind::Item => ["Cut", "Copy", "Paste here", "Rename selected", "Delete to Recycle Bin", "Open as archive", "Extract here", "Extract to…", "Compress to zip", "Compress…", OPEN_WITH, CONVERT, ORGANIZE, "Properties", "Show more options"].iter().filter_map(|label| find(label)).filter(|command| command.enabled || !(matches!(command.message, Some(Message::Archive(_))) || command.label == tr_dynamic(CONVERT))).collect(),
            MenuKind::Organize => ["Copy path", "Share", "Add tags", "Add to favorites", "Remove from favorites", "Pin to sidebar", "Unpin from sidebar", "Terminal here"].iter().filter_map(|label| find(label)).collect(),
            MenuKind::Convert => commands.iter().filter(|command| matches!(command.message, Some(Message::Convert(_)))).collect(),
            MenuKind::OpenWith => commands.iter().filter(|command| matches!(command.message, Some(Message::OpenWithApp(_))) || command.label == tr_dynamic("Choose another app…")).collect(),
            MenuKind::Side => ["Open in new tab", "Pin to sidebar", "Unpin from sidebar", "Add to favorites", "Remove from favorites", "Copy path", "Properties", "Show more options"].iter().filter_map(|label| find(label)).collect(),
            MenuKind::Background => ["Paste here", "Paste as shortcut", "Create folder", "Create file", "Terminal here", "Open in editor", "Select none", "Show more options"].iter().filter_map(|label| find(label)).collect(),
            MenuKind::New => NEW_LABELS.iter().filter_map(|label| find(label)).collect(),
            MenuKind::Sort => self.sort_labels().iter().filter_map(|label| find(label)).collect(),
            MenuKind::More => {
                let mut entries: Vec<&Command> = Vec::new();
                let hidden: &[&str] = if self.window_width < NARROW_BAR_BELOW { &NARROW_HIDDEN } else { &[] };
                for label in hidden.iter().chain(&MORE_LABELS) {
                    if label.is_empty() {
                        // a group with nothing available leaves no stray divider
                        if entries.last().is_some_and(|last| last.message.is_some()) {
                            entries.extend(commands.iter().find(|command| command.message.is_none()));
                        }
                    } else {
                        entries.extend(find(label).filter(|command| command.enabled));
                    }
                }
                entries
            }
            MenuKind::View => commands
                .iter()
                .filter(|command| matches!(command.message, Some(Message::TogglePane | Message::CycleLayout | Message::ToggleExtensions | Message::ToggleHidden | Message::ToggleRecursive)))
                .collect(),
            MenuKind::All => {
                let shown: Vec<String> = [ORGANIZE, OPEN_WITH, CONVERT, VIEW, ALL_COMMANDS].into_iter().map(tr_dynamic).collect();
                commands.iter().filter(|command| command.enabled && command.message.is_some() && !matches!(command.message, Some(Message::OpenWithApp(_))) && !shown.contains(&command.label)).collect()
            }
        }
    }

    fn sort_labels(&self) -> [&'static str; 5] {
        [self.sort_label(SortKey::Name, "Sort by name"), self.sort_label(SortKey::Size, "Sort by size"), self.sort_label(SortKey::Modified, "Sort by date"), self.group.label(), self.layout.label()]
    }

    fn context_menu(&self, context: &ViewContext<Self>, x: f64, y: f64, kind: MenuKind) -> View {
        let commands = self.commands();
        let entries = self.menu_entries(&commands, kind);
        let height = entries.iter().map(|command| if command.message.is_some() { MENU_ITEM_HEIGHT } else { MENU_SEPARATOR_HEIGHT }).sum::<f64>() + 2.0 * (MENU_PADDING + DIVIDER);
        let left = x.min(self.window_width - MENU_WIDTH - WINDOW_MARGIN).max(0.0);
        let height = height.min(self.window_height - 2.0 * WINDOW_MARGIN);
        let top = y.min(self.window_height - height - WINDOW_MARGIN).max(0.0);
        let items = entries.into_iter().enumerate().map(|(index, command)| {
            // keyed by menu and command: a reused button keeps keyboard focus and would carry it onto another command
            let key = format!("{}-{index}-{}", kind as usize, command.label);
            if command.message.is_none() {
                let rule = Border::new()
                    .height(DIVIDER)
                    .margin(Thickness::new(ROW_GAP, (MENU_SEPARATOR_HEIGHT - DIVIDER) / 2.0, ROW_GAP, (MENU_SEPARATOR_HEIGHT - DIVIDER) / 2.0))
                    .background_optional(self.theme.as_ref().map(Theme::muted));
                return KeyedView::new(key, rule);
            }
            KeyedView::new(
                key,
                Border::new()
                    .corner_radius(radius(CARD_RADIUS))
                    .background_optional(if self.menu_focus == Some(index) { self.theme.as_ref().and_then(Theme::selection) } else { None })
                    .content(Button::new()
                    .automation_name(command.label.clone())
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Left)
                    .height(MENU_ITEM_HEIGHT)
                    .is_enabled(command.enabled)
                    .on_click(context.message(Message::MenuCommand(command.label.clone())))
                    .content(
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(ROW_GAP)
                            .children((
                                match (command.icon, command.image.as_ref().and_then(|file| Image::new().source_file(file).ok())) {
                                    (_, Some(image)) => image.width(ICON_SIZE).height(ICON_SIZE).stretch(Stretch::Uniform).into(),
                                    (Some(glyph), None) => icon_state(glyph, ICON_SIZE, self.theme.as_ref(), command.enabled),
                                    (None, None) => StackPanel::new().width(ICON_SIZE).into(),
                                },
                                text(&command.label, self.theme.as_ref().map(Theme::foreground)),
                            )),
                    )),
            )
        });
        let backdrop = Border::new()
            .opacity(MENU_DIM)
            .background_optional(self.theme.as_ref().map(Theme::background))
            .on_pointer_pressed(context.callback(|_: PointerEventInfo| Message::CloseMenu));
        let card = Border::new()
            .width(MENU_WIDTH)
            .horizontal_alignment(HorizontalAlignment::Left)
            .vertical_alignment(VerticalAlignment::Top)
            .margin(Thickness::new(left, top, 0.0, 0.0))
            .padding(Thickness::new(MENU_PADDING, MENU_PADDING, MENU_PADDING, MENU_PADDING))
            .corner_radius(radius(MENU_RADIUS))
            .border_thickness(Thickness::new(DIVIDER, DIVIDER, DIVIDER, DIVIDER))
            .border_brush_optional(self.theme.as_ref().map(Theme::muted))
            .background_optional(self.theme.as_ref().map(Theme::surface))
            .height(height)
            .content(ScrollViewer::new().content(StackPanel::new().keyed_children(items)));
        Grid::new().children((backdrop, card))
    }

    fn watch_keys(&self, receiver: keys::Receiver, context: &ComponentContext<Self>) {
        let _task = context.spawn_background(move |cancel| {
            let key = keys::next(&receiver, &cancel);
            Message::Key(receiver, key)
        });
    }

    fn handle_key(&mut self, key: keys::Key, context: &ComponentContext<Self>) {
        // the confirmation owns the keyboard; Enter reaches its focused button natively, so it is never answered here
        if self.asking.is_some() {
            if key == keys::Key::Cancel {
                self.asking = None;
            }
            return;
        }
        if self.archive_dialog() {
            match key {
                keys::Key::Cancel => self.archive_message(Msg::Dismiss, context),
                keys::Key::Confirm => self.archive_message(Msg::Accept(archive_view::Choice::Main), context),
                keys::Key::Tab { back } => self.focus_dialog(back, context),
                _ => {}
            }
            return;
        }
        match key {
            keys::Key::Tab { .. } => {}
            keys::Key::ExtractHere | keys::Key::ExtractTo | keys::Key::CompressTo if self.menu.is_some() => {}
            keys::Key::ExtractHere => self.archive_message(Msg::Here(jobs::Folder::Smart), context),
            keys::Key::ExtractTo => self.archive_message(Msg::ToDialog, context),
            keys::Key::CompressTo => self.update(Message::Archive(Msg::CompressDialog), context),
            keys::Key::Copy => self.update(Message::Clip(false), context),
            keys::Key::Cut => self.update(Message::Clip(true), context),
            keys::Key::Paste => self.update(Message::Paste, context),
            keys::Key::Undo => self.update(Message::Undo, context),
            keys::Key::NewWindow => self.update(Message::NewWindow, context),
            keys::Key::NewTab => self.update(Message::NewTab, context),
            keys::Key::CloseTab => self.update(Message::CloseTab, context),
            keys::Key::NextTab => self.update(Message::NextTab, context),
            keys::Key::Redo => self.update(Message::Redo, context),
            keys::Key::Delete => self.update(Message::DeleteSelected, context),
            keys::Key::Up => self.update(Message::Parent, context),
            keys::Key::ToggleHidden => self.update(Message::ToggleHidden, context),
            keys::Key::Refresh => self.update(Message::Refresh, context),
            keys::Key::MoveUp | keys::Key::MoveDown if self.menu.is_some() => self.move_menu_focus(key == keys::Key::MoveDown),
            keys::Key::Open if self.menu.is_some() => {
                if let (Some((_, _, kind)), Some(index)) = (self.menu, self.menu_focus)
                    && let Some((label, true)) = self.menu_items(kind).into_iter().nth(index)
                {
                    self.update(Message::MenuCommand(label), context);
                }
            }
            keys::Key::MoveLeft | keys::Key::MoveRight | keys::Key::Home | keys::Key::End | keys::Key::Char(_) if self.menu.is_some() => {}
            keys::Key::MoveUp | keys::Key::MoveDown | keys::Key::MoveLeft | keys::Key::MoveRight | keys::Key::Home | keys::Key::End => self.move_selection(key, context),
            keys::Key::Char(character) => {
                let now = std::time::Instant::now();
                if now.duration_since(self.type_ahead.1) > TYPE_AHEAD_WINDOW {
                    self.type_ahead.0.clear();
                }
                self.type_ahead = (format!("{}{character}", self.type_ahead.0), now);
                let visible = self.visible_entries();
                if let Some(target) = visible.iter().position(|entry| name_key(entry).0.starts_with(&self.type_ahead.0)) {
                    self.focus_entry(&visible, target, false, context);
                }
            }
            keys::Key::PinUp => self.update(Message::MovePin(-1), context),
            keys::Key::PinDown => self.update(Message::MovePin(1), context),
            keys::Key::Back => self.update(Message::Back, context),
            keys::Key::Forward => self.update(Message::Forward, context),
            keys::Key::PrevTab => self.update(Message::SwitchTab((self.active_tab + self.tabs.len() - 1) % self.tabs.len()), context),
            keys::Key::MoveTabLeft => self.update(Message::MoveTab(-1), context),
            keys::Key::MoveTabRight => self.update(Message::MoveTab(1), context),
            keys::Key::Search => self.update(Message::Ask(Prompt::Search), context),
            keys::Key::Palette => self.update(Message::Ask(Prompt::Palette), context),
            keys::Key::ReopenTab => self.update(Message::ReopenTab, context),
            keys::Key::JumpTab(index) => {
                if index < self.tabs.len() {
                    self.update(Message::SwitchTab(index), context);
                }
            }
            keys::Key::QuickLook => self.update(Message::TogglePane, context),
            keys::Key::Rename => self.update(Message::Command(tr_dynamic("Rename selected")), context),
            keys::Key::NewFolder => self.update(Message::Command(tr_dynamic("Create folder")), context),
            keys::Key::CopyPath => self.update(Message::CopyPath(false), context),
            keys::Key::Properties => self.update(Message::Command(tr_dynamic("Properties")), context),
            keys::Key::DeletePermanently => self.update(Message::DeletePermanently, context),
            keys::Key::FocusFilter => {
                let _ = self.filter_ref.request_focus();
            }
            keys::Key::Confirm => self.update(Message::Confirm, context),
            keys::Key::Cancel => self.update(Message::CancelPrompt, context),
            keys::Key::FocusAddress => self.update(Message::EditAddress, context),
            keys::Key::ContextMenu => {
                let target = self.selected.iter().next().cloned();
                let name = target.as_ref().map(|path| self.shown_name(path));
                let _task = context.spawn_background(move |_| {
                    Message::ContextKey(target, name.and_then(|name| scroll::anchor(&name)))
                });
            }
            keys::Key::Open => {
                let mut chosen = self.selected.iter();
                if let (Some(path), None) = (chosen.next().cloned(), chosen.next())
                    && let Some(entry) = self.entries.iter().find(|entry| entry.path == path)
                {
                    let message = if entry.is_directory { Message::OpenFolder(path) } else { Message::OpenFile(path) };
                    self.update(message, context);
                }
            }
            keys::Key::SelectAll => self.update(Message::SelectAll(true), context),
        }
    }

    // Focus left on a removed field falls on the first sidebar button, where one more Enter would open it. Refresh holds it until a row can: in a text field the next shortcut would be typed.
    fn leave_prompt(&mut self, context: &ComponentContext<Self>) {
        let editing = std::mem::take(&mut self.editing_address);
        if self.prompt.take().is_none() && !editing {
            return;
        }
        let _ = self.refresh_ref.request_focus();
        let _task = context.spawn_background(|_| {
            std::thread::sleep(std::time::Duration::from_millis(60));
            Message::FocusList
        });
    }

    // The field is not in the tree until the next render, so the first attempt waits for it.
    fn retry_focus_soon(&self, context: &ComponentContext<Self>) {
        let _task = context.spawn_background(|_| {
            std::thread::sleep(std::time::Duration::from_millis(150));
            Message::RetryFocus
        });
    }

    fn request_address_focus(&mut self, context: &ComponentContext<Self>) {
        self.focus_attempts += 1;
        let sender = context.sender();
        let prompt = self.focus_prompt;
        let report = move |result: Result<bool, _>| {
            let focused = matches!(result, Ok(true));
            let _ = sender.send(if focused && prompt { Message::PromptFocused } else { Message::Focus(focused) });
        };
        let accepted = if prompt { self.prompt_ref.request_focus_result(report) } else { self.address_ref.request_focus_result(report) };
        if !accepted {
            self.focus_attempts = u8::MAX;
        }
    }

    fn list_revision(&self, needle: &str, visible: usize) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.hovered_row.hash(&mut hasher);
        (
            self.load_generation,
            self.sort,
            self.descending,
            needle,
            visible,
            self.theme_version,
            self.hide_extensions,
            self.layout,
            self.group,
            (self.columns.size.to_bits(), self.columns.modified.to_bits()),
            self.deleting || self.transferring,
            self.list_width.to_bits(),
        )
            .hash(&mut hasher);
        self.thumbs.len().hash(&mut hasher);
        self.dragged.is_empty().hash(&mut hasher);
        // order-independent so HashSet iteration order cannot change the revision
        let selection = self
            .selected
            .iter()
            .map(|path| {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                path.hash(&mut hasher);
                hasher.finish()
            })
            .fold(0u64, |acc, hash| acc ^ hash);
        (hasher.finish() ^ selection).wrapping_add(self.selected.len() as u64)
    }

    fn resize_handle(&self, context: &ViewContext<Self>, column: Column, grid_column: i32) -> View {
        Border::new()
            .grid_column(grid_column)
            .width(HANDLE_HIT_WIDTH)
            .horizontal_alignment(HorizontalAlignment::Left)
            .margin(Thickness::new(-(COLUMN_GAP + HANDLE_HIT_WIDTH) / 2.0, HANDLE_INSET, 0.0, HANDLE_INSET))
            .background_optional(self.theme.as_ref().map(Theme::background))
            .capture_pointer_on_press(true)
            .on_pointer_pressed(context.callback(move |_: PointerEventInfo| Message::ResizeStart(column, shell::cursor_x())))
            .on_pointer_moved(context.callback(|info: PointerEventInfo| Message::ResizeDrag(shell::cursor_x(), info.is_left_button_pressed)))
            .on_pointer_released(context.callback(|_: PointerEventInfo| Message::ResizeEnd))
            .on_pointer_entered(context.callback(move |_: PointerEventInfo| Message::HandleHover(Some(column))))
            .on_pointer_exited(context.callback(|_: PointerEventInfo| Message::HandleHover(None)))
            .content(
                Border::new()
                    .width(HANDLE_WIDTH)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .background_optional(if self.hovered_handle == Some(column) || self.drag.is_some() { self.theme.as_ref().map(Theme::muted) } else { None }),
            )
    }

    fn sort_button(
        &self,
        context: &ViewContext<Self>,
        key: SortKey,
        name: &str,
        column: i32,
        align: HorizontalAlignment,
    ) -> View {
        let label = name;
        let theme = self.theme.as_ref();
        let active = self.sort == key;
        let label = TextBlock::new()
            .text(label)
            .font_size(FONT_CAPTION)
            .font_weight(FontWeight::SEMI_BOLD)
            .foreground_optional(theme.map(if active { Theme::foreground } else { Theme::muted }));
        let arrow = active.then(|| icon(if self.descending { icons::Icon::CaretDown } else { icons::Icon::CaretUp }, ICON_SIZE_SMALL, theme));
        let content = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(TIGHT_GAP)
            .vertical_alignment(VerticalAlignment::Center)
            .keyed_children(std::iter::once(View::from(label)).chain(arrow).enumerate().map(|(index, view)| KeyedView::new(index, view)).collect::<Vec<_>>());
        Button::new()
            .grid_column(column)
            .min_width(0.0)
            .margin(match key {
                SortKey::Name => Thickness::new(ICON_WIDTH, 0.0, 0.0, 0.0),
                SortKey::Size => Thickness::new(0.0, 0.0, -BUTTON_INSET, 0.0),
                SortKey::Modified => Thickness::new(0.0, 0.0, ROW_TRAILING - BUTTON_INSET, 0.0),
            })
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(align)
            .style(ButtonStyle::Subtle)
            .on_click(context.message(Message::Sort(key)))
            .content(content)
            .tooltip(format!("{} {}", tr("Sort by"), name))
    }

    fn paste(&mut self, context: &ComponentContext<Self>) {
        if self.deleting || self.transferring || self.view == Place::RecycleBin {
            return;
        }
        let (paths, cut) = match clipboard::get_files() {
            Ok(Some(files)) => files,
            Ok(None) => return,
            Err(error) => {
                self.has_error = true;
                self.status = format!("{}: {error}", tr("Clipboard failed"));
                return;
            }
        };
        if self.acts_inside() {
            self.edit_archive(self.change_here(Change::Add { sources: paths, recycle: cut }), context);
            return;
        }
        self.begin_transfer(paths, cut, self.path.clone(), tr("Pasting…"), context);
    }

    fn begin_transfer(
        &mut self,
        paths: Vec<PathBuf>,
        cut: bool,
        destination: PathBuf,
        label: &str,
        context: &ComponentContext<Self>,
    ) {
        let undo = undo_for_transfer(&paths, &destination, cut);
        self.transferring = true;
        self.has_error = false;
        self.status = label.to_owned();
        let _task = context.spawn_background(move |_| {
            let result = shell::transfer(&paths, &destination, cut);
            let undo = if matches!(result, Ok(true)) { undo } else { undo.and_then(Undo::arrived) };
            Message::TransferComplete(cut, result, undo)
        });
    }

    fn record(&mut self, undo: Undo) {
        self.undo.push(undo);
        self.redo.clear();
    }

    fn step_history(&mut self, redo: bool, context: &ComponentContext<Self>) {
        if self.deleting || self.transferring {
            return;
        }
        let history = if redo { &mut self.redo } else { &mut self.undo };
        let Some(action) = history.pop() else {
            self.status = tr(if redo { "Nothing to redo" } else { "Nothing to undo" }).to_owned();
            self.has_error = false;
            return;
        };
        self.redoing = redo;
        self.pending_inverse = action.inverse();
        self.transferring = true;
        self.has_error = false;
        self.status = tr(if redo { "Redoing…" } else { "Undoing…" }).to_owned();
        let _task = context.spawn_background(move |_| Message::UndoComplete(action.run()));
    }

    // Sits inside the filter box; its own Border carries the hover because a Button's template padding clips a small icon.
    fn subfolders_toggle(&self, context: &ViewContext<Self>) -> View {
        let theme = self.theme.as_ref();
        let fill = if self.recursive || self.hovered_subfolders { theme.and_then(Theme::selection) } else { theme.map(Theme::surface) };
        Border::new()
            .horizontal_alignment(HorizontalAlignment::Right)
            .vertical_alignment(VerticalAlignment::Center)
            .automation_name(tr("Subfolders"))
            .width(TOGGLE_SIZE)
            .height(TOGGLE_SIZE)
            .margin(Thickness::new(0.0, 0.0, TOGGLE_INSET, 0.0))
            .corner_radius(radius(CARD_RADIUS))
            .background_optional(fill)
            .on_pointer_entered(context.callback(|_: PointerEventInfo| Message::SubfoldersHover(true)))
            .on_pointer_exited(context.callback(|_: PointerEventInfo| Message::SubfoldersHover(false)))
            .on_pointer_pressed(context.callback(|_: PointerEventInfo| Message::ToggleRecursive))
            .content(Border::new().horizontal_alignment(HorizontalAlignment::Center).vertical_alignment(VerticalAlignment::Center).content(icon(icons::Icon::FolderOpen, ICON_SIZE_SMALL, theme)))
            .tooltip(tr(if self.recursive { "Subfolders included: click to search only this folder" } else { "Click to include subfolders in the list and the filter" }))
    }

    fn command_bar(&self, context: &ViewContext<Self>) -> View {
        let theme = self.theme.as_ref();
        let commands = self.commands();
        let find = |label: &str| {
            let label = tr_dynamic(label);
            commands.iter().find(|command| command.label == label)
        };
        let anchored = |kind: MenuKind, label: &str, content: View, tooltip: Option<String>| -> View {
            let button = Button::new().style(ButtonStyle::Subtle).automation_name(label).on_click(context.message(Message::OpenDropdown(kind))).content(content);
            Border::new()
                .on_pointer_entered(context.callback(|info: PointerEventInfo| Message::BarAnchor(info.window_x - info.x, info.window_y - info.y)))
                .content(match tooltip {
                    Some(hint) => button.tooltip(hint),
                    None => button,
                })
        };
        let dropdown = |glyph: icons::Icon, label: &str, kind: MenuKind| -> View {
            anchored(
                kind,
                label,
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(ROW_GAP)
                    .vertical_alignment(VerticalAlignment::Center)
                    .children((icon(glyph, ICON_SIZE, theme), text(label, theme.map(Theme::foreground)), icon(icons::Icon::CaretDown, ICON_SIZE_SMALL, theme))),
                None,
            )
        };
        let tool = |label: &str| -> Option<View> {
            let command = find(label)?;
            let hint = match shortcut_of(label) {
                Some(keys) => format!("{} ({keys})", command.label),
                None => command.label.clone(),
            };
            Some(
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name(command.label.clone())
                    .is_enabled(command.enabled)
                    .on_click(context.message(Message::Command(command.label.clone())))
                    .content(icon_state(command.icon?, ICON_SIZE, theme, command.enabled))
                    .tooltip(hint),
            )
        };
        let separator = || Border::new().width(DIVIDER).height(BAR_DIVIDER_HEIGHT).margin(Thickness::new(ROW_GAP, 0.0, ROW_GAP, 0.0)).background_optional(theme.map(Theme::muted)).into();
        let labelled = |label: &str, shown: &'static str, glyph: icons::Icon| -> Option<View> {
            let command = find(label)?;
            Some(
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name(command.label.clone())
                    .is_enabled(command.enabled)
                    .on_click(context.message(Message::Command(command.label.clone())))
                    .content(
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(ROW_GAP)
                            .children((icon_state(glyph, ICON_SIZE, theme, command.enabled), text(tr(shown), theme.map(if command.enabled { Theme::foreground } else { Theme::muted })))),
                    ),
            )
        };
        let narrow = self.window_width < NARROW_BAR_BELOW;
        let in_bin = self.view == Place::RecycleBin;
        let mut left: Vec<(&str, View)> = Vec::new();
        let bin_tool = |label: &'static str, shown: &'static str, glyph: icons::Icon| labelled(label, shown, glyph).map(|view| (label, view));
        if in_bin {
            if self.selected.is_empty() {
                left.extend(bin_tool("Restore all", "Restore all", icons::Icon::ArrowCounterClockwise));
            } else {
                left.extend(bin_tool("Restore", "Restore", icons::Icon::ArrowCounterClockwise));
                left.extend(bin_tool("Delete permanently", "Delete", icons::Icon::X));
            }
            left.extend(bin_tool("Empty Recycle Bin", "Empty|bin", icons::Icon::Trash));
        } else {
            left.extend([("New", dropdown(icons::Icon::Plus, tr("New"), MenuKind::New)), ("New rule", separator())]);
            // nothing goes from inside an archive to the Recycle Bin
            let shown = |label: &'static str| if label == RECYCLE && self.acts_inside() { "Delete permanently" } else { label };
            left.extend(TOOL_LABELS.into_iter().filter(|label| !(narrow && NARROW_HIDDEN.contains(label))).map(shown).filter_map(|label| Some((label, tool(label)?))));
        }
        left.push(("Sort rule", separator()));
        left.push(("Sort", dropdown(icons::Icon::SortAscending, tr("Sort"), MenuKind::Sort)));
        let more = (!in_bin).then(|| ("More", anchored(MenuKind::More, tr("More"), icon(icons::Icon::DotsThree, ICON_SIZE, theme), Some(tr("More").to_owned()))));
        let details = Border::new()
            .corner_radius(radius(CARD_RADIUS))
            .background_optional(if self.hide_pane { None } else { theme.and_then(Theme::selection) })
            .content(
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name(tr("Details"))
                    .on_click(context.message(Message::TogglePane))
                    .content(if narrow {
                        icon(icons::Icon::SidebarSimple, ICON_SIZE, theme)
                    } else {
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(ROW_GAP)
                            .children((icon(icons::Icon::SidebarSimple, ICON_SIZE, theme), text(tr("Details"), theme.map(Theme::foreground))))
                    })
                    .tooltip(tr("Preview pane")),
            );
        // its own column, so a narrow window clips the tools and never the overflow menu
        let right = StackPanel::new()
            .grid_column(1)
            .orientation(Orientation::Horizontal)
            .keyed_children(more.into_iter().chain(Some(("Details", details))).map(|(key, view)| KeyedView::new(key, view)).collect::<Vec<_>>());
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                StackPanel::new()
                    .grid_column(0)
                    .orientation(Orientation::Horizontal)
                    .vertical_alignment(VerticalAlignment::Center)
                    .keyed_children(left.into_iter().map(|(key, view)| KeyedView::new(key, view)).collect::<Vec<_>>()),
                right,
            ))
    }

    // Runs ahead of every message, so tabs and pins are picked up on the one that follows their change.
    fn sync_shell(&mut self, context: &ComponentContext<Self>) {
        if self.shell_views.is_none() && self.shell_attempts < SHELL_ATTEMPTS {
            self.shell_attempts += 1;
            let sender = context.sender();
            self.shell_views = shell_windows::Registry::new(std::rc::Rc::new(move |folder, item, replace| {
                let _ = sender.send(Message::RevealItem(folder, item, replace));
            }));
        }
        // a restarted COM server leaves the proxy dead: the next message builds a new one
        if self.shell_views.as_mut().is_some_and(|views| !views.sync(&self.tabs)) {
            self.shell_views = None;
        }
        if self.pins_checked != self.pinned {
            self.pins_checked = self.pinned.clone();
            let pins = self.pinned.clone();
            // off the UI thread: a shortcut can point at a stalled drive
            let _task = context.spawn_background(move |_| {
                Message::PinLinks(pins.into_iter().filter(|pin| shell::is_link(pin)).filter_map(|pin| shell::folder_link(&pin).ok().flatten().map(|folder| (pin, folder))).collect())
            });
        }
    }

    fn show_revealed(&mut self, context: &ComponentContext<Self>) {
        let wanted = std::mem::take(&mut self.revealing);
        let visible = self.visible_entries();
        let found: Vec<usize> = (0..visible.len()).filter(|index| wanted.contains(&visible[*index].path)).collect();
        let Some(first) = found.first().copied() else { return };
        self.focus_entry(&visible, first, false, context);
        self.selected = found.iter().map(|index| visible[*index].path.clone()).collect();
        self.refresh_status();
    }

    fn pin_points_at(&self, pin: &Path, folder: &Path) -> bool {
        pin == folder || self.pin_links.get(pin).is_some_and(|target| target == folder)
    }

    fn pin_label(&self, path: &Path) -> String {
        let name = if self.pin_links.contains_key(path) { path.file_stem() } else { path.file_name() };
        name.map_or_else(|| path.to_string_lossy().into_owned(), |name| name.to_string_lossy().into_owned())
    }

    fn pane_hidden(&self) -> bool {
        self.hide_pane || self.window_width < AUTO_HIDE_PANE_BELOW
    }

    // Where a drop on the sidebar row `name` lands: inside a folder row's middle, otherwise as a pin at the nearer edge.
    fn sidebar_drop(&self, name: &str, fraction: f64) -> SidebarDrop {
        let edge = !(DROP_EDGE..=1.0 - DROP_EDGE).contains(&fraction);
        if let Some(index) = self.pinned.iter().position(|path| self.pin_label(path) == name) {
            let folder = self.pin_links.get(&self.pinned[index]).unwrap_or(&self.pinned[index]);
            return if edge || !(self.pin_links.contains_key(&self.pinned[index]) || folder.is_dir()) { SidebarDrop::Pin(index + usize::from(fraction >= 0.5)) } else { SidebarDrop::Into(folder.clone()) };
        }
        let folder = self.places.iter().find(|(label, _)| label == name).map(|(_, path)| path)
            .or_else(|| self.drives.iter().find(|drive| drive.label == name).map(|drive| &drive.path));
        match folder {
            Some(path) if !edge => SidebarDrop::Into(path.clone()),
            _ => SidebarDrop::Pin(if fraction < 0.5 && self.pinned.is_empty() { 0 } else { self.pinned.len() }),
        }
    }

    fn chrome_width(&self) -> f64 {
        self.sidebar_width + SPLITTER_WIDTH + SCROLL_ALLOWANCE + 2.0 * WINDOW_MARGIN + 2.0 * CARD_PADDING
    }

    // Only the tile layouts show thumbnails. Rendering is sequential in a worker, a few at a time, so the list fills in as it goes.
    // shortcut: only the first THUMB_LIMIT entries of a folder get one, until thumbnails are requested for the visible rows only.
    fn request_thumbs(&mut self, context: &ComponentContext<Self>) {
        if self.acts_inside() {
            return;
        }
        let previews = matches!(self.layout, Layout::Tiles | Layout::Grid);
        let jobs: Vec<thumbs::Job> = self
            .entries
            .iter()
            .filter(|entry| !entry.is_directory && thumbs::wanted(&entry.path) && (previews || thumbs::has_own_icon(&entry.path)) && !self.thumbs.contains_key(&entry.path))
            .take(THUMB_LIMIT)
            .map(|entry| (entry.path.clone(), entry.modified, entry.size))
            .collect();
        self.render_thumbs(self.load_generation, jobs, context);
    }

    fn render_thumbs(&self, generation: u64, mut jobs: Vec<thumbs::Job>, context: &ComponentContext<Self>) {
        if jobs.is_empty() {
            return;
        }
        let rest = jobs.split_off(jobs.len().min(THUMB_BATCH));
        let _task = context.spawn_background(move |_| {
            let ready = jobs.iter().filter_map(|job| Some((job.0.clone(), thumbs::ensure(job)?))).collect();
            Message::Thumbs(generation, ready, rest)
        });
    }

    fn apply_sort(&mut self) {
        sort_entries(&mut self.entries, self.sort, self.descending);
    }

    #[cfg(windows)]
    fn watch_theme_handle(&self, handle: usize, context: &ComponentContext<Self>) {
        let _task = context.spawn_background(move |cancel| {
            Message::ThemeChanged(Theme::wait_for_change(handle, cancel))
        });
    }

    fn save_settings(&mut self) {
        self.store(|_| {});
    }

    // Pins, favorites, tags and the copy engine belong to every window: only `edit` touches them, on top of what is on disk.
    fn store(&mut self, edit: impl FnOnce(&mut settings::Settings)) {
        let saved = settings::change(|saved| {
            saved.show_hidden = self.show_hidden;
            saved.hide_extensions = self.hide_extensions;
            saved.sort = self.sort.name().to_owned();
            saved.descending = self.descending;
            saved.language = self.language.to_owned();
            saved.layout = self.layout.name().to_owned();
            saved.group = self.group.name().to_owned();
            saved.hide_pane = self.hide_pane;
            saved.places_list = self.places_list;
            saved.sidebar_width = self.sidebar_width;
            saved.terminal = self.terminal.clone();
            saved.size_width = self.columns.size;
            saved.modified_width = self.columns.modified;
            edit(saved);
        });
        match saved {
            Ok(saved) => {
                self.pinned = saved.pinned;
                self.favorites = saved.favorites;
                self.tags = saved.tags;
                self.fast_copy = saved.fast_copy;
                self.extract_on_open = saved.extract_on_open;
            }
            Err(error) => {
                log(&format!("settings: {:?}", error.kind()));
                self.status = tr("Settings could not be saved").to_owned();
                self.has_error = true;
            }
        }
    }

    // The active key shows its direction; the label stays a static key so it can be translated.
    fn sort_label(&self, key: SortKey, label: &'static str) -> &'static str {
        match (self.sort == key, self.descending, label) {
            (true, false, "Sort by name") => "Sort by name ▲",
            (true, true, "Sort by name") => "Sort by name ▼",
            (true, false, "Sort by size") => "Sort by size ▲",
            (true, true, "Sort by size") => "Sort by size ▼",
            (true, false, "Sort by date") => "Sort by date ▲",
            (true, true, "Sort by date") => "Sort by date ▼",
            _ => label,
        }
    }

    fn fit_list_width(&mut self) {
        let pane = if self.pane_hidden() { 0.0 } else { PANE_WIDTH };
        self.list_width = (self.window_width - self.chrome_width() - pane).max(MIN_LIST_WIDTH);
    }

    fn visible_entries(&self) -> Vec<std::sync::Arc<Entry>> {
        let needle = self.filter.to_lowercase();
        let visible = self.entries.iter().filter(|entry| self.matches(entry, &needle)).cloned().collect();
        group::arrange(visible, self.group, std::time::SystemTime::now())
    }

    fn matches(&self, entry: &Entry, needle: &str) -> bool {
        let found = match needle.strip_prefix("tag:") {
            Some(tag) => self
                .tags
                .get(&entry.path)
                .is_some_and(|tags| tags.iter().any(|candidate| candidate.to_lowercase().contains(tag.trim()))),
            None => entry.name.to_lowercase().contains(needle),
        };
        (self.show_hidden || !entry.hidden) && found
    }

    fn show_open(&mut self, path: &Path, opened: Result<(), String>) {
        if let Err(error) = opened {
            self.status = format!("{}: {error}", path.display());
            self.has_error = true;
        } else {
            self.has_error = false;
            self.refresh_status();
        }
    }

    fn refresh_status(&mut self) {
        if !self.has_error {
            let needle = self.filter.to_lowercase();
            let shown = self
                .entries
                .iter()
                .filter(|entry| self.matches(entry, &needle))
                .count();
            let hidden = if needle.is_empty() && !self.show_hidden { self.entries.iter().filter(|entry| entry.hidden).count() } else { 0 };
            self.status = if hidden > 0 && shown + hidden == self.entries.len() {
                format!("{shown} {} · {hidden} {} · {} {}", count_word(shown, "item", "items"), count_word(hidden, "hidden|one", "hidden"), self.selected.len(), count_word(self.selected.len(), "selected|one", "selected"))
            } else if shown == self.entries.len() {
                format!("{shown} {} · {} {}", count_word(shown, "item", "items"), self.selected.len(), count_word(self.selected.len(), "selected|one", "selected"))
            } else {
                format!(
                    "{shown} {} {} {} · {} {}",
                    tr("of"),
                    self.entries.len(),
                    tr("items"),
                    self.selected.len(),
                    count_word(self.selected.len(), "selected|one", "selected")
                )
            };
            if self.searching {
                self.status.push_str(&format!(" · {}", tr("Searching…")));
            } else if self.recursive && self.entries.len() >= directory::SEARCH_LIMIT {
                self.status.push_str(&format!(" · {} {}", tr("limited to the first"), directory::SEARCH_LIMIT));
            } else if self.view == Place::Search && !self.search_note.is_empty() {
                self.status.push_str(&format!(" · {}", tr(self.search_note)));
            }
            self.details.clear();
            self.preview.clear();
            self.preview_image = None;
            if let [path] = self.selected.iter().collect::<Vec<_>>()[..]
                && let Some(entry) = self.entries.iter().find(|entry| &entry.path == path)
            {
                self.details = directory::properties(entry);
                if let Some(tags) = self.tags.get(&entry.path) {
                    self.details.push_str(&format!("
{}: {}", tr("Tags"), tags.join(", ")));
                }
                let copy = self.preview_copy(entry);
                if let Some(shown) = &copy {
                    self.preview = if directory::is_pdf(shown) || directory::is_image(shown) { String::new() } else { directory::preview(shown).unwrap_or_default() };
                    self.preview_image = if directory::is_image(shown) {
                        Some(shown.path.clone())
                    } else {
                        directory::is_pdf(shown).then(|| self.pdf_page(&entry.path, &shown.path)).flatten()
                    };
                }
                // the pane already shows the item's details; the status only repeats them when the pane is hidden
                if self.pane_hidden() {
                    let kind = tr(if entry.is_directory { "Folder" } else { "File" });
                    self.status.push_str(&format!(
                        " · {kind} “{}” {} {}",
                        entry.name,
                        directory::format_size(entry),
                        directory::format_modified(entry)
                    ));
                }
            }
        }
    }

    fn navigate(&mut self, path: PathBuf, context: &ComponentContext<Self>) {
        if path != self.path {
            self.back.push(self.path.clone());
            self.forward.clear();
        }
        self.load_path(path, context);
    }

    fn load_path(&mut self, path: PathBuf, context: &ComponentContext<Self>) {
        self.asking = None;
        self.leave_slow_opening(&path);
        self.path = path.clone();
        self.tabs[self.active_tab] = path.clone();
        self.notice = None;
        self.recursive = false;
        self.address = path.to_string_lossy().into_owned();
        self.new_folder_name.clear();
        self.selected.clear();
        self.entries.clear();
        self.git_branch = None;
        self.status = tr("Loading folder…").to_owned();
        self.loaded = false;
        self.view = Place::Folder;
        self.has_error = false;
        self.queue_load(path, context);
    }

    fn wait_for_batch(&self, generation: u64, path: PathBuf, walk: std::sync::Arc<directory::Walk>, context: &ComponentContext<Self>) {
        let _task = context.spawn_background(move |_| Message::Searched(generation, path, walk.next_batch()));
    }

    fn queue_load(&mut self, path: PathBuf, context: &ComponentContext<Self>) {
        // a late reload must not fill another view, least of all the bin, with a folder's real files
        if !matches!(self.view, Place::Folder | Place::Search) {
            let failure = self.has_error.then(|| self.status.clone());
            self.update(Message::OpenView(self.view), context);
            if let Some(failure) = failure {
                (self.status, self.has_error) = (failure, true);
            }
            return;
        }
        self.load_generation += 1;
        let generation = self.load_generation;
        let requested_path = path.clone();
        let path_for_git = path.clone();
        if let Some(previous) = self.walk.take() {
            previous.cancel();
        }
        self.searching = self.recursive;
        let token = directory::next_watch_token();
        if self.recursive {
            let walk = directory::Walk::start(path);
            self.walk = Some(walk.clone());
            self.wait_for_batch(generation, requested_path, walk, context);
        } else {
            let watched = path.clone();
            let _watch = context.spawn_background(move |_| {
                // inside an archive, what can change is the archive
                let folder = inside::locate(&watched).and_then(|(file, _)| file.parent().map(Path::to_path_buf)).unwrap_or_else(|| watched.clone());
                let changed = directory::wait_for_change(&folder, token);
                Message::DirChanged(watched, changed)
            });
            let (known, passwords, page) = self.for_listing(&path);
            let _task = context.spawn_background(move |_| {
                let result = inside::list(&path, &known, || archive_view::with_saved(passwords), page);
                Message::Loaded(generation, requested_path, result)
            });
        }
        let branch_path = path_for_git;
        let _branch = context.spawn_background(move |_| {
            let branch = shell::git(&["branch", "--show-current"], &branch_path).ok();
            Message::GitBranch(branch_path, branch)
        });
    }

    fn delete_selected(&mut self, permanent: bool, context: &ComponentContext<Self>) {
        if self.deleting || self.transferring || self.selected.is_empty() {
            return;
        }
        if self.view == Place::RecycleBin {
            // nothing is recycled twice, so both delete keys ask and then erase
            let items: HashSet<PathBuf> = self.selected.iter().filter(|path| self.bin_origins.contains_key(*path)).cloned().collect();
            if !items.is_empty() {
                self.ask_before_erasing(Erase::Items(items), context);
            }
            return;
        }
        if self.acts_inside() {
            // an archive has no Recycle Bin, so both delete keys ask
            let paths = self.selected.iter().map(|path| self.inside_path(path)).collect();
            if let Some(edit) = self.change_here(Change::Remove(paths)) {
                self.ask_before_erasing(Erase::Inside(Box::new(edit)), context);
            }
            return;
        }
        let paths: Vec<_> = self.selected.iter().cloned().collect();
        let parent = self.path.clone();
        self.deleting = true;
        self.status = tr(if permanent { "Deleting permanently…" } else { "Deleting to Recycle Bin…" }).to_owned();
        self.has_error = false;
        let _task = context.spawn_background(move |_| {
            let result = shell::delete(&paths, permanent);
            Message::DeleteComplete(parent, result)
        });
    }

    fn ask_before_erasing(&mut self, erase: Erase, context: &ComponentContext<Self>) {
        self.asking = Some(erase);
        let _task = context.spawn_background(|_| {
            std::thread::sleep(std::time::Duration::from_millis(DIALOG_FOCUS_DELAY_MS));
            Message::FocusPurge
        });
    }

    fn shown_name(&self, path: &Path) -> String {
        self.entries.iter().find(|entry| entry.path == path).map_or_else(|| file_label(path).unwrap_or_default(), |entry| entry.name.clone())
    }

    // Puts Recycle Bin items back where they were, or into `folder` under their original names.
    fn restore_items(&mut self, items: Vec<PathBuf>, folder: Option<PathBuf>, context: &ComponentContext<Self>) {
        if self.deleting || self.transferring {
            return;
        }
        // shortcut: a rename cannot cross drives, so restoring into a folder of another drive reports the system error.
        let failures: Vec<String> = items
            .iter()
            .filter_map(|data| {
                let original = self.bin_origins.get(data)?;
                let target = folder.as_ref().zip(original.file_name()).map_or_else(|| original.clone(), |(folder, name)| folder.join(name));
                directory::restore(data, &target).err()
            })
            .collect();
        self.update(Message::OpenView(Place::RecycleBin), context);
        self.has_error = !failures.is_empty();
        self.status = if failures.is_empty() { tr("Restored").to_owned() } else { failures.join(" · ") };
    }

    fn erase_dialog(&self, erase: &Erase, context: &ViewContext<Self>) -> View {
        let theme = self.theme.as_ref();
        let (heading, target, confirm, confirm_name) = match erase {
            Erase::Items(items) => {
                let target = match items.iter().next() {
                    Some(path) if items.len() == 1 => self.shown_name(path),
                    _ => format!("{} {}", items.len(), tr("items")),
                };
                ("Delete permanently?", target, "Delete permanently", "Confirm permanent delete")
            }
            Erase::Inside(edit) => {
                let target = match &edit.change {
                    Change::Remove(paths) if paths.len() != 1 => format!("{} {}", paths.len(), tr("items")),
                    Change::Remove(paths) => file_label(&paths[0]).unwrap_or_default(),
                    _ => String::new(),
                };
                ("Delete permanently?", target, "Delete permanently", "Confirm permanent delete")
            }
            Erase::Everything => ("Empty the Recycle Bin?", tr("Every item on all drives will be erased").to_owned(), "Empty|bin", "Confirm emptying"),
        };
        let backdrop = Border::new().opacity(DIALOG_DIM).background_optional(theme.map(Theme::background)).on_pointer_pressed(context.callback(|_: PointerEventInfo| Message::CancelPurge));
        let buttons = StackPanel::new().orientation(Orientation::Horizontal).spacing(ROW_GAP).horizontal_alignment(HorizontalAlignment::Right).children((
            Button::new().element_ref(&self.cancel_ref).automation_name(tr("Cancel")).on_click(context.message(Message::CancelPurge)).content(text(tr("Cancel"), theme.map(Theme::foreground))),
            Button::new().style(ButtonStyle::Accent).automation_name(tr(confirm_name)).on_click(context.message(Message::ConfirmPurge)).content(text(tr(confirm), None)),
        ));
        let card = Border::new()
            .width(DIALOG_WIDTH)
            .horizontal_alignment(HorizontalAlignment::Center)
            .vertical_alignment(VerticalAlignment::Center)
            .padding(Thickness::new(DIALOG_PADDING, DIALOG_PADDING, DIALOG_PADDING, DIALOG_PADDING))
            .corner_radius(radius(MENU_RADIUS))
            .border_thickness(Thickness::new(DIVIDER, DIVIDER, DIVIDER, DIVIDER))
            .border_brush_optional(theme.map(Theme::muted))
            .background_optional(theme.map(Theme::surface))
            .content(StackPanel::new().spacing(DIALOG_GAP).children((
                title(tr(heading), theme.map(Theme::foreground)),
                wrapped_text(&format!("{target}\n{}", tr("This cannot be undone.")), theme.map(Theme::foreground), DIALOG_LINES),
                buttons,
            )));
        Grid::new().children((backdrop, card))
    }

    fn delete_complete(
        &mut self,
        parent: PathBuf,
        result: Result<bool, String>,
        context: &ComponentContext<Self>,
    ) {
        self.deleting = false;
        if parent != self.path {
            self.refresh_status();
            return;
        }
        match result {
            Ok(true) => {
                self.selected.clear();
                self.entries.clear();
                self.status = tr("Loading folder…").to_owned();
                self.has_error = false;
                self.queue_load(parent, context);
            }
            Ok(false) => {
                self.selected.clear();
                self.entries.clear();
                self.status = tr("Loading folder…").to_owned();
                self.has_error = false;
                self.queue_load(parent, context);
            }
            Err(error) => {
                self.selected.clear();
                self.entries.clear();
                self.status = format!("{}: {error}", tr("Delete failed"));
                self.has_error = true;
                self.queue_load(parent, context);
            }
        }
    }

    fn transfer_selected(&mut self, move_items: bool, context: &ComponentContext<Self>) {
        if self.deleting || self.transferring || self.selected.is_empty() {
            return;
        }
        let destination = self.transfer_destination.trim();
        if destination.is_empty() {
            self.status = tr("Enter a destination folder path").to_owned();
            self.has_error = true;
            return;
        }

        let paths: Vec<_> = self.selected.iter().cloned().collect();
        let destination = PathBuf::from(destination);
        let label = tr(if move_items { "Moving selected items…" } else { "Copying selected items…" });
        self.begin_transfer(paths, move_items, destination, label, context);
    }

    fn transfer_complete(
        &mut self,
        move_items: bool,
        result: Result<bool, String>,
        undo: Option<Undo>,
        context: &ComponentContext<Self>,
    ) {
        self.transferring = false;
        if move_items {
            self.selected.clear();
            self.clipboard.clear();
            clipboard::clear();
        }
        self.entries.clear();
        if let Some(undo) = undo {
            self.follow_moved(&undo);
            self.record(undo);
        }
        match result {
            Ok(true) => {
                self.status = if move_items {
                    tr("Move completed").to_owned()
                } else {
                    tr("Copy completed").to_owned()
                };
                self.has_error = false;
            }
            Ok(false) => {
                self.status = tr("Operation canceled; some items may have transferred").to_owned();
                self.has_error = true;
            }
            Err(error) => {
                self.status = format!("{}: {error}", tr("File operation failed"));
                self.has_error = true;
            }
        }
        self.queue_load(self.path.clone(), context);
    }

    fn follow_moved(&mut self, undo: &Undo) {
        let pairs = undo.moved();
        if self.tags.keys().chain(&self.pinned).chain(&self.favorites).any(|path| rebase(path, &pairs).is_some()) {
            self.store(|saved| follow(saved, &pairs));
        }
    }

    fn rename_complete(
        &mut self,
        parent: PathBuf,
        name: String,
        result: Result<Vec<(PathBuf, PathBuf)>, String>,
        context: &ComponentContext<Self>,
    ) {
        if let Ok(moved) = &result {
            let undo = Undo::Rename(moved.clone());
            self.follow_moved(&undo);
            self.record(undo);
        }
        if parent != self.path {
            return;
        }
        match result {
            Ok(_) => {
                self.selected.clear();
                self.new_folder_name.clear();
                self.entries.clear();
                self.status = tr("Loading folder…").to_owned();
                self.has_error = false;
                self.queue_load(parent, context);
            }
            Err(error) => {
                self.new_folder_name = name;
                self.status = format!("{}: {error}", tr("Rename failed"));
                self.has_error = true;
            }
        }
    }

    fn folder_created(
        &mut self,
        parent: PathBuf,
        name: String,
        result: Result<(), String>,
        context: &ComponentContext<Self>,
    ) {
        if result.is_ok() {
            self.record(Undo::RemoveDir(parent.join(&name)));
        }
        if parent != self.path {
            return;
        }
        match result {
            Ok(()) => {
                self.entries.clear();
                self.selected.clear();
                self.status = tr("Loading folder…").to_owned();
                self.has_error = false;
                self.queue_load(parent, context);
            }
            Err(error) => {
                self.status = format!("{name}: {error}");
                self.new_folder_name = name;
                self.has_error = true;
            }
        }
    }

    fn rename_selected(&mut self, context: &ComponentContext<Self>) {
        if self.deleting || self.transferring {
            return;
        }
        if self.selected.len() > 1 {
            self.rename_many(context);
            return;
        }
        let Some(source) = self
            .selected
            .iter()
            .next()
            .cloned()
        else {
            self.status = tr("Select one item to rename").to_owned();
            self.has_error = true;
            return;
        };
        let name = self.new_folder_name.trim();
        if !is_single_name(name) {
            self.status = tr("Enter a single item name").to_owned();
            self.has_error = true;
            return;
        }
        let Some(parent) = source.parent().map(Path::to_path_buf) else {
            self.status = tr("Cannot rename this item").to_owned();
            self.has_error = true;
            return;
        };
        let target = parent.join(name);
        if target == source {
            self.new_folder_name.clear();
            self.refresh_status();
            return;
        }

        if self.acts_inside() {
            let pair = (self.inside_path(&source), self.inside_path(&target));
            self.new_folder_name.clear();
            self.edit_archive(self.change_here(Change::Rename(vec![pair])), context);
            return;
        }

        let name = name.to_owned();
        self.status = tr("Renaming…").to_owned();
        self.has_error = false;
        let _task = context.spawn_background(move |_| {
            let result = shell::rename(&source, &target).map(|()| vec![(target, source)]);
            Message::RenameComplete(parent, name, result)
        });
    }

    // Explorer style: "name (1).ext", "name (2).ext"… in list order; each item stays in its own folder.
    fn rename_many(&mut self, context: &ComponentContext<Self>) {
        let stem = self.new_folder_name.trim().to_owned();
        if !is_single_name(&stem) {
            self.status = tr("Enter a single item name").to_owned();
            self.has_error = true;
            return;
        }
        let parent = self.path.clone();
        let visible = self.visible_entries();
        let chosen = visible.iter().filter(|entry| self.selected.contains(&entry.path)).map(|entry| (entry.path.as_path(), entry.is_directory));
        let pairs = numbered_names(chosen, &stem);
        if self.acts_inside() {
            let pairs = pairs.iter().map(|(from, to)| (self.inside_path(from), self.inside_path(to))).collect();
            self.new_folder_name.clear();
            self.edit_archive(self.change_here(Change::Rename(pairs)), context);
            return;
        }
        let sources: std::collections::HashSet<_> = pairs.iter().map(|(from, _)| from.as_os_str().to_ascii_lowercase()).collect();
        if let Some((_, taken)) = pairs.iter().find(|(_, to)| !sources.contains(&to.as_os_str().to_ascii_lowercase()) && to.exists()) {
            self.status = format!("{}: {}", tr("Cannot rename this item"), taken.display());
            self.has_error = true;
            return;
        }
        self.status = tr("Renaming…").to_owned();
        self.has_error = false;
        let _task = context.spawn_background(move |_| {
            let result = rename_all(&pairs).map(|()| pairs.into_iter().map(|(from, to)| (to, from)).collect());
            Message::RenameComplete(parent, stem, result)
        });
    }

    fn create_folder(&mut self, context: &ComponentContext<Self>) {
        if self.deleting || self.transferring {
            return;
        }
        let name = self.new_folder_name.trim();
        if !is_single_name(name) {
            self.status = tr("Enter a single folder name").to_owned();
            self.has_error = true;
            return;
        }

        let name = name.to_owned();
        let parent = self.path.clone();
        let folder = parent.join(&name);
        self.new_folder_name.clear();
        if self.acts_inside() {
            let folder = self.inside_path(&folder);
            self.edit_archive(self.change_here(Change::Folder(folder)), context);
            return;
        }
        self.status = tr("Creating folder…").to_owned();
        self.has_error = false;
        let _task = context.spawn_background(move |_| {
            let result = shell::create_item(&folder, true);
            Message::FolderCreated(parent, name, result)
        });
    }
}


fn display_name(entry: &Entry, hide_extensions: bool) -> String {
    let name = if hide_extensions && !entry.is_directory {
        Path::new(&entry.name).with_extension("").to_string_lossy().into_owned()
    } else {
        entry.name.clone()
    };
    // the row is cut at its end, and what tells one match from the next is the name, not the folder
    match name.rsplit_once('\\') {
        Some((folder, leaf)) => format!("{leaf}  ·  {folder}"),
        None => name,
    }
}

// Folders first in both directions. Each key is built once: a whole drive can be half a million rows on the UI thread.
fn sort_entries(entries: &mut [std::sync::Arc<Entry>], key: SortKey, descending: bool) {
    match key {
        SortKey::Name => entries.sort_by_cached_key(|entry| (!entry.is_directory, name_key(entry))),
        SortKey::Size => entries.sort_by_key(|entry| (!entry.is_directory, entry.size)),
        SortKey::Modified => entries.sort_by_key(|entry| (!entry.is_directory, entry.modified)),
    }
    if descending {
        let (folders, files) = entries.split_at_mut(entries.partition_point(|entry| entry.is_directory));
        folders.reverse();
        files.reverse();
    }
}

// By what the row shows first; the folder only decides between equal names.
fn name_key(entry: &Entry) -> (String, String) {
    let name = entry.name.to_lowercase();
    match name.rsplit_once('\\') {
        Some((folder, leaf)) => (leaf.to_owned(), folder.to_owned()),
        None => (name, String::new()),
    }
}

fn select_box(entry: &Entry, is_selected: bool, shown: bool, sender: &LocalSender<Message>, busy: bool) -> CheckBox {
    let selected_path = entry.path.clone();
    CheckBox::new()
        .automation_name(format!("{} {}", tr("Select"), entry.name))
        .min_width(0.0)
        .width(CHECK_WIDTH)
        .opacity(if shown || is_selected { 1.0 } else { 0.0 })
        .is_enabled(!busy)
        .is_checked(is_selected)
        .on_is_checked_changed(
            sender.callback(move |checked| Message::Selection(selected_path.clone(), checked)),
        )
}

fn open_button(entry: &Entry, sender: &LocalSender<Message>, column: i32, align: HorizontalAlignment, name: String, stretch: bool, content: impl Into<View>) -> View {
    let action = Message::RowClick(entry.path.clone());
    let button = Button::new()
        .grid_column(column)
        .horizontal_content_alignment(align);
    let button = if stretch { button.horizontal_alignment(HorizontalAlignment::Stretch) } else { button };
    button
        .style(ButtonStyle::Subtle)
        .automation_name(name)
        .automation_id(keys::ROW_ID)
        .on_click(sender.message(action))
        .content(content)
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    Folder,
    Favorites,
    Recent,
    ThisPc,
    RecycleBin,
    Search,
}

impl Place {
    fn title(self) -> &'static str {
        match self {
            Place::Folder => "",
            Place::Favorites => "Favorites",
            Place::Recent => "Recent",
            Place::ThisPc => "This PC",
            Place::RecycleBin => "Recycle Bin",
            Place::Search => "Search results",
        }
    }
}

const RECENT_LIMIT: usize = 200;
const THUMB_LIMIT: usize = 400;
const THUMB_BATCH: usize = 6;

// What the open confirmation would erase for good.
enum Erase {
    Items(HashSet<PathBuf>),
    /// Something inside an archive.
    Inside(Box<Edit>),
    Everything,
}

enum SidebarDrop {
    Into(PathBuf),
    Pin(usize),
}

fn file_label(path: &Path) -> Option<String> {
    path.file_name().map(|name| name.to_string_lossy().into_owned())
}

fn selection_background(is_selected: bool, theme: Option<&Theme>) -> Option<Brush> {
    if is_selected { theme.and_then(Theme::selection) } else { None }
}

fn row(
    entry: &Entry,
    is_selected: bool,
    hovered: bool,
    theme: Option<&Theme>,
    sender: &LocalSender<Message>,
    busy: bool,
    width: f64,
    columns: Columns,
    hide_extensions: bool,
    compact: bool,
    show_size: bool,
    location: Option<&str>,
    thumb: Option<&Path>,
) -> View {
    let glyph: View = match thumb.and_then(|file| Image::new().source_file(file).ok()) {
        Some(image) => image.width(ICON_SIZE).height(ICON_SIZE).stretch(Stretch::Uniform).into(),
        None => icon(directory::icon(entry), ICON_SIZE, theme),
    };
    let name = StackPanel::new()
        .horizontal_alignment(HorizontalAlignment::Left)
        .orientation(Orientation::Horizontal)
        .spacing(ROW_GAP)
        .children((
            glyph,
            text(&display_name(entry, hide_extensions), theme.map(Theme::foreground)),
        ));
    let check = select_box(entry, is_selected, hovered, sender, busy).grid_column(0);
    let button = open_button(entry, sender, 1, HorizontalAlignment::Left, entry.name.clone(), true, name);
    let grid = Grid::new().column_spacing(COLUMN_GAP);
    // the Recycle Bin shows where each item came from in place of its size
    let detail = location.map_or_else(|| directory::format_size(entry), str::to_owned);
    let content: View = if compact {
        if show_size || location.is_some() {
            grid.columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                .children((
                    check,
                    button,
                    open_button(
                        entry,
                        sender,
                        2,
                        HorizontalAlignment::Left,
                        format!("{}: {}", tr(if location.is_some() { "Original location" } else { "Size" }), entry.name),
                        true,
                        caption(&detail, theme.map(Theme::muted))
                            .max_width(BIN_LOCATION_WIDTH)
                            .vertical_alignment(VerticalAlignment::Center)
                            .margin(Thickness::new(0.0, 0.0, ROW_TRAILING, 0.0)),
                    ),
                ))
        } else {
            grid.columns([GridLength::Auto, GridLength::STAR]).children((check, button))
        }
    } else {
        grid.columns([
            GridLength::Pixel(CHECK_WIDTH),
            GridLength::STAR,
            GridLength::Pixel(columns.size),
            GridLength::Pixel(columns.modified + ROW_TRAILING),
        ])
        .children((
            check,
            button,
            open_button(
                entry,
                sender,
                2,
                if location.is_some() { HorizontalAlignment::Left } else { HorizontalAlignment::Right },
                format!("{}: {}", tr(if location.is_some() { "Original location" } else { "Size" }), entry.name),
                true,
                caption(&detail, theme.map(Theme::muted)).vertical_alignment(VerticalAlignment::Center),
            ),
            open_button(
                entry,
                sender,
                3,
                HorizontalAlignment::Right,
                format!("{}: {}", tr(if location.is_some() { "Deleted" } else { "Modified" }), entry.name),
                true,
                caption(&directory::format_modified(entry), theme.map(Theme::muted))
                    .vertical_alignment(VerticalAlignment::Center)
                    .margin(Thickness::new(0.0, 0.0, ROW_TRAILING, 0.0)),
            ),
        ))
    };
    // a Grid has no corner radius, so the highlight lives on a rounded Border around it
    Border::new()
        .width(width)
        .corner_radius(radius(CARD_RADIUS))
        .padding(Thickness::new(ROW_INSET, 0.0, 0.0, 0.0))
        .background_optional(selection_background(is_selected, theme))
        .content(content)
}

// Tiles show the name with its size beside the icon; the grid stacks a larger icon over the name.
fn tile(
    entry: &Entry,
    is_selected: bool,
    hovered: bool,
    theme: Option<&Theme>,
    sender: &LocalSender<Message>,
    busy: bool,
    layout: Layout,
    hide_extensions: bool,
    thumb: Option<&Path>,
) -> View {
    let name = text(&display_name(entry, hide_extensions), theme.map(Theme::foreground));
    let icon: View = match thumb.and_then(|file| Image::new().source_file(file).ok()) {
        Some(image) => {
            let edge = if layout == Layout::Grid { THUMB_GRID_SIZE } else { THUMB_TILE_SIZE };
            image.width(edge).height(edge).stretch(Stretch::Uniform).into()
        }
        None => icon(directory::icon(entry), if layout == Layout::Grid { GRID_ICON_SIZE } else { ICON_SIZE }, theme),
    };
    let content: View = if layout == Layout::Grid {
        StackPanel::new().spacing(TIGHT_GAP).width(GRID_CELL_WIDTH - 2.0 * CARD_MARGIN - BUTTON_CONTENT_INSET).horizontal_alignment(HorizontalAlignment::Center).children((icon, name.text_wrapping(TextWrapping::Wrap).max_lines(2).horizontal_alignment(HorizontalAlignment::Center)))
    } else {
        let detail = if entry.is_directory { tr("Folder").to_owned() } else { directory::format_size(entry) };
        let lines = vec![KeyedView::new(0usize, name), KeyedView::new(1usize, caption(&detail, theme.map(Theme::muted)))];
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(ROW_GAP)
            .children((
                icon,
                StackPanel::new().vertical_alignment(VerticalAlignment::Center).keyed_children(lines),
            ))
    };
    let width = if layout == Layout::Grid { GRID_CELL_WIDTH } else { TILE_CELL_WIDTH };
    let card = if is_selected { theme.and_then(Theme::selection) } else { theme.map(Theme::background) };
    Border::new()
        .width(width - 2.0 * CARD_MARGIN)
        .margin(Thickness::new(CARD_MARGIN, CARD_MARGIN, CARD_MARGIN, CARD_MARGIN))
        .corner_radius(radius(CARD_RADIUS))
        .background_optional(card)
        .content(if layout == Layout::Grid {
            // one cell: the icon and name centered on the whole card, the checkbox floating over its corner
            Grid::new().children((
                open_button(entry, sender, 0, HorizontalAlignment::Center, entry.name.clone(), false, content),
                select_box(entry, is_selected, hovered, sender, busy).horizontal_alignment(HorizontalAlignment::Left).vertical_alignment(VerticalAlignment::Top),
            ))
        } else {
            Grid::new().columns([GridLength::Auto, GridLength::STAR]).children((
                select_box(entry, is_selected, hovered, sender, busy).grid_column(0),
                open_button(entry, sender, 1, HorizontalAlignment::Left, entry.name.clone(), false, content),
            ))
        })
}

fn is_single_name(name: &str) -> bool {
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(PathComponent::Normal(_)))
        && components.next().is_none()
        && !name.ends_with('.')
        && !name.ends_with(' ')
        && !name
            .chars()
            .any(|character| character.is_control() || r#"<>:"/\\|?*"#.contains(character))
}

fn group_header(title: &str, theme: Option<&Theme>) -> View {
    text(title, theme.map(Theme::accent)).margin(Thickness::new(ICON_WIDTH, GROUP_GAP, 0.0, ROW_GAP)).into()
}

// Wraps up to `lines` lines, then ends in an ellipsis.
fn wrapped_text(value: &str, foreground: Option<Brush>, lines: i32) -> TextBlock {
    let block = TextBlock::new().text(value).font_size(FONT_CAPTION).text_wrapping(TextWrapping::Wrap).max_lines(lines).text_trimming(TextTrimming::CharacterEllipsis);
    foreground.map(|brush| block.clone().foreground(brush)).unwrap_or(block)
}

fn shortcut_of(label: &str) -> Option<&'static str> {
    match label {
        "Cut" => Some("Ctrl+X"),
        "Copy" => Some("Ctrl+C"),
        "Paste here" => Some("Ctrl+V"),
        "Delete to Recycle Bin" => Some("Del"),
        _ => None,
    }
}

// A disabled control dims its icon too, since images ignore the button's disabled state.
fn icon_state(glyph: icons::Icon, size: f64, theme: Option<&Theme>, enabled: bool) -> View {
    Border::new().opacity(if enabled { 1.0 } else { ICON_DISABLED_OPACITY }).content(icon(glyph, size, theme))
}

// opens the submenu of the less common actions on an item
const MARQUEE_OPACITY: f64 = 0.25;

struct Marquee {
    origin: (f64, f64),
    current: (f64, f64),
    screen: (i32, i32),
    rows: Vec<(String, (i32, i32, i32, i32))>,
    base: HashSet<PathBuf>,
}

const ORGANIZE: &str = "Organize ▸";
const OPEN_WITH: &str = "Open with ▸";
const CONVERT: &str = "Convert ▸";

struct Converting {
    progress: std::sync::Arc<media::Progress>,
    total: usize,
    close_asked: bool,
}
const VIEW: &str = "View ▸";
const ALL_COMMANDS: &str = "All commands…";
// toolbar tools that move into the overflow menu in a narrow window
const NARROW_HIDDEN: [&str; 2] = ["Copy path", "Share"];
// empty labels are dividers
const MORE_LABELS: [&str; 17] = ["Copy to…", "Move to…", "Compress to zip", "Compress…", "Extract here", "Extract into folder", "Extract to…", "Open as archive", "Test archive", "Paste as shortcut", "", "Terminal here", "Pin to sidebar", "Unpin from sidebar", "", VIEW, ALL_COMMANDS];
const NEW_LABELS: [&str; 4] = ["Create folder", "Create file", "Create shortcut", "Git clone"];
const RECYCLE: &str = "Delete to Recycle Bin";
const TOOL_LABELS: [&str; 7] = ["Cut", "Copy", "Copy path", "Paste here", "Rename selected", "Share", RECYCLE];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuKind {
    Item,
    Side,
    Background,
    New,
    Sort,
    More,
    Organize,
    OpenWith,
    Convert,
    View,
    All,
}

// Duotone icon: an accent-tinted layer under a foreground outline, drawn from a themed SVG.
fn icon(icon: icons::Icon, size: f64, theme: Option<&Theme>) -> View {
    let colors = theme.and_then(Theme::icon_colors).map(|[foreground, accent, _]| [foreground, accent]);
    match iconset::file(icon, colors).and_then(|path| Image::new().source_file(path).ok()) {
        Some(image) => image.width(size).height(size).stretch(Stretch::Uniform).into(),
        None => StackPanel::new().width(size).height(size).into(),
    }
}

fn caption(value: &str, foreground: Option<Brush>) -> TextBlock {
    text(value, foreground).font_size(FONT_CAPTION)
}

fn title(value: &str, foreground: Option<Brush>) -> TextBlock {
    text(value, foreground).font_size(FONT_TITLE).font_weight(FontWeight::SEMI_BOLD)
}

fn text(value: &str, foreground: Option<Brush>) -> TextBlock {
    let block = TextBlock::new().text(value).font_size(FONT_BODY).max_lines(1).text_trimming(TextTrimming::CharacterEllipsis);
    foreground
        .map(|brush| block.clone().foreground(brush))
        .unwrap_or(block)
}

// The location the command line asks for, as Explorer's own switches spell it: a folder, a file (opens its folder with it
// selected), `/select,<path>`, `/root,<path>`; `/e` and other flags are ignored.
fn raw_launch_path(args: &[String]) -> Option<String> {
    let mut select_next = false;
    for arg in args {
        let lower = arg.to_lowercase();
        let rest = if lower.starts_with("/select,") || lower.starts_with("/root,") { Some(&arg[arg.find(',')? + 1..]) } else { None };
        match rest {
            Some("") => select_next = true,
            Some(path) => return Some(path.trim_matches('"').to_owned()),
            None if select_next => return Some(arg.trim_matches('"').to_owned()),
            None if arg.starts_with('/') || [ARCHIVE, EXTRACT].contains(&arg.as_str()) => {}
            None => return Some(arg.clone()),
        }
    }
    None
}

/// How Windows opens an archive with Files.
const ARCHIVE: &str = "--archive";
/// How the menu of Winarchy asks to extract one.
const EXTRACT: &str = "--extract-here";

fn launch_args() -> Vec<String> {
    std::env::args_os().skip(1).map(|arg| arg.to_string_lossy().into_owned()).collect()
}

// The archive to extract as soon as the window opens.
fn launch_extracts(args: &[String], on_open: bool) -> Option<PathBuf> {
    let flag = args.first()?;
    let path = shell::resolve_address(args.get(1)?);
    ((flag == EXTRACT || flag == ARCHIVE && on_open) && path.is_file()).then_some(path)
}

// The folder to show and the item to leave selected in it.
fn launch_target() -> Option<(PathBuf, Option<PathBuf>)> {
    let args = launch_args();
    if let Some(archive) = launch_extracts(&args, settings::load().extract_on_open) {
        return Some((archive.parent()?.to_path_buf(), Some(archive)));
    }
    let raw = raw_launch_path(&args)?;
    // `"D:\"` reaches us as `D:` once the shell's quoting eats the backslash
    let raw = if raw.len() == 2 && raw.ends_with(':') { format!("{raw}\\") } else { raw };
    let path = shell::resolve_address(&raw);
    let place = path.is_dir() || archive_view::is_archive(&path) && path.is_file() || !path.exists() && inside::locate(&path).is_some();
    if place && !args.iter().any(|arg| arg.to_lowercase().starts_with("/select")) {
        Some((path, None))
    } else if path.exists() {
        Some((path.parent()?.to_path_buf(), Some(path)))
    } else {
        None
    }
}

// `--register-handler` and friends: no window, the result is the exit code (and a line on the parent console).
fn handler_command() -> Option<i32> {
    let flag = std::env::args().nth(1)?;
    let outcome = match flag.as_str() {
        "--register-handler" => handler::register(&std::env::current_exe().ok()?).map(|()| "Files is now the folder handler for this user".to_owned()),
        "--unregister-handler" => handler::unregister().map(|()| "Folder handler restored".to_owned()),
        "--register-archives" => handler::register_archives(&std::env::current_exe().ok()?).map(|()| "Files can now open archives".to_owned()),
        "--unregister-archives" => {
            handler::unregister_archives();
            Ok("Files no longer opens archives".to_owned())
        }
        "--install" => install().map(|folder| format!("Installed in {}", folder.display())),
        "--handler-status" => {
            let registered = handler::is_registered(&std::env::current_exe().ok()?);
            Ok(format!("folder handler: {}", if registered { "Files" } else { "not registered" }))
        }
        _ => return None,
    };
    shell::print_to_parent_console(&match &outcome {
        Ok(line) => line.clone(),
        Err(error) => format!("error: {error}"),
    });
    Some(i32::from(outcome.is_err()))
}

// Copies the exe to a fixed per-user folder and adds a Start menu entry; the folder handler stays untouched.
fn install() -> Result<PathBuf, String> {
    let folder = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?).join("Programs").join("winarchy-files");
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let target = folder.join("winarchy-files.exe");
    let source = std::env::current_exe().map_err(|error| error.to_string())?;
    if source != target {
        std::fs::copy(&source, &target).map_err(|error| format!("{}: {error}", target.display()))?;
    }
    Theme::remember_location(&folder, &source);
    let menu = PathBuf::from(std::env::var_os("APPDATA").ok_or("APPDATA is not set")?).join(r"Microsoft\Windows\Start Menu\Programs");
    shell::create_app_shortcut(&target, &menu.join("Files.lnk"), shell::APP_ID)?;
    Ok(folder)
}

// Sin consola, un panic o un cierre no dejan rastro: van a %LOCALAPPDATA%\winarchy\files.log, sin rutas ni nombres del usuario.
const LOG_CAP: u64 = 512 * 1024;

fn log(text: &str) {
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        append_log(&PathBuf::from(base).join("winarchy").join("files.log"), text);
    }
}

// Startup timing for tools/bench.ps1; does nothing unless WINARCHY_FILES_MARKS names a file.
fn mark(stage: &str) -> bool {
    static FILE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let Some(path) = FILE.get_or_init(|| std::env::var_os("WINARCHY_FILES_MARKS").map(PathBuf::from)) else { return false };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros());
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        use std::io::Write;
        let _ = writeln!(file, "{stage} {now}");
    }
    true
}

fn append_log(path: &std::path::Path, text: &str) {
    use std::io::Write;
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > LOG_CAP) {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        // una sola escritura: varios procesos de Files comparten el archivo
        let _ = file.write_all(format!("t={t} pid={} {text}\n", std::process::id()).as_bytes());
    }
}

fn main() {
    // RAR is read by this same program, started again in a sandbox that reaches nothing
    if std::env::args().nth(1).as_deref() == Some(winarchy_archive::rar::WORKER_ARGUMENT) {
        return winarchy_archive::rar::worker();
    }
    // solo el lugar: el mensaje de un panic puede citar una ruta del usuario
    std::panic::set_hook(Box::new(|info| log(&format!("panic at {}", info.location().map_or_else(String::new, ToString::to_string)))));
    if let Some(code) = handler_command() {
        std::process::exit(code);
    }
    mark("main");
    let target = launch_target();
    shell::set_app_id();
    let path = target
        .map(|(folder, _)| folder)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("C:\\"));
    shell::apply_window_icon(Theme::load().ok().flatten().and_then(|theme| theme.icon_colors()), true);
    shell::stay_above_tiling_border();
    // un inicio sin su cierre en el log es un proceso que mataron o que Windows abortó
    log(concat!("start ", env!("CARGO_PKG_VERSION")));
    #[cfg(windows)]
    if let Some(records) = copy::records() {
        std::thread::spawn(move || copy::clean_up(&records));
    }
    // puts right what an extraction cut short by a crash or a shutdown left halfway
    if let Some(records) = archive_view::records() {
        std::thread::spawn(move || winarchy_archive::publish::recover(&records));
    }
    let outcome = App::run_component::<Explorer>(path);
    inside::sweep(true);
    match outcome {
        Ok(_) => log("exit: window closed"),
        Err(error) => {
            // el texto del error puede traer rutas; 101 es el código de un panic, como hasta ahora
            log(&format!("exit: error {:?}", error.code()));
            std::process::exit(101);
        }
    }
}

#[cfg(test)]
mod sort_tests {
    use super::*;

    fn entry(name: &str, is_directory: bool, size: u64) -> std::sync::Arc<Entry> {
        std::sync::Arc::new(Entry { name: name.into(), path: name.into(), is_directory, hidden: false, attributes: 0, created: None, size, modified: None })
    }

    #[test]
    fn matches_are_shown_and_sorted_by_name_before_folder() {
        let mut entries = vec![entry(r"z\alfa.txt", false, 3), entry("Beta.txt", false, 1), entry(r"a\Alfa.txt", false, 2), entry(r"m\sub", true, 0), entry("Zeta", true, 0)];
        let names = |entries: &[std::sync::Arc<Entry>]| entries.iter().map(|entry| entry.name.clone()).collect::<Vec<_>>();
        sort_entries(&mut entries, SortKey::Name, false);
        assert_eq!(names(&entries), [r"m\sub", "Zeta", r"a\Alfa.txt", r"z\alfa.txt", "Beta.txt"]);
        sort_entries(&mut entries, SortKey::Name, true);
        assert_eq!(names(&entries), ["Zeta", r"m\sub", "Beta.txt", r"z\alfa.txt", r"a\Alfa.txt"]);
        sort_entries(&mut entries, SortKey::Size, false);
        assert_eq!(names(&entries)[2..], ["Beta.txt", r"a\Alfa.txt", r"z\alfa.txt"]);
        assert_eq!(display_name(&entries[3], false), r"Alfa.txt  ·  a");
        assert_eq!(display_name(&entry(r"a.b\c.tar.gz", false, 0), true), r"c.tar  ·  a.b");
        assert_eq!(display_name(&entry("solo.txt", false, 0), true), "solo");
    }
}

#[cfg(test)]
mod inside_tests {
    use super::*;

    #[test]
    fn an_archive_is_only_read_while_it_is_browsed() {
        let writes = [
            Message::CreateFile, Message::CreateFolder, Message::RenameSelected, Message::DeleteSelected, Message::DeletePermanently, Message::Paste, Message::PasteShortcut, Message::Clip(true),
            Message::CreateShortcut, Message::OpenTerminal, Message::Share, Message::TransferSelected(true), Message::Ask(Prompt::Rename), Message::Ask(Prompt::NewFolder),
            Message::Archive(Msg::CompressDialog), Message::Archive(Msg::Quick),
        ];
        assert_eq!(writes.iter().filter(|message| inside_allows(message)).count(), 0);
        let reads = [Message::Clip(false), Message::Back, Message::Parent, Message::Refresh, Message::NewTab, Message::Archive(Msg::ToDialog), Message::Archive(Msg::Here(jobs::Folder::Smart))];
        assert!(reads.iter().all(inside_allows));
        // the ones an archive that can be changed also takes; none of them reaches the disk as a folder
        assert_eq!(writes.iter().filter(|message| changes_archive(message)).count(), 7);
    }

    #[test]
    fn no_key_goes_around_what_an_archive_allows() {
        let source = include_str!("main.rs");
        let keys = source.split("fn handle_key(").nth(1).and_then(|rest| rest.split("\n    fn ").next()).unwrap();
        for call in keys.split("self.archive_message(").skip(1) {
            assert!(["Msg::Dismiss", "Msg::Accept", "Msg::Here", "Msg::ToDialog"].iter().any(|allowed| call.starts_with(allowed)), "{}", &call[..40]);
        }
    }
}

#[cfg(test)]
mod log_tests {
    use super::{append_log, LOG_CAP};

    #[test]
    fn the_log_keeps_one_previous_file_once_it_passes_the_cap() {
        let folder = std::env::temp_dir().join(format!("winarchy-files-log-{}", std::process::id()));
        let path = folder.join("files.log");
        append_log(&path, "first");
        assert!(std::fs::read_to_string(&path).unwrap().trim_end().ends_with("first"));
        std::fs::write(&path, vec![b'x'; LOG_CAP as usize + 1]).unwrap();
        append_log(&path, "second");
        assert_eq!(std::fs::metadata(path.with_extension("log.1")).unwrap().len(), LOG_CAP + 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 1);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(path.with_extension("log.1")).unwrap();
        std::fs::remove_dir(&folder).unwrap();
    }
}

#[cfg(test)]
mod launch_tests {
    use super::{launch_extracts, raw_launch_path};

    fn parse(args: &[&str]) -> Option<String> {
        raw_launch_path(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn reads_explorer_switches() {
        assert_eq!(parse(&[r"C:\Temp"]).as_deref(), Some(r"C:\Temp"));
        assert_eq!(parse(&["/e,", r"C:\Temp"]).as_deref(), Some(r"C:\Temp"));
        assert_eq!(parse(&[r#"/select,"C:\Temp\a b.txt""#]).as_deref(), Some(r"C:\Temp\a b.txt"));
        assert_eq!(parse(&["/select,", r"C:\Temp\a.txt"]).as_deref(), Some(r"C:\Temp\a.txt"));
        assert_eq!(parse(&[r"/root,C:\"]).as_deref(), Some(r"C:\"));
        assert_eq!(parse(&["/e"]), None);
        assert_eq!(parse(&["--archive", r"C:\Temp\a.zip"]).as_deref(), Some(r"C:\Temp\a.zip"));
        assert_eq!(parse(&[]), None);
    }

    #[test]
    fn an_archive_is_extracted_only_when_asked() {
        let here = std::env::current_exe().unwrap();
        let extracts = |flag: &str, path: &str, on_open| launch_extracts(&[flag.to_owned(), path.to_owned()], on_open).is_some();
        let file = here.to_str().unwrap();
        assert!(extracts("--extract-here", file, false) && extracts("--archive", file, true));
        assert!(!extracts("--archive", file, false) && !extracts("--extract-here", here.parent().unwrap().to_str().unwrap(), true));
        assert!(launch_extracts(&["--extract-here".to_owned()], true).is_none() && launch_extracts(&[file.to_owned()], true).is_none());
    }
}

// Characters of `.ext` at the end of a file name; folders and dot files have none.
fn extension_length(name: &str, folder: bool) -> i32 {
    let extension = std::path::Path::new(name).extension().filter(|_| !folder);
    extension.map_or(0, |extension| extension.to_string_lossy().chars().count() as i32 + 1)
}

#[cfg(test)]
mod rename_tests {
    use super::{Undo, extension_length, follow, numbered_names, rename_all, settings};
    use std::path::{Path, PathBuf};

    #[test]
    fn renaming_many_keeps_each_item_in_its_folder_and_can_be_undone() {
        let root = std::env::temp_dir().join(format!("winarchy-rename-{}", std::process::id()));
        let (one, two) = (root.join("a").join("x.txt"), root.join("b").join("y.txt"));
        for file in [&one, &two] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, file.file_name().unwrap().as_encoded_bytes()).unwrap();
        }
        let items: [(&Path, bool); 2] = [(&one, false), (&two, false)];
        let pairs = numbered_names(items.into_iter(), "foto");
        rename_all(&pairs).unwrap();
        assert_eq!(std::fs::read(root.join("a").join("foto (1).txt")).unwrap(), b"x.txt");
        assert_eq!(std::fs::read(root.join("b").join("foto (2).txt")).unwrap(), b"y.txt");

        assert_eq!(Undo::Rename(pairs).inverse().unwrap().run(), Ok(true));
        assert!(one.exists() && two.exists());

        // the second target is taken, so the first item has to go back to its name
        std::fs::write(root.join("b").join("foto (2).txt"), "ajeno").unwrap();
        assert!(rename_all(&numbered_names(items.into_iter(), "foto")).is_err());
        assert!(one.exists() && two.exists() && !root.join("a").join("foto (1).txt").exists());
        assert_eq!(std::fs::read(root.join("b").join("foto (2).txt")).unwrap(), b"ajeno");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn chosen_names_can_trade_places() {
        let root = std::env::temp_dir().join(format!("winarchy-trade-{}", std::process::id()));
        let cases: [(&[(&str, &str)], bool); 4] = [
            (&[("a", "b"), ("b", "a")], true),
            (&[("a", "b"), ("b", "c"), ("c", "a")], true),
            (&[("a", "b"), ("b", "d")], true),
            (&[("a", "B"), ("b", "a"), ("c", "taken")], false),
        ];
        for (pairs, works) in cases {
            std::fs::create_dir_all(&root).unwrap();
            for name in ["a", "b", "c", "taken"] {
                std::fs::write(root.join(name), name).unwrap();
            }
            let paths: Vec<_> = pairs.iter().map(|(from, to)| (root.join(from), root.join(to))).collect();
            assert_eq!(rename_all(&paths).is_ok(), works);
            for (from, to) in pairs {
                assert_eq!(std::fs::read_to_string(root.join(if works { to } else { from })).unwrap(), *from);
            }
            assert_eq!(std::fs::read_dir(&root).unwrap().count(), 4);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn tags_and_pins_follow_a_rename_and_what_is_inside_it() {
        let path = PathBuf::from;
        let mut saved = settings::Settings { pinned: vec![path("C:/a/in"), path("C:/ab")], ..Default::default() };
        saved.tags.insert(path("C:/a"), vec!["1".into()]);
        saved.tags.insert(path("C:/b"), vec!["2".into()]);
        follow(&mut saved, &[(path("C:/b"), path("C:/a")), (path("C:/a"), path("C:/b"))]);
        assert_eq!(saved.pinned, [path("C:/b/in"), path("C:/ab")]);
        assert_eq!((&saved.tags[&path("C:/b")][0][..], &saved.tags[&path("C:/a")][0][..]), ("1", "2"));
    }

    #[test]
    fn renaming_preselects_the_name_without_its_extension() {
        assert_eq!(extension_length("nota.txt", false), 4);
        assert_eq!(extension_length("a.tar.gz", false), 3);
        assert_eq!(extension_length(".gitignore", false), 0);
        assert_eq!(extension_length("v1.2", true), 0);
    }
}

#[cfg(test)]
mod undo_tests {
    use super::*;

    #[test]
    fn undoing_a_copy_can_be_redone_by_copying_the_original_again() {
        let pair = (PathBuf::from("C:/dest/a.txt"), PathBuf::from("C:/src/a.txt"));
        let Some(Undo::Copy(copy)) = Undo::Recycle(vec![pair.clone()]).inverse() else { panic!("no redo") };
        assert_eq!(copy, [(PathBuf::from("C:/src/a.txt"), PathBuf::from("C:/dest"))]);
        let Some(Undo::Recycle(back)) = Undo::Copy(copy).inverse() else { panic!("no undo") };
        assert_eq!(back, [pair]);
    }

    #[test]
    fn an_operation_that_stopped_halfway_only_undoes_what_arrived() {
        let base = std::env::temp_dir().join(format!("winarchy-arrived-{}", std::process::id()));
        for folder in ["src/both", "dest/both", "dest/moved"] {
            fs::create_dir_all(base.join(folder)).unwrap();
        }
        let (src, dest) = (base.join("src"), base.join("dest"));
        fs::write(src.join("same"), "mine").unwrap();
        fs::copy(src.join("same"), dest.join("same")).unwrap();
        fs::write(src.join("taken"), "mine").unwrap();
        fs::write(dest.join("taken"), "someone else's").unwrap();
        fs::create_dir_all(src.join("mixed")).unwrap();
        fs::create_dir_all(dest.join("mixed")).unwrap();
        fs::write(dest.join("mixed").join("foreign"), "").unwrap();
        let copies = ["both", "same", "taken", "mixed", "missing"].map(|name| (dest.join(name), src.join(name))).to_vec();
        let moves = ["both", "moved", "missing"].map(|name| (dest.join(name), src.clone())).to_vec();
        let copied = Undo::Recycle(copies).arrived();
        let moved = Undo::Move(moves).arrived();
        let nothing = Undo::Recycle(vec![(dest.join("missing"), src.join("missing"))]).arrived();
        let redone = transfer_groups(&[(src.join("both"), dest.join("moved")), (dest.join("both"), base.clone())], false);
        let seen = (dest.join("moved").join("both").is_dir(), base.join("both").is_dir());
        fs::remove_dir_all(&base).unwrap();
        assert!(matches!(copied, Some(Undo::Recycle(items)) if items == ["both", "same"].map(|name| (dest.join(name), src.join(name)))));
        assert!(matches!(moved, Some(Undo::Move(items)) if items == [(dest.join("moved"), src)]));
        assert!(nothing.is_none());
        assert_eq!((redone, seen), (Ok(true), (true, true)));
    }
}
