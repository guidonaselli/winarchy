// Historial del portapapeles de Windows. Cada pedido va en su hilo, porque el servicio puede tardar.
// Lo copiado no se guarda ni va a un log: vive en las filas mientras el menú está abierto.
use crate::i18n::{t, K};
use crate::launcher_model::{Entry, Verb};
use crate::system::finished;
use std::time::{Duration, Instant};
use windows::ApplicationModel::DataTransfer::{Clipboard, ClipboardHistoryItem, ClipboardHistoryItemsResultStatus as Status, SetHistoryItemAsContentStatus, StandardDataFormats};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

const MAX_CHARS: usize = 200;
const READ_FOR: Duration = Duration::from_secs(3);

enum History {
    Off,
    Failed,
    // id y contenido; `None` es una imagen
    Items(Vec<(String, Option<String>)>),
}

fn in_background(work: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        work();
        CoUninitialize();
    });
}

pub fn list(then: impl FnOnce(Vec<Entry>) + Send + 'static) {
    in_background(move || then(rows(read().unwrap_or(History::Failed))));
}

pub fn restore(id: String, then: impl FnOnce(bool) + Send + 'static) {
    in_background(move || then(put_back(&id).unwrap_or(false)));
}

fn items() -> windows::core::Result<Result<Vec<ClipboardHistoryItem>, Status>> {
    let found = finished(&Clipboard::GetHistoryItemsAsync()?)?;
    match found.Status()? {
        Status::Success => Ok(Ok(found.Items()?.into_iter().collect())),
        other => Ok(Err(other)),
    }
}

fn read() -> windows::core::Result<History> {
    let from = Instant::now();
    let items = match items()? {
        Ok(items) => items,
        Err(Status::ClipboardHistoryDisabled) => return Ok(History::Off),
        Err(_) => return Ok(History::Failed),
    };
    let content = |item: &ClipboardHistoryItem| -> windows::core::Result<Option<(String, Option<String>)>> {
        let (id, content) = (item.Id()?.to_string(), item.Content()?);
        if content.Contains(&StandardDataFormats::Text()?)? {
            return Ok(Some((id, Some(finished(&content.GetTextAsync()?)?.to_string()))));
        }
        Ok(content.Contains(&StandardDataFormats::Bitmap()?)?.then_some((id, None)))
    };
    // uno que no se puede leer no tapa a los demás, pero entre todos tienen un tope
    let found: Vec<_> = items.iter().take_while(|_| from.elapsed() < READ_FOR).filter_map(|item| content(item).ok().flatten()).collect();
    Ok(if found.is_empty() && !items.is_empty() { History::Failed } else { History::Items(found) })
}

fn put_back(id: &str) -> windows::core::Result<bool> {
    let Ok(items) = items()? else { return Ok(false) };
    let Some(item) = items.iter().find(|i| i.Id().is_ok_and(|found| found == id)) else { return Ok(false) };
    Ok(Clipboard::SetHistoryItemAsContent(item)? == SetHistoryItemAsContentStatus::Success)
}

fn one_line(text: &str) -> String {
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
        if line.chars().count() > MAX_CHARS {
            return line.chars().take(MAX_CHARS).chain(['…']).collect();
        }
    }
    line
}

fn rows(history: History) -> Vec<Entry> {
    let says = |k: K| Entry { text: t(k).into(), header: true, ..Default::default() };
    let items = match history {
        History::Off => return vec![says(K::ClipOff), Entry { text: t(K::ClipTurnOn).into(), ic: 0xE713, open: "ms-settings:clipboard".into(), ..Default::default() }],
        History::Failed => return vec![says(K::ClipFailed)],
        History::Items(items) => items,
    };
    let rows: Vec<Entry> = items
        .into_iter()
        .filter_map(|(id, text)| {
            let (text, ic) = match text {
                Some(text) => (one_line(&text), 0xE8C8),
                None => (t(K::ClipImage).into(), 0xE91B),
            };
            (!text.is_empty()).then(|| Entry { text, ic, open: id, verb: Some(Verb::Paste), ..Default::default() })
        })
        .collect();
    if rows.is_empty() { vec![says(K::ClipEmpty)] } else { rows }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_things_become_one_line_rows_that_paste() {
        let item = |id: &str, text: Option<&str>| (id.to_string(), text.map(str::to_string));
        let rows = rows(History::Items(vec![item("a", Some("  let x = 1;\r\n\tlet y;")), item("b", None), item("c", Some(" \n"))]));
        assert_eq!(rows.iter().map(|r| (r.text.as_str(), r.open.as_str(), r.verb)).collect::<Vec<_>>(), [("let x = 1; let y;", "a", Some(Verb::Paste)), (t(K::ClipImage), "b", Some(Verb::Paste))]);
        assert_eq!(one_line(&"x".repeat(5000)).chars().count(), MAX_CHARS + 1);
    }

    #[test]
    fn without_history_it_says_why_and_offers_only_settings() {
        let off = rows(History::Off);
        assert_eq!(off.iter().map(|r| (r.header, r.open.as_str(), r.verb)).collect::<Vec<_>>(), [(true, "", None), (false, "ms-settings:clipboard", None)]);
        for history in [History::Failed, History::Items(Vec::new())] {
            assert_eq!(rows(history).iter().map(|r| r.header).collect::<Vec<_>>(), [true]);
        }
    }

    #[test]
    #[ignore = "reads this PC's clipboard history; prints only how many items it has"]
    fn this_machine_history() {
        // una de cada tantas lecturas no volvía nunca
        for _ in 0..40 {
            let (tx, rx) = std::sync::mpsc::channel();
            let from = std::time::Instant::now();
            list(move |rows| tx.send(rows).unwrap());
            let rows = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
            println!("{} items, header: {:?}, {} ms", rows.len(), rows.iter().find(|r| r.header).map(|r| &r.text), from.elapsed().as_millis());
        }
    }

    #[test]
    #[ignore = "puts back the newest item of this PC's clipboard history, which is normally what is already copied"]
    fn this_machine_puts_an_item_back() {
        let (tx, rx) = std::sync::mpsc::channel();
        list(move |rows| tx.send(rows).unwrap());
        let newest = rx.recv().unwrap().into_iter().find(|r| r.verb == Some(Verb::Paste)).expect("nothing copied");
        for (id, expected) in [("no-such-id".to_string(), false), (newest.open, true)] {
            let (tx, rx) = std::sync::mpsc::channel();
            restore(id, move |done| tx.send(done).unwrap());
            assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap(), expected);
        }
    }
}
