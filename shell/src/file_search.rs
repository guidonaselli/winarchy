// Archivos por nombre desde el servicio de índice, en su propio hilo. Solo importa el último pedido: uno nuevo descarta al anterior.
use index_client::{Reply, Request};
use std::sync::{Condvar, Mutex};
use std::time::Duration;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

const LIMIT: u16 = 60;
const LATE: Duration = Duration::from_millis(1500);
// un disco que todavía se lee: se repite la búsqueda para que lo que falta aparezca solo
const AGAIN: Duration = Duration::from_secs(1);
const REPEATS: u32 = 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    pub folder: String,
    pub is_folder: bool,
}

impl Found {
    pub fn path(&self) -> String {
        format!("{}{}{}", self.folder, if self.folder.is_empty() || self.folder.ends_with('\\') { "" } else { "\\" }, self.name)
    }
}

pub struct Answer {
    pub text: String,
    // None: el servicio no está o no contestó
    pub found: Option<Vec<Found>>,
    // falso: algún disco todavía se está leyendo y puede faltar algo
    pub done: bool,
    // algún disco no se pudo leer: lo suyo no va a aparecer
    pub unread: bool,
}

struct Asked {
    text: Mutex<Option<String>>,
    wake: Condvar,
}

impl Asked {
    const fn new() -> Self {
        Self { text: Mutex::new(None), wake: Condvar::new() }
    }

    fn set(&self, text: &str) {
        *self.text.lock().unwrap() = Some(text.to_owned());
        self.wake.notify_one();
    }
}

static ASKED: Asked = Asked::new();

pub fn ask(text: &str) {
    ASKED.set(text);
}

// El menú se cerró o ya no busca: nada de repetir.
pub fn forget() {
    ask("");
}

pub fn start(deliver: Box<dyn Fn(Answer) + Send>) {
    std::thread::spawn(move || {
        // los íconos por tipo se cargan en este hilo, que no atiende mensajes
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        run(&ASKED, &|text| index_client::ask(&Request::Search { text: text.to_owned(), folder: String::new(), limit: LIMIT }, LATE).ok(), &*deliver)
    });
}

fn run(inbox: &Asked, search: &dyn Fn(&str) -> Option<Reply>, deliver: &dyn Fn(Answer)) -> ! {
    let mut again: Option<(String, u32)> = None;
    loop {
        let mut asked = inbox.text.lock().unwrap();
        while asked.is_none() {
            let Some((_, _)) = again else {
                asked = inbox.wake.wait(asked).unwrap();
                continue;
            };
            let (guard, late) = inbox.wake.wait_timeout(asked, AGAIN).unwrap();
            asked = guard;
            if late.timed_out() {
                break;
            }
        }
        let (text, left) = match (asked.take(), again.take()) {
            (Some(text), _) => (text, REPEATS),
            (None, Some((text, left))) => (text, left - 1),
            (None, None) => continue,
        };
        drop(asked);
        if text.trim().is_empty() {
            continue;
        }
        let answer = answer(&text, search(&text));
        if inbox.text.lock().unwrap().is_some() {
            continue;
        }
        if answer.found.is_some() && !answer.done && left > 0 {
            again = Some((text, left));
        }
        deliver(answer);
    }
}

fn answer(text: &str, reply: Option<Reply>) -> Answer {
    // un nombre inválido en Unicode no se podría abrir por texto: se muestra igual, abrirlo avisa
    let string = |units: &[u16]| String::from_utf16_lossy(units);
    let (found, done, unread) = match reply {
        Some(Reply::Rows { rows, complete, unread }) => {
            (Some(rows.iter().map(|r| Found { name: string(&r.name), folder: string(&r.folder), is_folder: r.is_folder }).collect()), complete, unread)
        }
        _ => (None, true, false),
    };
    Answer { text: text.to_owned(), found, done, unread }
}

#[cfg(test)]
mod tests {
    use super::*;
    use index_client::Row;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::channel;

    fn rows(names: &[&str], complete: bool) -> Option<Reply> {
        let wide = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        Some(Reply::Rows { rows: names.iter().map(|n| Row { folder: wide(r"D:\Mis cosas"), name: wide(n), is_folder: false }).collect(), complete, unread: names == ["broken"] })
    }

    #[test]
    fn only_the_last_question_is_answered_and_a_disk_being_read_is_asked_again() {
        let (tx, rx) = channel();
        let (started_tx, started) = channel();
        let (finish, finished) = channel();
        static INBOX: Asked = Asked::new();
        std::thread::spawn(move || {
            let reads = AtomicUsize::new(0);
            run(
                &INBOX,
                &|text| {
                    started_tx.send(text.to_owned()).unwrap();
                    match text {
                        "slow" => {
                            finished.recv().unwrap();
                            rows(&["slow.txt"], true)
                        }
                        "reading" => rows(&["año.txt"], reads.fetch_add(1, Ordering::Relaxed) > 0),
                        "endless" => rows(&[], false),
                        "down" => None,
                        "outside" => Some(Reply::NotCovered),
                        _ => rows(&[text], true),
                    }
                },
                &|a| tx.send(a).unwrap(),
            );
        });
        let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
        INBOX.set("slow");
        started.recv().unwrap();
        for text in ["p", "pr", "pre"] {
            INBOX.set(text);
        }
        finish.send(()).unwrap();
        assert_eq!(next().text, "pre");

        INBOX.set("reading");
        let (first, second) = (next(), next());
        assert_eq!((first.done, second.done), (false, true));
        assert_eq!(first.found.unwrap()[0].path(), r"D:\Mis cosas\año.txt");

        for text in ["down", "outside"] {
            INBOX.set(text);
            assert!(next().found.is_none());
        }
        INBOX.set("broken");
        let broken = next();
        assert!(broken.done && broken.unread, "a disk that failed is not one being read");
        INBOX.set("endless");
        assert!(!next().done);
        INBOX.set("");
        assert!(rx.recv_timeout(AGAIN * 2).is_err(), "closing the menu stops the repeats");
    }
}
