// Música que suena, para la isla: WinRT puede tardar lo que tarde la app, así que se lee en un hilo y la interfaz usa el último dato.
use crate::system::finished;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Media::Control::{GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};

#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub cover: Option<Arc<Vec<u32>>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Prev,
    Toggle,
    Next,
}

enum Ask {
    // con el lado de la carátula, en píxeles
    Read(i32),
    Control(Cmd),
}

struct Feed {
    last: Arc<Mutex<Option<Media>>>,
    reading: Arc<AtomicBool>,
    asks: Sender<Ask>,
}

impl Feed {
    fn spawn(mut read: impl FnMut(i32) -> Option<Media> + Send + 'static, control: impl Fn(Cmd) + Send + 'static, changed: impl Fn() + Send + 'static) -> Feed {
        let (asks, queue) = std::sync::mpsc::channel();
        let feed = Feed { last: Default::default(), reading: Default::default(), asks };
        let (last, reading) = (feed.last.clone(), feed.reading.clone());
        std::thread::spawn(move || {
            crate::system::com_init();
            for ask in queue {
                match ask {
                    Ask::Control(cmd) => control(cmd),
                    Ask::Read(side) => {
                        let now = read(side);
                        let differs = std::mem::replace(&mut *last.lock().unwrap(), now.clone()) != now;
                        reading.store(false, Ordering::Release);
                        if differs {
                            changed();
                        }
                    }
                }
            }
        });
        feed
    }

    fn current(&self, side: i32) -> Option<Media> {
        // una sola lectura pendiente: con la app colgada no se acumulan
        if !self.reading.swap(true, Ordering::AcqRel) {
            let _ = self.asks.send(Ask::Read(side));
        }
        self.last.lock().unwrap().clone()
    }
}

static FEED: OnceLock<Feed> = OnceLock::new();

pub fn spawn(changed: impl Fn() + Send + 'static) {
    FEED.get_or_init(|| {
        let mut cover = Cover::default();
        Feed::spawn(move |side| read(&mut cover, side), control, changed)
    });
}

pub fn current(side: i32) -> Option<Media> {
    FEED.get()?.current(side)
}

pub fn send(cmd: Cmd) {
    if let Some(feed) = FEED.get() {
        let _ = feed.asks.send(Ask::Control(cmd));
    }
}

// Las apps publican el título antes que la imagen: recién cambiado el tema se vuelve a leer por un rato.
const COVER_WAIT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Cover {
    track: (String, String, i32),
    since: Option<Instant>,
    reads: u8,
    pixels: Option<Arc<Vec<u32>>>,
}

impl Cover {
    fn of(&mut self, track: (String, String, i32), now: Instant, load: impl FnOnce() -> Option<Vec<u32>>) -> Option<Arc<Vec<u32>>> {
        if self.track != track {
            *self = Cover { track, ..Default::default() };
        }
        // se lee solo con la isla abierta: las primeras lecturas valen aunque el rato ya haya pasado
        if now - *self.since.get_or_insert(now) < COVER_WAIT || self.reads < 3 {
            self.reads = self.reads.saturating_add(1);
            if let Some(pixels) = load() {
                self.pixels = Some(Arc::new(pixels));
            }
        }
        self.pixels.clone()
    }
}

fn session() -> Option<Session> {
    finished(&Manager::RequestAsync().ok()?).ok()?.GetCurrentSession().ok()
}

fn read(cover: &mut Cover, side: i32) -> Option<Media> {
    let session = session()?;
    let info = finished(&session.TryGetMediaPropertiesAsync().ok()?).ok()?;
    let title = info.Title().ok()?.to_string();
    if title.is_empty() {
        return None;
    }
    let artist = info.Artist().map(|a| a.to_string()).unwrap_or_default();
    let playing = session.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|s| s == Status::Playing);
    let cover = cover.of((title.clone(), artist.clone(), side), Instant::now(), || info.Thumbnail().ok().and_then(|t| thumbnail(&t, side)));
    Some(Media { title, artist, playing, cover })
}

fn thumbnail(image: &IRandomAccessStreamReference, side: i32) -> Option<Vec<u32>> {
    let stream = finished(&image.OpenReadAsync().ok()?).ok()?;
    let size = stream.Size().ok().filter(|n| (1..=crate::center_images::FILE_BYTES).contains(n))?;
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let got = finished(&reader.LoadAsync(size as u32).ok()?.cast::<windows::Foundation::IAsyncOperation<u32>>().ok()?).ok()?;
    let mut bytes = vec![0; got as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    unsafe { crate::center_images::load_bytes(&bytes, side, side) }
}

fn control(cmd: Cmd) {
    let Some(s) = session() else { return };
    let _ = match cmd {
        Cmd::Prev => s.TrySkipPreviousAsync(),
        Cmd::Toggle => s.TryTogglePlayPauseAsync(),
        Cmd::Next => s.TrySkipNextAsync(),
    }
    .map(drop);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    const WAIT: Duration = Duration::from_secs(5);

    fn song(title: &str) -> Media {
        Media { title: title.into(), artist: String::new(), playing: true, cover: None }
    }

    #[test]
    fn a_slow_player_never_holds_the_caller_and_reads_do_not_pile_up() {
        let (release, gate) = channel::<()>();
        let (started, starts) = channel();
        let (told, changes) = channel();
        let (pressed, presses) = channel();
        let feed = Feed::spawn(
            move |_| {
                started.send(()).unwrap();
                gate.recv().unwrap();
                Some(song("uno"))
            },
            move |cmd| pressed.send(cmd).unwrap(),
            move || told.send(()).unwrap(),
        );
        let begin = Instant::now();
        for _ in 0..50 {
            assert_eq!(feed.current(34), None);
        }
        assert!(begin.elapsed() < Duration::from_secs(1));
        feed.asks.send(Ask::Control(Cmd::Next)).unwrap();
        release.send(()).unwrap();
        changes.recv_timeout(WAIT).unwrap();
        assert_eq!(presses.recv_timeout(WAIT), Ok(Cmd::Next));
        assert_eq!(starts.try_iter().count(), 1);
        assert_eq!(feed.current(34), Some(song("uno")));
        release.send(()).unwrap();
        starts.recv_timeout(WAIT).unwrap();
        assert!(changes.recv_timeout(Duration::from_millis(100)).is_err(), "sin cambios no se repinta");
    }

    #[test]
    fn a_new_track_drops_the_old_cover_and_stops_asking_after_a_few_seconds() {
        let mut cover = Cover::default();
        let track = |t: &str| (t.to_string(), String::new(), 34);
        let start = Instant::now();
        let mut asked = 0;
        let mut of = |t: &str, secs: u64, image: Option<u32>| {
            cover.of(track(t), start + Duration::from_secs(secs), || {
                asked += 1;
                image.map(|p| vec![p])
            })
        };
        assert_eq!(of("uno", 0, Some(1)), Some(Arc::new(vec![1])));
        assert_eq!(of("dos", 9, None), None);
        assert_eq!(of("dos", 13, Some(2)), Some(Arc::new(vec![2])));
        assert_eq!(of("dos", 13, None), Some(Arc::new(vec![2])));
        assert_eq!(of("dos", 14, Some(3)), Some(Arc::new(vec![2])));
        assert_eq!(of("tres", 20, None), None);
        assert_eq!(of("tres", 90, Some(4)), Some(Arc::new(vec![4])), "la isla se volvió a abrir más tarde");
        assert_eq!(asked, 6);
    }
}
