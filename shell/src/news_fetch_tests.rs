use super::*;
use crate::news_model::{Item, Topic};
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::time::{Duration, Instant};

const FEED: &str = "<rss><item><title>Hola</title><link>https://a.test/1</link></item></rss>";

// Contesta `answers` en orden, una por conexión, y devuelve los pedidos recibidos.
fn server(answers: Vec<Vec<u8>>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/feed", listener.local_addr().unwrap());
    let served = std::thread::spawn(move || {
        answers
            .into_iter()
            .map(|answer| {
                let (mut stream, _) = listener.accept().unwrap();
                let head: Vec<String> = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                let _ = stream.write_all(&answer);
                head.join("\n")
            })
            .collect()
    });
    (url, served)
}

fn http(status: &str, headers: &str, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
}

#[test]
fn every_answer_of_a_site_ends_well() {
    let (url, served) = server(vec![
        http("200 OK", "ETag: \"a\\b\"\r\nLast-Modified: Wed, 23 Dec 2026 01:08:35 GMT\r\n", FEED),
        http("200 OK", "ETag: \"abc\"\r\n", FEED),
        http("304 Not Modified", "", ""),
        http("429 Too Many Requests", "Retry-After: 100\r\n", "<rss></rss>"),
        http("200 OK", "", ""),
        http("302 Found", "Location: file:///C:/Windows/win.ini\r\n", ""),
    ]);
    let ask = |condition: &str| download(&url, condition, "=http");
    assert_eq!(ask(""), Answer::Fresh { body: FEED.into(), validator: "If-Modified-Since: Wed, 23 Dec 2026 01:08:35 GMT".into() });
    assert_eq!(ask("If-Modified-Since: x"), Answer::Fresh { body: FEED.into(), validator: "If-None-Match: \"abc\"".into() });
    assert_eq!(ask("If-None-Match: \"abc\""), Answer::Same);
    assert_eq!(ask(""), Answer::Failed);
    assert_eq!(ask(""), Answer::Fresh { body: String::new(), validator: String::new() });
    assert_eq!(ask(""), Answer::Failed, "una redirección a un archivo no se sigue");
    let heads = served.join().unwrap();
    assert!(!heads[0].contains("If-") && heads[2].contains("If-None-Match: \"abc\""), "{heads:?}");
    assert!(heads.iter().all(|h| !h.to_lowercase().contains("winarchy")), "{heads:?}");
}

#[test]
fn a_dead_or_endless_site_is_a_failure() {
    assert_eq!(download("http://127.0.0.1:1/x", "", "=http"), Answer::Failed);
    assert_eq!(download("http://127.0.0.1:1/x", "", "=https"), Answer::Failed);
    let (url, served) = server(vec![http("200 OK", "", &"x".repeat(5_000_000))]);
    assert_eq!(download(&url, "", "=http"), Answer::Failed);
    served.join().unwrap();
    // sin largo declarado solo lo frena el tope propio
    let mut endless = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
    endless.resize(20_000_000, b'x');
    let (url, served) = server(vec![endless]);
    assert_eq!(download(&url, "", "=http"), Answer::Failed);
    served.join().unwrap();
}

#[test]
fn a_failure_keeps_what_there_was() {
    let mut feed = Feed::default();
    apply(&mut feed, Answer::Fresh { body: FEED.into(), validator: "v".into() }, 100);
    assert_eq!((feed.items.len(), feed.updated, feed.failures, feed.validator.as_str()), (1, 100, 0, "v"));
    apply(&mut feed, Answer::Failed, 200);
    apply(&mut feed, Answer::Fresh { body: "<html>login</html>".into(), validator: "otro".into() }, 300);
    assert_eq!((feed.items.len(), feed.updated, feed.tried, feed.failures, feed.validator.as_str()), (1, 100, 300, 2, "v"));
    apply(&mut feed, Answer::Same, 400);
    assert_eq!((feed.items.len(), feed.updated, feed.failures, feed.validator.as_str()), (1, 400, 0, "v"));
}

#[test]
fn old_encodings_are_read() {
    assert_eq!(text_of(b"<?xml encoding=\"ISO-8859-1\"?>\xf1"), "<?xml encoding=\"ISO-8859-1\"?>ñ");
    assert_eq!(text_of("ñ".as_bytes()), "ñ");
    assert_eq!(text_of(b"<?xml encoding=\"windows-1252\"?>\x93a\x94 \x97"), "<?xml encoding=\"windows-1252\"?>“a” —");
}

#[test]
fn a_refresh_saves_and_the_next_start_reads_it() {
    static CHANGES: AtomicUsize = AtomicUsize::new(0);
    let _turn = crate::pipe::TEST_GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("winarchy-news-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(cache_path(&dir), "{roto").unwrap();
    *STORE.lock().unwrap() = None;
    let (url, served) = server(vec![http("200 OK", "", FEED)]);
    let source = |id: &str, scope: &str| Source { id: id.into(), name: id.into(), url: url.clone(), scope: scope.into(), topic: Topic::World, added: false };
    let sources = [source("a", "INT"), source("otro", "AR")];
    with_store(&dir, |s| s.feeds.insert("ido".into(), Feed::default()));
    refresh(&dir, &sources, "INT", false, "=http", || {
        CHANGES.fetch_add(1, Ordering::Relaxed);
    });
    let start = Instant::now();
    while busy() && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(served.join().unwrap().len(), 1);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(CHANGES.load(Ordering::Relaxed), 2);
    // al día: no vuelve a pedir
    refresh(&dir, &sources, "INT", false, "=http", || panic!("no había nada que pedir"));
    assert!(!busy());

    let url = |n: usize| format!("https://a.test/{n}");
    mark(&dir, &(0..READ_KEPT + 5).map(url).collect::<Vec<_>>(), true);
    mark(&dir, &[url(7)], false);
    *STORE.lock().unwrap() = None;
    with_store(&dir, |s| {
        assert_eq!(s.feeds.keys().collect::<Vec<_>>(), ["a"], "una fuente que ya no está se olvida");
        assert_eq!(s.feeds["a"].items, [Item { title: "Hola".into(), url: "https://a.test/1".into(), ..s.feeds["a"].items[0].clone() }]);
        assert_eq!((s.read.len(), s.read[0].as_str()), (READ_KEPT - 1, "https://a.test/5"));
        assert!(!s.read.contains(&url(7)));
    });
    *STORE.lock().unwrap() = None;
    std::fs::remove_dir_all(&dir).unwrap();
}

// Contra los sitios de verdad: `cargo test every_shipped_source -- --ignored --nocapture`.
#[test]
#[ignore]
fn every_shipped_source_answers_and_then_says_nothing_changed() {
    let mut bad = Vec::new();
    for source in crate::news_model::catalog(&serde_json::Value::Null) {
        let mut feed = Feed::default();
        apply(&mut feed, download(&source.url, "", "=https"), unix_now());
        let again = download(&source.url, &feed.validator, "=https");
        println!("{:18} {:3} notas  {:?}  {}", source.id, feed.items.len(), std::mem::discriminant(&again), feed.items.first().map_or("", |i| &i.title));
        if feed.items.is_empty() {
            bad.push(source.id);
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}
