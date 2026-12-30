//! Converting and shrinking pictures, sound and video with the ffmpeg of the machine. The original is never written.

use crate::{copy::Staging, i18n::tr};
use std::{
    ffi::OsString,
    io::{BufRead, BufReader, Read},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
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

// not heic or avif: ffmpeg may give back one tile of them, or lose their transparency
const IMAGE: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff"];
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
        // JPG has no transparency: without a white sheet under it, what was see-through turns black
        macro_rules! flat {
            () => {
                "format=rgba,split[a][b];[a]drawbox=c=white:t=fill:replace=1[bg];[bg][b]overlay=format=auto"
            };
        }
        match self {
            Preset::Jpg => &["-frames:v", "1", "-vf", flat!(), "-q:v", "2"],
            Preset::Png => &["-frames:v", "1"],
            Preset::SmallImage => &["-frames:v", "1", "-vf", concat!(flat!(), ",scale='if(gt(iw,ih),min(1920,iw),-1)':'if(gt(iw,ih),-1,min(1920,ih))'"), "-q:v", "4"],
            Preset::Mp3 => &["-map", "0:a:0", "-q:a", "2"],
            // `V` leaves out cover art; every sound track stays
            Preset::Mp4 => &["-map", "0:V:0", "-map", "0:a?", "-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2", "-c:v", "libx264", "-crf", "21", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"],
            // 720 on the short side, so an upright video is not shrunk to a sliver
            Preset::SmallVideo => &["-map", "0:V:0", "-map", "0:a?", "-vf", "scale='if(gt(iw,ih),-2,min(720,trunc(iw/2)*2))':'if(gt(iw,ih),min(720,trunc(ih/2)*2),-2)'", "-c:v", "libx264", "-crf", "28", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "128k"],
        }
    }
}

fn extension_of(path: &Path) -> String {
    path.extension().map(|extension| extension.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn ffmpeg() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| std::env::split_paths(&std::env::var_os("PATH")?).filter(|folder| folder.is_absolute()).map(|folder| folder.join("ffmpeg.exe")).find(|file| file.is_file()))
        .as_deref()
}

/// What can be done to all of these at once.
pub fn presets<'a>(paths: impl Iterator<Item = &'a PathBuf> + Clone) -> Vec<Preset> {
    if paths.clone().next().is_none() || ffmpeg().is_none() {
        return Vec::new();
    }
    Preset::ALL
        .into_iter()
        .filter(|preset| paths.clone().all(|path| preset.takes(&extension_of(path)) && !path.is_dir()) && !paths.clone().all(|path| preset.already(&extension_of(path))))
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
    // an antivirus or the indexer can hold a new file for a moment, and the work would be thrown away
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let target = free_name(source, extension);
        match move_new(temporary, &target) {
            Ok(()) => return Ok(target),
            Err(error) if Instant::now() > deadline => return Err(error.to_string()),
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

// `fs::rename` replaces what is there
fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use windows::{Win32::Storage::FileSystem::MoveFileW, core::HSTRING};
    // the `\\?\` form, the only one Windows takes past 260 characters everywhere
    let (from, to) = (from.canonicalize()?, to.parent().ok_or(std::io::ErrorKind::InvalidInput)?.canonicalize()?.join(to.file_name().ok_or(std::io::ErrorKind::InvalidInput)?));
    // SAFETY: two terminated strings that live through the call
    unsafe { MoveFileW(&HSTRING::from(from.as_path()), &HSTRING::from(to.as_path())) }.map_err(std::io::Error::other)
}

/// What the window shows while converting, and how it asks to stop.
#[derive(Default)]
pub struct Progress {
    pub cancel: AtomicBool,
    pub file: AtomicUsize,
    /// Of the file at hand; 0 while nobody knows.
    pub permille: AtomicU32,
}

// ffmpeg goes when Files does, however Files ends
fn tie(child: &Child) {
    use windows::Win32::{
        Foundation::HANDLE,
        System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject},
    };
    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| {
        // SAFETY: the structure outlives the call; the handle is kept for the life of the process
        unsafe {
            let Ok(job) = CreateJobObjectW(None, None) else { return 0 };
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let _ = SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32);
            job.0 as usize
        }
    });
    // SAFETY: both handles are open
    let _ = unsafe { AssignProcessToJobObject(HANDLE(job as *mut _), HANDLE(child.as_raw_handle())) };
}

fn hidden(program: &Path) -> Command {
    let mut command = Command::new(program);
    // a playlist named like a video must not make ffmpeg go to the network
    command.creation_flags(0x0800_0000).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).args(["-v", "error", "-protocol_whitelist", "file"]);
    command
}

// a damaged file can keep ffprobe busy for ever
const PROBE_PATIENCE: Duration = Duration::from_secs(15);

/// `None` once the program was stopped, by the person or by the clock.
fn wait(child: &mut Child, progress: &Progress, deadline: Option<Instant>) -> std::io::Result<Option<ExitStatus>> {
    loop {
        if progress.cancel.load(Ordering::Relaxed) || deadline.is_some_and(|deadline| Instant::now() > deadline) {
            let _ = child.kill();
            return child.wait().map(|_| None);
        }
        match child.try_wait()? {
            None => std::thread::sleep(Duration::from_millis(50)),
            status => return Ok(status),
        }
    }
}

/// Seconds, and whether the picture is HDR; `None` when ffprobe could not say.
fn probe(program: &Path, source: &Path, progress: &Progress) -> Option<(Option<f64>, bool)> {
    let mut command = hidden(&program.with_file_name("ffprobe.exe"));
    command.args(["-select_streams", "V:0", "-show_entries", "stream=color_transfer:format=duration", "-of", "default=nw=1"]).arg(source);
    // unread complaints would fill the pipe and stall it
    command.stderr(Stdio::null());
    let mut child = command.spawn().ok()?;
    tie(&child);
    // its answer is a few lines, so it never waits for them to be read
    if !matches!(wait(&mut child, progress, Some(Instant::now() + PROBE_PATIENCE)), Ok(Some(status)) if status.success()) {
        return None;
    }
    let output = child.wait_with_output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let value = |key: &str| text.lines().find_map(|line| line.strip_prefix(key)).map(str::trim);
    let seconds = value("duration=").and_then(|value| value.parse().ok()).filter(|seconds| *seconds > 0.0);
    Some((seconds, matches!(value("color_transfer="), Some("smpte2084" | "arib-std-b67"))))
}

/// How long it lasts, unless making video of it could lose its brightness.
fn vet(probed: Option<(Option<f64>, bool)>, preset: Preset) -> Result<Option<f64>, String> {
    let video = matches!(preset, Preset::Mp4 | Preset::SmallVideo);
    match probed {
        // turned into ordinary video without mapping its brightness it comes out washed out
        Some((_, true)) if video => Err(tr("It is HDR video, which would come out washed out").to_owned()),
        None if video => Err(tr("It could not be checked for HDR").to_owned()),
        probed => Ok(probed.and_then(|(seconds, _)| seconds)),
    }
}

fn explain(stderr: &str, preset: Preset) -> String {
    if stderr.contains("matches no streams") {
        return tr(if preset == Preset::Mp3 { "It has no sound" } else { "It has no picture" }).to_owned();
    }
    stderr.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_else(|| tr("ffmpeg stopped without saying why")).to_owned()
}

/// Writes in a hidden folder beside the source, then gives the result a free name. `None` when stopped.
pub fn convert(source: &Path, preset: Preset, records: &Path, progress: &Progress) -> Result<Option<PathBuf>, String> {
    if preset.already(&extension_of(source)) {
        return Ok(Some(source.to_owned()));
    }
    let program = ffmpeg().ok_or_else(|| tr("ffmpeg is not installed"))?;
    let extension = extension_of(source);
    let picture = IMAGE.contains(&extension.as_str());
    let probed = if picture { Some((None, false)) } else { probe(program, source, progress) };
    if progress.cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let seconds = vet(probed, preset)?;
    let folder = source.parent().ok_or("no folder")?;
    let staging = Staging::new(folder, records).map_err(|error| error.to_string())?;
    let temporary = staging.path.join(format!("part.{}", preset.extension()));
    let mut command = hidden(program);
    command.args(["-nostdin", "-n", "-nostats", "-progress", "pipe:1"]);
    // a `%d` in the path is otherwise a sequence pattern, and another file is read
    if extension != "webp" && picture && source.to_string_lossy().contains('%') {
        command.args(["-f", "image2", "-pattern_type", "none"]);
    }
    command.arg("-i").arg(source).args(preset.arguments());
    if picture {
        command.args(["-update", "1"]);
    }
    command.arg(&temporary);
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    tie(&child);
    let (report, mut complaint) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    let (status, stderr) = std::thread::scope(|scope| {
        scope.spawn(move || {
            for line in BufReader::new(report).lines().map_while(Result::ok) {
                let done = line.strip_prefix("out_time_us=").and_then(|value| value.parse::<f64>().ok());
                if let Some((done, seconds)) = done.zip(seconds) {
                    progress.permille.store((done / seconds / 1000.0).clamp(0.0, 1000.0) as u32, Ordering::Relaxed);
                }
            }
        });
        let errors = scope.spawn(move || {
            let mut bytes = Vec::new();
            let _ = complaint.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        });
        let status = wait(&mut child, progress, None);
        (status, errors.join().unwrap_or_default())
    });
    match status.map_err(|error| error.to_string())? {
        None => Ok(None),
        Some(status) if status.success() => place(&temporary, source, preset.extension()).map(Some),
        Some(_) => Err(explain(&stderr, preset)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn video_that_could_not_be_checked_is_refused() {
        assert!(vet(None, Preset::Mp4).is_err());
        assert!(vet(Some((Some(2.0), true)), Preset::SmallVideo).is_err());
        assert_eq!(vet(None, Preset::Mp3), Ok(None));
        assert_eq!(vet(Some((Some(2.0), false)), Preset::Mp4), Ok(Some(2.0)));
        // no ffprobe beside the program: nothing can be said
        assert_eq!(probe(Path::new("Z:/nowhere/ffmpeg.exe"), Path::new("a.mkv"), &Progress::default()), None);
    }

    fn run(program: &str, arguments: &[&str], folder: &Path) -> Vec<u8> {
        let output = Command::new(ffmpeg().unwrap().with_file_name(program)).creation_flags(0x0800_0000).current_dir(folder).args(["-v", "error"]).args(arguments).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        output.stdout
    }

    fn picture(folder: &Path, name: &str, source: &str) {
        run("ffmpeg.exe", &["-f", "lavfi", "-i", source, "-frames:v", "1", "-update", "1", name], folder);
    }

    fn size(folder: &Path, name: &str) -> String {
        String::from_utf8_lossy(&run("ffprobe.exe", &["-show_entries", "stream=width,height", "-of", "csv=p=0", name], folder)).trim().to_owned()
    }

    #[test]
    fn offers_only_what_every_file_takes() {
        if ffmpeg().is_none() {
            return;
        }
        let paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(presets(paths(&["a.PNG", "b.jpg"]).iter()), [Preset::Jpg, Preset::Png, Preset::SmallImage]);
        assert_eq!(presets(paths(&["a.png"]).iter()), [Preset::Jpg, Preset::SmallImage]);
        assert_eq!(presets(paths(&["a.mp3"]).iter()), []);
        assert_eq!(presets(paths(&["a.wav", "b.mkv"]).iter()), [Preset::Mp3]);
        assert_eq!(presets(paths(&["a.png", "b.txt"]).iter()), []);
        assert_eq!(presets(paths(&["a.heic"]).iter()), []);
        let folder = std::env::temp_dir().join(format!("winarchy-presets-{}.mp4", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(presets(std::iter::once(&folder)), []);
        fs::remove_dir(&folder).unwrap();
    }

    #[test]
    fn converts_without_touching_the_original_or_leaving_halves() {
        if ffmpeg().is_none() {
            return;
        }
        let folder = std::env::temp_dir().join(format!("winarchy-media-{}", std::process::id()));
        let work = folder.join("work 50%d");
        fs::create_dir_all(&work).unwrap();
        let records = folder.join("records");
        let convert = |name: &str, preset| super::convert(&work.join(name), preset, &records, &Progress::default());
        let listed = || fs::read_dir(&work).unwrap().count();

        run("ffmpeg.exe", &["-f", "lavfi", "-i", "sine=duration=0.2", "tone.wav"], &work);
        let before = fs::read(work.join("tone.wav")).unwrap();
        assert_eq!(convert("tone.wav", Preset::Mp3).unwrap(), Some(work.join("tone.mp3")));
        assert_eq!(convert("tone.wav", Preset::Mp3).unwrap(), Some(work.join("tone (2).mp3")));
        fs::write(work.join("broken.wav"), "no").unwrap();
        assert!(convert("broken.wav", Preset::Mp3).is_err());
        // ffprobe that fails has not said the picture is safe
        assert_eq!(probe(ffmpeg().unwrap(), &work.join("broken.wav"), &Progress::default()), None);
        assert_eq!(fs::read(work.join("tone.wav")).unwrap(), before);
        assert_eq!(listed(), 4);

        let stopped = Progress::default();
        stopped.cancel.store(true, Ordering::Relaxed);
        assert_eq!(super::convert(&work.join("tone.wav"), Preset::Mp3, &records, &stopped), Ok(None));
        assert_eq!(listed(), 4);

        // stopped halfway: progress was moving, ffmpeg goes and nothing is left
        run("ffmpeg.exe", &["-f", "lavfi", "-i", "testsrc2=size=1280x720:duration=20", "-c:v", "mpeg4", "long.avi"], &work);
        let progress = Progress::default();
        let stopped = std::thread::scope(|scope| {
            let task = scope.spawn(|| super::convert(&work.join("long.avi"), Preset::Mp4, &records, &progress));
            while progress.permille.load(Ordering::Relaxed) == 0 && !task.is_finished() {
                std::thread::sleep(Duration::from_millis(20));
            }
            progress.cancel.store(true, Ordering::Relaxed);
            task.join().unwrap()
        });
        assert_eq!(stopped, Ok(None));
        assert_eq!(listed(), 5);

        // every kind of picture name and shape, in a folder whose name looks like a pattern
        picture(&work, "clear.png", "color=c=black@0.0:s=40x20,format=rgba");
        let flat = convert("clear.png", Preset::Jpg).unwrap().unwrap();
        let pixel = run("ffmpeg.exe", &["-f", "image2", "-pattern_type", "none", "-i", flat.to_str().unwrap(), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], &folder);
        assert!(pixel[..3].iter().all(|channel| *channel > 250), "{:?}", &pixel[..3]);
        picture(&folder, "tall.png", "color=size=100x3000");
        fs::rename(folder.join("tall.png"), work.join("tall.png")).unwrap();
        convert("tall.png", Preset::SmallImage).unwrap();
        fs::rename(work.join("tall.jpg"), folder.join("tall.jpg")).unwrap();
        assert_eq!(size(&folder, "tall.jpg"), "64,1920");
        for name in ["plain.jpg", "plain.bmp", "plain.tiff", "plain.webp"] {
            picture(&folder, name, "color=size=64x32");
            for inside in [name.to_owned(), format!("100%d {name}")] {
                fs::copy(folder.join(name), work.join(&inside)).unwrap();
                let made = convert(&inside, Preset::SmallImage);
                assert!(made.is_ok(), "{inside}: {made:?}");
            }
        }

        run("ffmpeg.exe", &["-f", "lavfi", "-i", "testsrc=size=90x160:duration=0.3", "-pix_fmt", "yuv420p", "silent.mp4"], &folder);
        fs::copy(folder.join("silent.mp4"), work.join("silent.mp4")).unwrap();
        assert_eq!(convert("silent.mp4", Preset::Mp3), Err(tr("It has no sound").to_owned()));
        assert!(convert("silent.mp4", Preset::SmallVideo).is_ok());
        run("ffmpeg.exe", &["-f", "lavfi", "-i", "testsrc=size=90x160:duration=0.3", "-vf", "setparams=color_trc=smpte2084", "-pix_fmt", "yuv420p10le", "-c:v", "libx264", "hdr.mkv"], &folder);
        fs::copy(folder.join("hdr.mkv"), work.join("hdr.mkv")).unwrap();
        assert_eq!(convert("hdr.mkv", Preset::Mp4), Err(tr("It is HDR video, which would come out washed out").to_owned()));

        // past 260 characters, where the plain form of a path stops working
        let deep = (0..6).fold(work.clone(), |path, _| path.join("p".repeat(40)));
        fs::create_dir_all(&deep).unwrap();
        fs::copy(work.join("tone.wav"), deep.join("tone.wav")).unwrap();
        let made = super::convert(&deep.join("tone.wav"), Preset::Mp3, &records, &Progress::default());
        assert_eq!(made, Ok(Some(deep.join("tone.mp3"))));
        assert_eq!(fs::read_dir(&deep).unwrap().count(), 2);
        fs::remove_dir_all(work.join("p".repeat(40))).unwrap();

        // no staging folder or record outlives its conversion
        assert!(fs::read_dir(&work).unwrap().flatten().all(|entry| !entry.path().is_dir()));
        assert_eq!(fs::read_dir(&records).unwrap().count(), 0);
        fs::remove_dir_all(&folder).unwrap();
    }
}
