//! Converting and shrinking pictures, sound and video with the ffmpeg of the machine. The original is never written.

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Jpg,
    Png,
    SmallImage,
    Mp3,
    Mp4,
    SmallVideo,
}

const IMAGE: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff", "heic", "avif"];
const AUDIO: &[&str] = &["mp3", "wav", "flac", "m4a", "aac", "ogg", "opus", "wma"];
const VIDEO: &[&str] = &["mp4", "mkv", "mov", "avi", "webm", "wmv", "m4v", "flv"];

impl Preset {
    const ALL: [Preset; 6] = [Preset::Jpg, Preset::Png, Preset::SmallImage, Preset::Mp3, Preset::Mp4, Preset::SmallVideo];

    pub fn label(self) -> &'static str {
        match self {
            Preset::Jpg => "Convert to JPG",
            Preset::Png => "Convert to PNG",
            Preset::SmallImage => "Smaller picture",
            Preset::Mp3 => "Convert to MP3",
            Preset::Mp4 => "Convert to MP4",
            Preset::SmallVideo => "Smaller video",
        }
    }

    fn takes(self, extension: &str) -> bool {
        match self {
            Preset::Jpg | Preset::Png | Preset::SmallImage => IMAGE.contains(&extension),
            Preset::Mp3 => AUDIO.contains(&extension) || VIDEO.contains(&extension),
            Preset::Mp4 | Preset::SmallVideo => VIDEO.contains(&extension),
        }
    }

    // converting to what it already is does nothing for the person
    fn already(self, extension: &str) -> bool {
        match self {
            Preset::Jpg => matches!(extension, "jpg" | "jpeg"),
            Preset::Png | Preset::Mp3 | Preset::Mp4 => extension == self.extension(),
            Preset::SmallImage | Preset::SmallVideo => false,
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Preset::Jpg | Preset::SmallImage => "jpg",
            Preset::Png => "png",
            Preset::Mp3 => "mp3",
            Preset::Mp4 | Preset::SmallVideo => "mp4",
        }
    }

    fn arguments(self) -> &'static [&'static str] {
        match self {
            Preset::Jpg => &["-frames:v", "1", "-q:v", "2"],
            Preset::Png => &["-frames:v", "1"],
            Preset::SmallImage => &["-frames:v", "1", "-vf", "scale='min(1920,iw)':-2", "-q:v", "4"],
            Preset::Mp3 => &["-vn", "-q:a", "2"],
            Preset::Mp4 => &["-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2", "-c:v", "libx264", "-crf", "21", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"],
            Preset::SmallVideo => &["-vf", "scale=-2:'min(720,trunc(ih/2)*2)'", "-c:v", "libx264", "-crf", "28", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "128k"],
        }
    }
}

fn extension_of(path: &Path) -> String {
    path.extension().map(|extension| extension.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn ffmpeg() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| std::env::split_paths(&std::env::var_os("PATH")?).map(|folder| folder.join("ffmpeg.exe")).find(|file| file.is_file()))
        .as_deref()
}

/// What can be done to all of these at once.
pub fn presets<'a>(paths: impl Iterator<Item = &'a PathBuf> + Clone) -> Vec<Preset> {
    if paths.clone().next().is_none() || ffmpeg().is_none() {
        return Vec::new();
    }
    Preset::ALL
        .into_iter()
        .filter(|preset| paths.clone().all(|path| preset.takes(&extension_of(path))) && !paths.clone().all(|path| preset.already(&extension_of(path))))
        .collect()
}

fn free_name(source: &Path, extension: &str) -> PathBuf {
    let stem = source.file_stem().unwrap_or_default();
    (1..)
        .map(|number| {
            let mut name = OsString::from(stem);
            if number > 1 {
                name.push(format!(" ({number})"));
            }
            name.push(".");
            name.push(extension);
            source.with_file_name(name)
        })
        .find(|path| !path.exists())
        .expect("unbounded")
}

/// Gives the finished file a free name; a name taken meanwhile is never replaced.
fn place(temporary: &Path, source: &Path, extension: &str) -> Result<PathBuf, String> {
    loop {
        let target = free_name(source, extension);
        match move_new(temporary, &target) {
            Ok(()) => return Ok(target),
            Err(_) if target.exists() => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
}

// `fs::rename` replaces what is there
fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use windows::{Win32::Storage::FileSystem::MoveFileW, core::HSTRING};
    // SAFETY: two terminated strings that live through the call
    unsafe { MoveFileW(&HSTRING::from(from), &HSTRING::from(to)) }.map_err(std::io::Error::other)
}

/// Writes beside the source under a temporary name, then gives it a free one.
pub fn convert(source: &Path, preset: Preset) -> Result<PathBuf, String> {
    if preset.already(&extension_of(source)) {
        return Ok(source.to_owned());
    }
    let program = ffmpeg().ok_or("ffmpeg is not installed")?;
    let extension = extension_of(source);
    let temporary = free_name(source, &format!("winarchy-part.{}", preset.extension()));
    let mut command = Command::new(program);
    // a playlist named like a video must not make ffmpeg go to the network
    command.args(["-nostdin", "-n", "-v", "error", "-protocol_whitelist", "file"]);
    // a `%d` in a picture's name is otherwise a sequence pattern, and another file is read or written
    if ["jpg", "jpeg", "png", "bmp", "tif", "tiff"].contains(&extension.as_str()) {
        command.args(["-pattern_type", "none"]);
    }
    command.arg("-i").arg(source).args(preset.arguments());
    if IMAGE.contains(&extension.as_str()) {
        command.args(["-update", "1"]);
    }
    command.arg(&temporary);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    let output = command.output().map_err(|error| error.to_string())?;
    let result = if output.status.success() {
        place(&temporary, source, preset.extension())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).lines().last().unwrap_or("ffmpeg").to_owned())
    };
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_only_what_every_file_takes_and_never_touches_the_original() {
        if ffmpeg().is_none() {
            return;
        }
        let paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(presets(paths(&["a.PNG", "b.jpg"]).iter()), [Preset::Jpg, Preset::Png, Preset::SmallImage]);
        assert_eq!(presets(paths(&["a.png"]).iter()), [Preset::Jpg, Preset::SmallImage]);
        assert_eq!(presets(paths(&["a.mp3"]).iter()), []);
        assert_eq!(presets(paths(&["a.wav", "b.mkv"]).iter()), [Preset::Mp3]);
        assert_eq!(presets(paths(&["a.png", "b.txt"]).iter()), []);

        let folder = std::env::temp_dir().join(format!("winarchy-media-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let source = folder.join("tone.wav");
        let made = Command::new(ffmpeg().unwrap()).args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=0.2"]).arg(&source).status().unwrap();
        assert!(made.success());
        let before = fs::read(&source).unwrap();
        assert_eq!(convert(&source, Preset::Mp3).unwrap(), folder.join("tone.mp3"));
        assert_eq!(convert(&source, Preset::Mp3).unwrap(), folder.join("tone (2).mp3"));
        fs::write(folder.join("broken.wav"), "no").unwrap();
        assert!(convert(&folder.join("broken.wav"), Preset::Mp3).is_err());
        assert_eq!(fs::read(&source).unwrap(), before);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 4);

        let picture = |name: &str, size: &str| {
            let filter = format!("color=size={size}");
            let made = Command::new(ffmpeg().unwrap()).args(["-v", "error", "-f", "lavfi", "-i", &filter, "-frames:v", "1", "-update", "1"]).arg(folder.join(name)).status().unwrap();
            assert!(made.success());
        };
        picture("100%done.png", "40x40");
        picture("1000one.png", "64x32");
        let converted = convert(&folder.join("100%done.png"), Preset::Jpg).unwrap();
        assert_eq!(converted, folder.join("100%done.jpg"));
        let probe = Command::new(ffmpeg().unwrap().with_file_name("ffprobe.exe")).args(["-v", "error", "-pattern_type", "none", "-show_entries", "stream=width", "-of", "csv=p=0"]).arg(&converted).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "40");
        fs::remove_dir_all(&folder).unwrap();
    }
}
