// Feed ICS de solo lectura (p. ej. la "dirección secreta en formato iCal" de Google Calendar).
// Una serie se expande en la hora de reloj de su zona y cada fecha se pasa a la de la máquina.

use crate::calendar::{civil_from_days, days_from_civil, days_in_month, nth_weekday, weekday, MIN_DAY};
use crate::zone;
use std::collections::{BTreeMap, BTreeSet};
use std::os::windows::process::CommandExt;
use std::sync::Mutex;
use std::time::Duration;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_STEPS: i64 = 4000;

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub title: String,
    // Enlace `https` de la reunión, si el evento trae uno.
    pub join: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Debug)]
struct Rule {
    freq: Freq,
    interval: i64,
    count: Option<u32>,
    until: Option<i64>,
    // (ordinal, día de la semana con lunes = 0); ordinal 0 = sin ordinal.
    byday: Vec<(i32, u32)>,
    bymonth: Vec<u32>,
    // Negativo: desde el final (del mes, o del conjunto del período en `bysetpos`).
    bymonthday: Vec<i32>,
    bysetpos: Vec<i32>,
}

#[derive(Clone, Debug)]
struct Raw {
    uid: String,
    // Zona en la que están `start` y `end`; None en los de día entero, que no se convierten.
    zone: Option<String>,
    // Hora de reloj en `zone`.
    start: i64,
    end: i64,
    all_day: bool,
    title: String,
    // El de menor prioridad (número) gana: conferencia, lugar, descripción.
    join: Option<(u8, String)>,
    rule: Option<Rule>,
    // Instantes UTC (fecha, en los de día entero).
    exdates: Vec<i64>,
    is_override: bool,
}

#[derive(Clone, Default, Debug)]
pub struct Feed {
    local: String,
    raw: Vec<Raw>,
    // Instancias de una serie que otro VEVENT (RECURRENCE-ID) movió o canceló.
    overridden: BTreeSet<(String, i64)>,
}

// Los eventos ya expandidos: la interfaz solo filtra.
#[derive(Default)]
pub struct Agenda(Vec<Event>);

// shortcut: el panel muestra un año hacia atrás y dos hacia adelante, ampliar si alguien navega más lejos.
const PAST: i64 = 366 * MIN_DAY;
const AHEAD: i64 = 732 * MIN_DAY;

pub static FEED: Mutex<Agenda> = Mutex::new(Agenda(Vec::new()));

fn touches(e: &Event, from: i64, to: i64) -> bool {
    e.start < to && e.end.max(e.start + 1) > from
}

impl Agenda {
    // Eventos que tocan [from, to), ordenados por inicio.
    pub fn occurrences(&self, from: i64, to: i64) -> Vec<Event> {
        self.0.iter().filter(|e| touches(e, from, to)).cloned().collect()
    }

    fn expand(feeds: &BTreeMap<String, Feed>, now: i64) -> Agenda {
        let mut events: Vec<Event> = feeds.values().flat_map(|f| f.occurrences(now - PAST, now + AHEAD)).collect();
        events.sort_by(|a, b| (a.start, &a.title).cmp(&(b.start, &b.title)));
        Agenda(events)
    }
}

// Baja cada calendario; el que falla (caído, página de login) conserva lo último que tuvo. Devuelve cuántos bajaron.
fn refresh(feeds: &mut BTreeMap<String, Feed>, urls: &[String], local: &str, fetch: impl Fn(&str) -> Option<String>) -> usize {
    feeds.retain(|url, _| urls.contains(url));
    let mut fresh = 0;
    for url in urls {
        if let Some(body) = fetch(url).filter(|b| b.contains("BEGIN:VCALENDAR")) {
            feeds.insert(url.clone(), Feed::parse(&body, local));
            fresh += 1;
        }
    }
    fresh
}

fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        match (line.strip_prefix([' ', '\t']), out.last_mut()) {
            (Some(rest), Some(prev)) => prev.push_str(rest),
            _ => out.push(line.to_string()),
        }
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("\\n", " ").replace("\\N", " ").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\")
}

// Una fecha del feed: minutos en su propio reloj y la zona de ese reloj (None: solo fecha).
struct Stamp {
    at: i64,
    zone: Option<String>,
}

impl Stamp {
    fn utc(&self) -> i64 {
        self.zone.as_deref().map_or(self.at, |z| zone::utc(z, self.at))
    }
}

// "20261108T130000Z" / "20261108T130000" (con TZID o flotante) / "20261108".
fn parse_dt(value: &str, tzid: Option<&str>, local: &str) -> Option<Stamp> {
    let v = value.trim();
    let num = |a: usize, b: usize| v.get(a..b)?.parse::<u32>().ok();
    let day = days_from_civil(v.get(0..4)?.parse().ok()?, num(4, 6)?, num(6, 8)?);
    if v.len() == 8 {
        return Some(Stamp { at: day * MIN_DAY, zone: None });
    }
    let at = day * MIN_DAY + num(9, 11)? as i64 * 60 + num(11, 13)? as i64;
    // Un TZID desconocido queda como hora local.
    let zone = if v.ends_with('Z') { "Etc/UTC".into() } else { tzid.and_then(zone::resolve).unwrap_or_else(|| local.into()) };
    Some(Stamp { at, zone: Some(zone) })
}

const MEETING_HOSTS: [&str; 7] = ["meet.google.com", "zoom.us", "teams.microsoft.com", "teams.live.com", "webex.com", "whereby.com", "meet.jit.si"];

// Primer enlace `https` del texto; con `known`, solo de un servicio de reuniones.
fn https_link(text: &str, known: bool) -> Option<String> {
    text.match_indices("https://").find_map(|(at, scheme)| {
        let url = text[at..].split(|c: char| c.is_whitespace() || c.is_control() || "<>\"'\\".contains(c)).next()?;
        let url = url.trim_end_matches(['.', ',', ';', ':', ')', ']', '}']).replace("&amp;", "&");
        let host = url[scheme.len()..].split(['/', '?', '#']).next()?.to_ascii_lowercase();
        let meeting = MEETING_HOSTS.iter().any(|m| host == *m || host.ends_with(&format!(".{m}")));
        (!host.is_empty() && !host.contains('@') && (!known || meeting)).then_some(url)
    })
}

// Nombre, TZID y valor de una línea; los parámetros entre comillas pueden llevar ':' y ';'.
fn property(line: &str) -> Option<(&str, Option<&str>, &str)> {
    let mut quoted = false;
    let colon = line.find(|c| {
        quoted ^= c == '"';
        c == ':' && !quoted
    })?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let mut params = head.split(';');
    let name = params.next()?;
    Some((name, params.find_map(|p| p.strip_prefix("TZID=")), value))
}

fn parse_rule(value: &str, series: Option<&str>, local: &str) -> Option<Rule> {
    let mut rule = Rule { freq: Freq::Daily, interval: 1, count: None, until: None, byday: Vec::new(), bymonth: Vec::new(), bymonthday: Vec::new(), bysetpos: Vec::new() };
    let mut has_freq = false;
    for part in value.split(';') {
        let (k, v) = part.split_once('=')?;
        match k {
            "FREQ" => {
                rule.freq = match v {
                    "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly,
                    "MONTHLY" => Freq::Monthly,
                    "YEARLY" => Freq::Yearly,
                    _ => return None,
                };
                has_freq = true;
            }
            "INTERVAL" => rule.interval = v.parse::<i64>().ok()?.clamp(1, 1000),
            "COUNT" => rule.count = v.parse().ok(),
            // UNTIL se guarda en el reloj de la serie, donde se expande.
            "UNTIL" => {
                rule.until = parse_dt(v, series, local).map(|u| match (&u.zone, series) {
                    (None, _) => u.at + MIN_DAY - 1,
                    (Some(_), Some(z)) => zone::clock(z, u.utc()),
                    (Some(_), None) => u.at,
                })
            }
            "BYDAY" => {
                rule.byday = v
                    .split(',')
                    .filter_map(|d| {
                        let (n, code) = d.split_at(d.len().checked_sub(2).filter(|i| d.is_char_boundary(*i))?);
                        let wd = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].iter().position(|c| *c == code)? as u32;
                        Some((if n.is_empty() { 0 } else { n.parse().ok()? }, wd))
                    })
                    .collect();
            }
            "BYMONTH" => rule.bymonth = numbers(v)?,
            "BYMONTHDAY" => rule.bymonthday = numbers(v)?,
            "BYSETPOS" => rule.bysetpos = numbers(v)?,
            "BYYEARDAY" | "BYWEEKNO" => return None,
            _ => {}
        }
    }
    // Combinaciones sin soporte: queda solo la primera fecha, no una inventada.
    let filtered = !rule.bymonth.is_empty() || !rule.bymonthday.is_empty() || !rule.bysetpos.is_empty();
    let unsupported = match rule.freq {
        Freq::Daily | Freq::Weekly => filtered,
        Freq::Yearly => !rule.byday.is_empty() && rule.bymonth.is_empty(),
        Freq::Monthly => false,
    };
    (has_freq && !unsupported).then_some(rule)
}

fn numbers<T: std::str::FromStr + Ord>(list: &str) -> Option<Vec<T>> {
    let mut out = list.split(',').map(|n| n.parse().ok()).collect::<Option<Vec<T>>>()?;
    out.sort_unstable();
    Some(out)
}

// Días del mes que elige la regla; `d0` es el día de DTSTART.
fn month_days(rule: &Rule, y: i64, m: u32, d0: u32) -> Vec<i64> {
    let dim = days_in_month(y, m);
    let in_byday = |d: u32| {
        let wd = weekday(days_from_civil(y, m, d));
        rule.byday.iter().any(|&(ord, w)| w == wd && (ord == 0 || nth_weekday(y, m, ord, w) == Some(d)))
    };
    let days: Vec<u32> = if !rule.bymonthday.is_empty() {
        let day = |n: i32| if n < 0 { dim as i32 + 1 + n } else { n };
        rule.bymonthday.iter().map(|&n| day(n)).filter(|d| (1..=dim as i32).contains(d)).map(|d| d as u32).filter(|d| rule.byday.is_empty() || in_byday(*d)).collect()
    } else if !rule.byday.is_empty() {
        (1..=dim).filter(|d| in_byday(*d)).collect()
    } else {
        (d0 <= dim).then_some(d0).into_iter().collect()
    };
    days.into_iter().map(|d| days_from_civil(y, m, d)).collect()
}

impl Feed {
    // `local`: zona IANA de la máquina.
    pub fn parse(text: &str, local: &str) -> Feed {
        let mut feed = Feed { local: local.into(), ..Feed::default() };
        // RRULE, EXDATE y RECURRENCE-ID se leen al cerrar: dependen de DTSTART, que puede venir después.
        let mut cur: Option<(Raw, bool, Option<i64>, Option<String>)> = None;
        for line in unfold(text) {
            if line == "BEGIN:VEVENT" {
                cur = Some((Raw { uid: String::new(), zone: None, start: 0, end: 0, all_day: false, title: String::new(), join: None, rule: None, exdates: Vec::new(), is_override: false }, false, None, None));
                continue;
            }
            if line == "END:VEVENT" {
                if let Some((mut raw, cancelled, rid, rule)) = cur.take() {
                    raw.rule = rule.and_then(|r| parse_rule(&r, raw.zone.as_deref(), local));
                    if let Some(rid) = rid {
                        feed.overridden.insert((raw.uid.clone(), rid));
                        raw.is_override = true;
                    }
                    if !cancelled && raw.start != 0 {
                        if raw.end <= raw.start {
                            raw.end = raw.start + if raw.all_day { MIN_DAY } else { 0 };
                        }
                        feed.raw.push(raw);
                    }
                }
                continue;
            }
            let Some((raw, cancelled, rid, rule)) = cur.as_mut() else { continue };
            let Some((name, tzid, value)) = property(&line) else { continue };
            let link = match name {
                "X-GOOGLE-CONFERENCE" => https_link(value, false).map(|u| (0, u)),
                "LOCATION" => https_link(&unescape(value), false).map(|u| (1, u)),
                "DESCRIPTION" => https_link(&unescape(value), true).map(|u| (2, u)),
                _ => None,
            };
            if let Some(link) = link.filter(|l| raw.join.as_ref().is_none_or(|j| l.0 < j.0)) {
                raw.join = Some(link);
            }
            match name {
                "UID" => raw.uid = value.to_string(),
                "SUMMARY" => raw.title = unescape(value),
                "STATUS" => *cancelled = value.eq_ignore_ascii_case("CANCELLED"),
                "DTSTART" => {
                    if let Some(s) = parse_dt(value, tzid, local) {
                        // DTEND pudo llegar antes, ya en UTC.
                        if raw.end != 0 {
                            raw.end = s.zone.as_deref().map_or(raw.end, |z| zone::clock(z, raw.end));
                        }
                        (raw.start, raw.all_day, raw.zone) = (s.at, s.zone.is_none(), s.zone);
                    }
                }
                "DTEND" => {
                    // En el reloj de DTSTART, para que la duración sea la real.
                    raw.end = parse_dt(value, tzid, local).map_or(0, |e| raw.zone.as_deref().map_or_else(|| e.utc(), |z| zone::clock(z, e.utc())));
                }
                "RRULE" => *rule = Some(value.to_string()),
                "RECURRENCE-ID" => *rid = parse_dt(value, tzid, local).map(|d| d.utc()),
                "EXDATE" => raw.exdates.extend(value.split(',').filter_map(|v| parse_dt(v, tzid, local)).map(|d| d.utc())),
                _ => {}
            }
        }
        feed
    }

    // Eventos del feed; una serie cuenta una vez.
    pub fn len(&self) -> usize {
        self.raw.len()
    }

    // Eventos que tocan [from, to) en hora de la máquina, ordenados por inicio.
    pub fn occurrences(&self, from: i64, to: i64) -> Vec<Event> {
        let mut out = Vec::new();
        for r in &self.raw {
            let dur = r.end - r.start;
            let starts = match &r.rule {
                // Dos días de margen: ninguna zona se aleja más de 26 h de otra.
                Some(rule) => rule_starts(r.start, rule, from - 2 * MIN_DAY, to + 2 * MIN_DAY),
                None => vec![r.start],
            };
            for wall in starts {
                let (key, s, end) = match &r.zone {
                    Some(z) => {
                        let utc = zone::utc(z, wall);
                        (utc, zone::clock(&self.local, utc), zone::clock(&self.local, utc + dur))
                    }
                    None => (wall, wall, wall + dur),
                };
                if s < to && end.max(s + 1) > from && !r.exdates.contains(&key) && (r.is_override || !self.overridden.contains(&(r.uid.clone(), key))) {
                    out.push(Event { start: s, end, all_day: r.all_day, title: r.title.clone(), join: r.join.as_ref().map(|j| j.1.clone()) });
                }
            }
        }
        out.sort_by_key(|e| (e.start, e.title.clone()));
        out
    }
}

fn rule_starts(start: i64, rule: &Rule, from: i64, to: i64) -> Vec<i64> {
    let (base, tod) = (start.div_euclid(MIN_DAY), start.rem_euclid(MIN_DAY));
    let (y0, m0, d0) = civil_from_days(base);
    let (mut out, mut n) = (Vec::new(), 0u32);
    // Sin COUNT no hace falta contar desde el inicio: se arranca una vuelta antes de `from`.
    let unit = rule.interval * if rule.freq == Freq::Weekly { 7 } else { 1 };
    let k0 = if rule.count.is_none() && matches!(rule.freq, Freq::Daily | Freq::Weekly) { ((from.div_euclid(MIN_DAY) - base) / unit - 1).max(0) } else { 0 };
    for k in k0..k0 + MAX_STEPS {
        let step = k * rule.interval;
        let mut days: Vec<i64> = match rule.freq {
            Freq::Daily => vec![base + step],
            Freq::Weekly if rule.byday.is_empty() => vec![base + 7 * step],
            Freq::Weekly => rule.byday.iter().map(|&(_, wd)| base - weekday(base) as i64 + 7 * step + wd as i64).filter(|d| *d >= base).collect(),
            Freq::Monthly => {
                let t = y0 * 12 + (m0 as i64 - 1) + step;
                let (y, m) = (t.div_euclid(12), (t.rem_euclid(12) + 1) as u32);
                if rule.bymonth.is_empty() || rule.bymonth.contains(&m) { month_days(rule, y, m, d0) } else { vec![] }
            }
            Freq::Yearly => {
                let months: Vec<u32> = match (rule.bymonth.is_empty(), rule.bymonthday.is_empty()) {
                    (false, _) => rule.bymonth.iter().copied().filter(|m| (1..=12).contains(m)).collect(),
                    (true, false) => (1..=12).collect(),
                    (true, true) => vec![m0],
                };
                months.into_iter().flat_map(|m| month_days(rule, y0 + step, m, d0)).collect()
            }
        };
        days.sort_unstable();
        days.dedup();
        if !rule.bysetpos.is_empty() {
            let len = days.len() as i32;
            days = rule.bysetpos.iter().filter_map(|&p| days.get(usize::try_from(if p < 0 { len + p } else { p - 1 }).ok()?).copied()).collect();
            days.sort_unstable();
        }
        days.retain(|d| *d >= base);
        for d in days {
            let s = d * MIN_DAY + tod;
            if s >= to || rule.until.is_some_and(|u| s > u) {
                return out;
            }
            n += 1;
            if rule.count.is_some_and(|c| n > c) {
                return out;
            }
            out.push(s);
        }
    }
    out
}

// Texto entre comillas para la configuración que curl lee por stdin.
pub fn curl_quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

// La URL secreta va por stdin (`-K -`): en la línea de comandos la vería cualquier proceso local.
pub fn download(url: &str) -> Option<String> {
    use std::io::Write;
    use std::process::Stdio;
    if url.contains(['\r', '\n']) {
        return None;
    }
    let mut child = std::process::Command::new("curl.exe")
        .args(["-sL", "--fail", "--max-time", "20", "--proto", "=https", "--proto-redir", "=https", "--max-filesize", "20000000", "-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let line = format!("url = {}\n", curl_quoted(url));
    child.stdin.take()?.write_all(line.as_bytes()).ok()?;
    let out = child.wait_with_output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

static FEED_THREAD: std::sync::OnceLock<std::thread::Thread> = std::sync::OnceLock::new();

// Vuelve a bajar ya, sin esperar el turno: cambió la lista de calendarios.
pub fn refresh_now() {
    if let Some(t) = FEED_THREAD.get() {
        t.unpark();
    }
}

// Baja los calendarios con curl.exe cada 15 min; cada minuto si no bajó ninguno.
pub fn spawn_feed(theme_path: std::path::PathBuf) {
    let thread = std::thread::spawn(move || {
        let user = crate::theme::user_path(&theme_path);
        let mut feeds = BTreeMap::new();
        loop {
            if let Err(e) = crate::calendars::migrate_user_json(&user) {
                eprintln!("calendar migration failed: {e}");
            }
            let urls: Vec<String> = crate::calendars::list().into_iter().map(|c| c.url).collect();
            let fresh = refresh(&mut feeds, &urls, &zone::host(), download);
            let agenda = Agenda::expand(&feeds, crate::calendar::now_local().0 * MIN_DAY);
            *FEED.lock().unwrap() = agenda;
            std::thread::park_timeout(Duration::from_secs(if fresh > 0 || urls.is_empty() { 900 } else { 60 }));
        }
    });
    let _ = FEED_THREAD.set(thread.thread().clone());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i64, m: u32, d: u32) -> i64 {
        days_from_civil(y, m, d) * MIN_DAY
    }

    fn feed(body: &str) -> Feed {
        Feed::parse(&format!("BEGIN:VCALENDAR\r\n{body}\r\nEND:VCALENDAR\r\n"), "America/Argentina/Buenos_Aires")
    }

    fn vevent(props: &str) -> String {
        format!("BEGIN:VEVENT\r\n{props}\r\nEND:VEVENT")
    }

    #[test]
    fn utc_events_move_to_local_time_and_titles_are_unescaped_and_unfolded() {
        let f = feed(&vevent("UID:a\r\nDTSTART:20261108T130000Z\r\nDTEND:20261108T140000Z\r\nSUMMARY:Reunión\\, con\r\n  Ana"));
        let e = f.occurrences(day(2026, 11, 8), day(2026, 11, 9));
        assert_eq!(e.len(), 1);
        assert_eq!((e[0].start, e[0].end), (day(2026, 11, 8) + 10 * 60, day(2026, 11, 8) + 11 * 60));
        assert_eq!(e[0].title, "Reunión, con Ana");
    }

    #[test]
    fn all_day_event_spans_its_days_and_dtend_is_exclusive() {
        let f = feed(&vevent("UID:b\r\nDTSTART;VALUE=DATE:20261110\r\nDTEND;VALUE=DATE:20261112\r\nSUMMARY:Viaje"));
        assert!(f.occurrences(day(2026, 11, 10), day(2026, 11, 11))[0].all_day);
        assert_eq!(f.occurrences(day(2026, 11, 11), day(2026, 11, 12)).len(), 1);
        assert!(f.occurrences(day(2026, 11, 12), day(2026, 11, 13)).is_empty());
    }

    #[test]
    fn weekly_rule_with_byday_count_and_exdate() {
        let f = feed(&vevent("UID:c\r\nDTSTART:20261102T120000\r\nDTEND:20261102T130000\r\nSUMMARY:Daily\r\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=5\r\nEXDATE:20261104T120000"));
        let starts: Vec<i64> = f.occurrences(day(2026, 11, 1), day(2026, 12, 31)).iter().map(|e| e.start).collect();
        // lun 2, (mié 4 excluido), lun 9, mié 11, lun 16: COUNT=5 cuenta también la excluida
        assert_eq!(starts, [day(2026, 11, 2) + 720, day(2026, 11, 9) + 720, day(2026, 11, 11) + 720, day(2026, 11, 16) + 720]);
    }

    #[test]
    fn moved_instance_replaces_the_original() {
        let f = feed(&format!(
            "{}\r\n{}",
            vevent("UID:d\r\nDTSTART:20261102T120000\r\nSUMMARY:Sync\r\nRRULE:FREQ=DAILY;COUNT=3"),
            vevent("UID:d\r\nRECURRENCE-ID:20261103T120000\r\nDTSTART:20261103T150000\r\nSUMMARY:Sync movido")
        ));
        let e = f.occurrences(day(2026, 11, 3), day(2026, 11, 4));
        assert_eq!(e.len(), 1);
        assert_eq!((e[0].title.as_str(), e[0].start), ("Sync movido", day(2026, 11, 3) + 900));
    }

    #[test]
    fn monthly_nth_weekday_and_yearly() {
        let f = feed(&vevent("UID:e\r\nDTSTART:20261110T090000\r\nSUMMARY:Mensual\r\nRRULE:FREQ=MONTHLY;BYDAY=2TU"));
        let e = f.occurrences(day(2026, 11, 1), day(2027, 2, 1));
        assert_eq!(e.iter().map(|e| e.start).collect::<Vec<_>>(), [day(2026, 11, 10) + 540, day(2026, 12, 8) + 540, day(2027, 1, 12) + 540]);
        let y = feed(&vevent("UID:f\r\nDTSTART;VALUE=DATE:20200229\r\nSUMMARY:Bisiesto\r\nRRULE:FREQ=YEARLY"));
        assert_eq!(y.occurrences(day(2024, 1, 1), day(2025, 1, 1)).len(), 1);
        assert!(y.occurrences(day(2026, 1, 1), day(2027, 1, 1)).is_empty());
    }

    #[test]
    fn until_stops_the_series_and_cancelled_events_are_dropped() {
        let f = feed(&format!(
            "{}\r\n{}",
            vevent("UID:g\r\nDTSTART:20261101T100000\r\nSUMMARY:Corta\r\nRRULE:FREQ=DAILY;UNTIL=20261103T235959Z"),
            vevent("UID:h\r\nDTSTART:20261105T100000\r\nSUMMARY:Cancelada\r\nSTATUS:CANCELLED")
        ));
        let e = f.occurrences(day(2026, 11, 1), day(2026, 12, 1));
        assert_eq!(e.len(), 3);
        assert!(e.iter().all(|e| e.title == "Corta"));
    }

    #[test]
    fn edited_instance_at_the_same_time_is_kept_once() {
        let f = feed(&format!(
            "{}\r\n{}",
            vevent("UID:j\r\nDTSTART:20261102T120000\r\nSUMMARY:Sync\r\nRRULE:FREQ=DAILY;COUNT=3"),
            vevent("UID:j\r\nRECURRENCE-ID:20261103T120000\r\nDTSTART:20261103T120000\r\nSUMMARY:Sync editado")
        ));
        let e = f.occurrences(day(2026, 11, 3), day(2026, 11, 4));
        assert_eq!(e.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Sync editado"]);
    }

    #[test]
    fn hostile_or_unsupported_rules_do_not_panic_or_misexpand() {
        let f = feed(&vevent("UID:k\r\nDTSTART:20261102T120000\r\nSUMMARY:x\r\nRRULE:FREQ=WEEKLY;BYDAY=éa"));
        assert!(f.occurrences(day(2026, 11, 1), day(2027, 1, 1)).len() > 1, "sin BYDAY válido sigue siendo semanal desde DTSTART");
        let y = feed(&vevent("UID:l\r\nDTSTART:20200510T090000\r\nSUMMARY:Dia de la madre\r\nRRULE:FREQ=YEARLY;BYMONTH=5;BYDAY=2SU"));
        assert_eq!(y.occurrences(day(2020, 1, 1), day(2027, 1, 1)).len(), 7);
        let w = feed(&vevent("UID:r\r\nDTSTART:20260101T090000\r\nSUMMARY:x\r\nRRULE:FREQ=YEARLY;BYWEEKNO=20"));
        assert_eq!(w.occurrences(day(2020, 1, 1), day(2030, 1, 1)).len(), 1, "regla no soportada: solo la primera ocurrencia, no una fecha inventada");
    }

    #[test]
    fn monthly_and_yearly_by_month_day_and_set_position() {
        let dates = |rrule: &str, from: i64, to: i64| {
            starts(&feed(&vevent(&format!("UID:s\r\nDTSTART:20261101T090000\r\nSUMMARY:x\r\nRRULE:{rrule}"))), from, to)
                .into_iter()
                .map(|s| civil_from_days(s.div_euclid(MIN_DAY)))
                .collect::<Vec<_>>()
        };
        let q = (day(2026, 11, 1), day(2027, 2, 1));
        assert_eq!(dates("FREQ=MONTHLY;BYMONTHDAY=1,-1", q.0, q.1), [(2026, 11, 1), (2026, 11, 30), (2026, 12, 1), (2026, 12, 31), (2027, 1, 1), (2027, 1, 31)]);
        // Último día hábil del mes.
        assert_eq!(dates("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1", q.0, q.1), [(2026, 11, 30), (2026, 12, 31), (2027, 1, 29)]);
        assert_eq!(dates("FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13", day(2026, 11, 1), day(2027, 12, 1)), [(2026, 11, 13), (2027, 8, 13)]);
        assert_eq!(dates("FREQ=YEARLY;BYMONTH=3,11;BYDAY=-1SU", q.0, day(2027, 12, 1)), [(2026, 11, 29), (2027, 3, 28), (2027, 11, 28)]);
        assert_eq!(dates("FREQ=MONTHLY;BYMONTH=12;BYMONTHDAY=24;COUNT=2", q.0, day(2030, 1, 1)), [(2026, 12, 24), (2027, 12, 24)]);
        assert!(dates("FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30", q.0, day(2030, 1, 1)).is_empty());
    }

    #[test]
    fn old_daily_series_still_show_today() {
        let f = feed(&vevent("UID:m\r\nDTSTART:20100101T080000\r\nSUMMARY:Vieja\r\nRRULE:FREQ=DAILY"));
        assert_eq!(f.occurrences(day(2026, 11, 8), day(2026, 11, 9)).len(), 1);
    }

    fn starts(f: &Feed, from: i64, to: i64) -> Vec<i64> {
        f.occurrences(from, to).iter().map(|e| e.start).collect()
    }

    #[test]
    fn tzid_in_iana_or_windows_names_converts_to_local_time() {
        for tzid in ["America/New_York", "Eastern Standard Time", "\"Eastern Standard Time\""] {
            let f = feed(&vevent(&format!("UID:n\r\nDTSTART;TZID={tzid}:20261102T100000\r\nDTEND;TZID={tzid}:20261102T110000\r\nSUMMARY:NY")));
            let e = f.occurrences(day(2026, 11, 2), day(2026, 11, 3));
            assert_eq!((e[0].start, e[0].end), (day(2026, 11, 2) + 12 * 60, day(2026, 11, 2) + 13 * 60), "{tzid}");
        }
        let f = feed(&vevent("UID:o\r\nDTSTART;TZID=Europe/Bucharest:20261102T100000\r\nSUMMARY:Bucarest"));
        assert_eq!(starts(&f, day(2026, 11, 2), day(2026, 11, 3)), [day(2026, 11, 2) + 5 * 60]);
    }

    #[test]
    fn a_series_keeps_its_wall_time_across_a_dst_change_and_exdate_uses_the_same_base() {
        let f = feed(&vevent("UID:p\r\nDTSTART;TZID=America/New_York:20261019T100000\r\nSUMMARY:Semanal\r\nRRULE:FREQ=WEEKLY;UNTIL=20261109T150000Z\r\nEXDATE;TZID=America/New_York:20261026T100000"));
        // 10:00 en Nueva York: 11:00 en Buenos Aires hasta el 1/11 y 12:00 después.
        assert_eq!(starts(&f, day(2026, 10, 1), day(2026, 12, 1)), [day(2026, 10, 19) + 660, day(2026, 11, 2) + 720, day(2026, 11, 9) + 720]);
    }

    #[test]
    fn a_date_that_moves_across_midnight_is_found_on_the_local_day() {
        let f = feed(&vevent("UID:q\r\nDTSTART;TZID=Asia/Tokyo:20261103T080000\r\nSUMMARY:Tokio\r\nRRULE:FREQ=DAILY;COUNT=2\r\nRECURRENCE-ID;TZID=Asia/Tokyo:20261103T080000"));
        assert_eq!(starts(&f, day(2026, 11, 2), day(2026, 11, 3)), [day(2026, 11, 2) + 20 * 60]);
    }

    #[test]
    fn a_failed_calendar_keeps_its_events_and_does_not_drop_the_others() {
        let body = |title: &str| format!("BEGIN:VCALENDAR\r\n{}\r\nEND:VCALENDAR", vevent(&format!("UID:t\r\nDTSTART:20261108T100000\r\nSUMMARY:{title}")));
        let urls = ["a".to_string(), "b".to_string()];
        let mut feeds = BTreeMap::new();
        let titles = |feeds: &BTreeMap<String, Feed>| Agenda::expand(feeds, day(2026, 11, 8)).occurrences(day(2026, 11, 8), day(2026, 11, 9)).into_iter().map(|e| e.title).collect::<Vec<_>>();
        assert_eq!(refresh(&mut feeds, &urls, "Etc/UTC", |u| (u == "a").then(|| body("A"))), 1);
        assert_eq!(titles(&feeds), ["A"]);
        assert_eq!(refresh(&mut feeds, &urls, "Etc/UTC", |u| Some(if u == "a" { "<html>".into() } else { body("B") })), 1);
        assert_eq!(titles(&feeds), ["A", "B"]);
        refresh(&mut feeds, &urls[1..], "Etc/UTC", |_| None);
        assert_eq!(titles(&feeds), ["B"], "un calendario quitado se va");
    }

    #[test]
    fn the_join_link_is_https_and_the_conference_field_wins() {
        let join = |props: &str| feed(&vevent(&format!("UID:u\r\nDTSTART:20261108T100000\r\n{props}"))).occurrences(day(2026, 11, 8), day(2026, 11, 9))[0].join.clone();
        let meet = "https://meet.google.com/abc-defg-hij";
        assert_eq!(join(&format!("DESCRIPTION:Entrá a https://zoom.us/j/1\r\nX-GOOGLE-CONFERENCE:{meet}")).as_deref(), Some(meet));
        assert_eq!(join("LOCATION:Sala 2\\, https://empresa.example/sala.\r\nDESCRIPTION:https://zoom.us/j/1").as_deref(), Some("https://empresa.example/sala"));
        assert_eq!(join("DESCRIPTION:Doc https://docs.example/x\\n<a href=\"https://us02web.zoom.us/j/2?a=1&amp;b=2\">Zoom</a>").as_deref(), Some("https://us02web.zoom.us/j/2?a=1&b=2"));
        for bad in ["LOCATION:http://meet.google.com/x", "X-GOOGLE-CONFERENCE:file:///c:/x.exe", "LOCATION:ms-settings:x", "DESCRIPTION:https://meet.google.com@evil.example/x", "DESCRIPTION:https://evilzoom.us/j/1"] {
            assert_eq!(join(bad), None, "{bad}");
        }
    }

    #[test]
    fn garbage_input_yields_an_empty_feed() {
        assert_eq!(Feed::parse("<html>403</html>", "Etc/UTC").len(), 0);
        assert_eq!(feed(&vevent("UID:i\r\nSUMMARY:sin fecha")).len(), 0);
    }
}
