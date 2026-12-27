// Noticias sin ventana ni red: catálogo de fuentes, lectura de RSS, RDF y Atom, y la lista que se muestra.
use crate::calendar::{days_from_civil, days_in_month};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub const GLOBAL: &str = "INT";
const PER_FEED: usize = 30;
const SHOWN: usize = 100;
const MAX_AGE: i64 = 72 * 3600;
const TITLE_CHARS: usize = 300;
const SUMMARY_CHARS: usize = 200;
const URL_BYTES: usize = 2048;
// ancho de la miniatura que se guarda: se pide la variante que lo cubra
pub const IMAGE_WIDTH: u32 = 640;
const FRESH_SECS: i64 = 600;
const FORCED_SECS: i64 = 30;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Topic {
    Local,
    World,
    Business,
    Tech,
    Science,
    Health,
    Sports,
}

impl Topic {
    pub const ALL: [Topic; 7] = [Topic::Local, Topic::World, Topic::Business, Topic::Tech, Topic::Science, Topic::Health, Topic::Sports];
}

#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub url: String,
    pub scope: String,
    pub topic: Topic,
    // la agregó el usuario: su país se ofrece aunque no sea el propio
    #[serde(skip)]
    pub added: bool,
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Item {
    pub title: String,
    pub url: String,
    pub summary: String,
    pub published: i64,
    // `None`: guardada antes de leer fotos; vacía: la nota no trae
    #[serde(default)]
    pub image: Option<String>,
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Feed {
    // de dónde salieron: si cambia la dirección de la fuente, lo guardado no sirve
    pub url: String,
    // cabecera condicional lista para mandar; vacía si el sitio no da ninguna
    pub validator: String,
    pub tried: i64,
    pub updated: i64,
    pub failures: u32,
    pub items: Vec<Item>,
}

impl Feed {
    pub fn due(&self, now: i64, forced: bool) -> bool {
        let wait = match (forced, self.failures) {
            (true, _) => FORCED_SECS,
            (false, 0) => FRESH_SECS,
            (false, n) => 60 * (1i64 << n.min(6)).min(60),
        };
        // un reloj atrasado no deja la fuente esperando
        self.tried > now || now - self.tried >= wait
    }
}

// Catálogo de fábrica con las entradas de `news.sources` encima: el mismo `id` la cambia o la apaga (`"enabled": false`).
pub fn catalog(settings: &Value) -> Vec<Source> {
    let mut all: Vec<(Value, bool)> = serde_json::from_str::<Vec<Value>>(include_str!("news_sources.json")).unwrap_or_default().into_iter().map(|v| (v, false)).collect();
    for own in settings["sources"].as_array().into_iter().flatten() {
        let (Some(id), Some(fields)) = (own["id"].as_str(), own.as_object()) else { continue };
        match all.iter_mut().find(|(v, _)| v["id"] == id) {
            Some((known, _)) => {
                if let Some(known) = known.as_object_mut() {
                    known.extend(fields.clone());
                }
            }
            None => all.push((own.clone(), true)),
        }
    }
    all.into_iter()
        .filter(|(v, _)| v["enabled"] != false)
        .filter_map(|(v, added)| Some(Source { added, ..serde_json::from_value(v).ok()? }))
        .filter(|s| s.url.starts_with("https://") && valid_url(&s.url).is_some())
        .map(|s| Source { scope: s.scope.to_uppercase(), ..s })
        .collect()
}

pub fn country_code(raw: &str) -> Option<String> {
    (raw.len() == 2 && raw.bytes().all(|b| b.is_ascii_alphabetic())).then(|| raw.to_ascii_uppercase())
}

// Global, el país propio si tiene fuentes y los que haya agregado el usuario.
pub fn scopes(sources: &[Source], mine: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |scope: &str| {
        if !out.iter().any(|s| s == scope) && sources.iter().any(|s| s.scope == scope) {
            out.push(scope.to_string());
        }
    };
    add(GLOBAL);
    mine.into_iter().for_each(&mut add);
    sources.iter().filter(|s| s.added).for_each(|s| add(&s.scope));
    out
}

pub fn topics(sources: &[Source], scope: &str) -> Vec<Topic> {
    Topic::ALL.into_iter().filter(|t| sources.iter().any(|s| s.scope == scope && s.topic == *t)).collect()
}

#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    pub item: Item,
    pub source: String,
    pub read: bool,
}

// Lo que se ve con ese filtro, de lo más nuevo a lo más viejo; la misma nota en dos secciones aparece una vez.
pub fn select(feeds: &HashMap<String, Feed>, sources: &[Source], scope: &str, topic: Option<Topic>, unread: bool, read: &HashSet<String>, now: i64) -> Vec<Entry> {
    let mut all: Vec<(&Item, &Source)> = sources
        .iter()
        .filter(|s| s.scope == scope && topic.is_none_or(|t| s.topic == t))
        .filter_map(|s| Some((feeds.get(&s.id)?, s)))
        .flat_map(|(feed, s)| feed.items.iter().map(move |item| (item, s)))
        .filter(|(item, _)| now - item.published < MAX_AGE)
        .collect();
    all.sort_by_key(|(item, _)| std::cmp::Reverse(item.published));
    let (mut urls, mut titles) = (HashSet::new(), HashSet::new());
    all.retain(|(item, _)| urls.insert(item.url.as_str()) && titles.insert(item.title.to_lowercase()));
    // después de sacar repetidas: si no, al leer una aparece su gemela
    all.retain(|(item, _)| !unread || !read.contains(&item.url));
    all.truncate(SHOWN);
    all.into_iter().map(|(item, s)| Entry { item: item.clone(), source: s.name.clone(), read: read.contains(&item.url) }).collect()
}

enum Token<'a> {
    Open { name: &'a str, attrs: &'a str, closed: bool },
    Close(&'a str),
    Text(&'a str),
    Data(&'a str),
}

struct Tokens<'a>(&'a str);

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let rest = self.0;
            if rest.is_empty() {
                return None;
            }
            if !rest.starts_with('<') {
                let (text, after) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
                self.0 = after;
                return Some(Token::Text(text));
            }
            if let Some(data) = rest.strip_prefix("<![CDATA[") {
                let (data, after) = data.split_once("]]>").unwrap_or((data, ""));
                self.0 = after;
                return Some(Token::Data(data));
            }
            if let Some(comment) = rest.strip_prefix("<!--") {
                self.0 = comment.split_once("-->").map_or("", |(_, after)| after);
                continue;
            }
            let mut quote = None;
            let end = rest.bytes().position(|b| {
                match quote {
                    Some(q) if b == q => quote = None,
                    None if b == b'"' || b == b'\'' => quote = Some(b),
                    None => return b == b'>',
                    _ => {}
                }
                false
            });
            let Some(end) = end else {
                self.0 = "";
                return None;
            };
            let tag = &rest[1..end];
            self.0 = &rest[end + 1..];
            if tag.starts_with(['?', '!']) {
                continue;
            }
            if let Some(name) = tag.strip_prefix('/') {
                return Some(Token::Close(name.trim()));
            }
            let closed = tag.ends_with('/');
            let tag = tag.strip_suffix('/').unwrap_or(tag);
            let (name, attrs) = tag.split_at(tag.find(|c: char| c.is_ascii_whitespace()).unwrap_or(tag.len()));
            return Some(Token::Open { name, attrs, closed });
        }
    }
}

fn attribute<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attrs;
    loop {
        let (key, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let (value, next) = after[1..].split_once(quote)?;
        if key.trim() == name {
            return Some(value);
        }
        rest = next;
    }
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code);
    }
    Some(match name {
        "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'', "nbsp" => ' ',
        "aacute" => 'á', "eacute" => 'é', "iacute" => 'í', "oacute" => 'ó', "uacute" => 'ú', "ntilde" => 'ñ', "uuml" => 'ü',
        "Aacute" => 'Á', "Eacute" => 'É', "Iacute" => 'Í', "Oacute" => 'Ó', "Uacute" => 'Ú', "Ntilde" => 'Ñ', "Uuml" => 'Ü',
        "agrave" => 'à', "egrave" => 'è', "ccedil" => 'ç', "auml" => 'ä', "ouml" => 'ö', "szlig" => 'ß', "atilde" => 'ã', "otilde" => 'õ',
        "iexcl" => '¡', "iquest" => '¿', "laquo" => '«', "raquo" => '»', "ordm" => 'º', "ordf" => 'ª', "deg" => '°', "middot" => '·',
        "mdash" => '—', "ndash" => '–', "hellip" => '…', "lsquo" => '‘', "rsquo" => '’', "ldquo" => '“', "rdquo" => '”', "bull" => '•',
        "euro" => '€', "pound" => '£', "cent" => '¢', "copy" => '©', "reg" => '®', "trade" => '™',
        _ => return None,
    })
}

// Una entidad desconocida queda como vino.
pub(crate) fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        // `get` y no un corte: el tope puede caer en medio de un carácter
        let found = rest.bytes().take(12).position(|b| b == b';').and_then(|end| Some((entity(rest.get(1..end)?)?, end)));
        let (c, used) = found.map_or(('&', 1), |(c, end)| (c, end + 1));
        out.push(c);
        rest = &rest[used..];
    }
    out + rest
}

// Texto en una línea: sin etiquetas HTML, caracteres de control ni marcas que den vuelta la lectura.
fn plain(html: &str, limit: usize) -> String {
    let mut text = String::with_capacity(html.len().min(4096));
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        let tag = rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!');
        let end = if tag { rest.find('>') } else { None };
        // sin ningún cierre más adelante no se vuelve a buscar: sería cuadrático
        if tag && end.is_none() {
            break;
        }
        match end {
            Some(end) => {
                let name = rest[1..end].trim_start_matches('/').to_ascii_lowercase();
                let inline = ["a", "b", "i", "em", "strong", "span", "u", "s", "sup", "sub"].contains(&name.split([' ', '/']).next().unwrap_or_default());
                if !inline {
                    text.push(' ');
                }
                rest = &rest[end + 1..];
            }
            None => {
                text.push('<');
                rest = &rest[1..];
            }
        }
    }
    text.push_str(rest);
    let hidden = |c: char| matches!(c, '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}');
    let text: String = decode(&text).chars().filter(|c| !hidden(*c)).map(|c| if c.is_control() { ' ' } else { c }).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let Some((cut, _)) = text.char_indices().nth(limit) else { return text };
    let whole = text[..cut].rfind(' ').filter(|at| *at > cut / 2).unwrap_or(cut);
    format!("{}…", text[..whole].trim_end())
}

// Solo web: un enlace a un archivo o a un protocolo de Windows no se abre.
fn valid_url(raw: &str) -> Option<String> {
    let url = raw.trim();
    let web = ["https://", "http://"].iter().any(|p| url.get(..p.len()).is_some_and(|start| start.eq_ignore_ascii_case(p)) && url.len() > p.len());
    (web && url.len() <= URL_BYTES && !url.contains(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>'))).then(|| url.to_string())
}

fn epoch(y: i64, m: u32, d: u32, (h, min, s): (i64, i64, i64), offset_min: i64) -> Option<i64> {
    let valid = (1970..=9999).contains(&y) && (1..=12).contains(&m) && (1..=days_in_month(y, m)).contains(&d) && (0..24).contains(&h) && (0..60).contains(&min) && (0..=60).contains(&s) && offset_min.abs() <= 24 * 60;
    valid.then(|| days_from_civil(y, m, d) * 86_400 + h * 3600 + min * 60 + s - offset_min * 60)
}

fn clock(text: &str) -> Option<(i64, i64, i64)> {
    let mut parts = text.split(':');
    let (h, m) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    let s = parts.next().map_or(Some(0), |s| s.split('.').next()?.parse().ok())?;
    Some((h, m, s))
}

fn offset(zone: &str) -> Option<i64> {
    let named = match zone.to_ascii_uppercase().as_str() {
        "" | "Z" | "GMT" | "UT" | "UTC" => Some(0),
        "EDT" => Some(-4),
        "EST" | "CDT" => Some(-5),
        "CST" | "MDT" => Some(-6),
        "MST" | "PDT" => Some(-7),
        "PST" => Some(-8),
        _ => None,
    };
    if let Some(hours) = named {
        return Some(hours * 60);
    }
    let sign = match zone.as_bytes().first()? { b'+' => 1, b'-' => -1, _ => return None };
    let digits: String = zone[1..].chars().filter(|c| *c != ':').collect();
    let (h, m) = (digits.get(..2)?.parse::<i64>().ok()?, digits.get(2..4).map_or(Some(0), |m| m.parse::<i64>().ok())?);
    Some(sign * (h * 60 + m))
}

// `Wed, 23 Dec 2026 01:08:35 GMT` o `2026-12-22T17:54:35-05:00`.
pub fn parse_date(text: &str) -> Option<i64> {
    let text = text.trim();
    if text.as_bytes().get(4) == Some(&b'-') {
        let mut date = text.get(..10)?.split('-');
        let (y, m, d) = (date.next()?.parse().ok()?, date.next()?.parse().ok()?, date.next()?.parse().ok()?);
        let time = text.get(11..).unwrap_or_default();
        let split = time.find(['Z', 'z', '+', '-']).unwrap_or(time.len());
        let at = if time.is_empty() { (0, 0, 0) } else { clock(time.get(..split)?)? };
        return epoch(y, m, d, at, offset(time.get(split..)?)?);
    }
    let mut parts = text.split_whitespace().skip_while(|p| !p.starts_with(|c: char| c.is_ascii_digit()));
    let d = parts.next()?.parse().ok()?;
    let month = parts.next()?.get(..3)?.to_ascii_lowercase();
    let m = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|n| *n == month)? as u32 + 1;
    epoch(parts.next()?.parse().ok()?, m, d, clock(parts.next()?)?, offset(parts.next().unwrap_or_default())?)
}

#[derive(Default)]
struct Raw {
    title: String,
    link: String,
    summary: String,
    date: String,
    updated: String,
    content: String,
    // la mejor foto declarada: (orden de preferencia, dirección)
    image: Option<((u8, u32), String)>,
}

// Primero la más chica que cubra la miniatura; si ninguna llega, la más grande.
fn rank(width: u32) -> (u8, u32) {
    if width >= IMAGE_WIDTH { (0, width) } else { (1, u32::MAX - width) }
}

// Solo HTTPS. La BBC manda 240 px y el mismo archivo existe más grande.
fn image_url(raw: &str, width: u32) -> Option<((u8, u32), String)> {
    let url = valid_url(raw).filter(|u| u.starts_with("https://"))?;
    let small = "https://ichef.bbci.co.uk/ace/standard/240/";
    Some(match url.strip_prefix(small) {
        Some(rest) => (rank(624), format!("https://ichef.bbci.co.uk/ace/standard/624/{rest}")),
        None => (rank(width), url),
    })
}

// La primera imagen del cuerpo que no sea un píxel de seguimiento.
fn embedded_image(html: &str) -> Option<String> {
    html.split("<img").skip(1).find_map(|rest| {
        let tag = rest.split_once('>')?.0.trim_end_matches('/');
        let size = |name| attribute(tag, name).and_then(|v| v.parse::<u32>().ok());
        if size("width").is_some_and(|w| w < 50) || size("height").is_some_and(|h| h < 50) {
            return None;
        }
        image_url(&decode(attribute(tag, "src")?), size("width").unwrap_or(0)).map(|(_, url)| url)
    })
}

impl Raw {
    fn offer(&mut self, tag: &str, attrs: &str) {
        let kind = attribute(attrs, "type");
        let picture = match tag {
            "media:thumbnail" => true,
            "media:content" => attribute(attrs, "medium").map_or_else(|| kind.is_none_or(|t| t.starts_with("image/")), |m| m == "image"),
            "enclosure" => kind.is_some_and(|t| t.starts_with("image/")),
            _ => false,
        };
        if !picture {
            return;
        }
        let width = attribute(attrs, "width").and_then(|w| w.parse().ok()).unwrap_or(0);
        let found = attribute(attrs, "url").and_then(|u| image_url(&decode(u), width));
        if let Some(found) = found.filter(|f| self.image.as_ref().is_none_or(|best| f.0 < best.0)) {
            self.image = Some(found);
        }
    }

    fn field(&mut self, name: &str) -> Option<&mut String> {
        Some(match name {
            "title" => &mut self.title,
            "link" => &mut self.link,
            "description" | "summary" => &mut self.summary,
            "pubDate" | "dc:date" | "published" => &mut self.date,
            "updated" => &mut self.updated,
            "content" | "content:encoded" => &mut self.content,
            _ => return None,
        })
    }

    fn item(self, before: &HashMap<&str, i64>, now: i64) -> Option<Item> {
        let url = valid_url(&self.link)?;
        let title = plain(&self.title, TITLE_CHARS);
        // sin fecha vale la primera vez que se vio; una del futuro no se queda arriba para siempre
        let published = parse_date(&self.date).or_else(|| parse_date(&self.updated)).or_else(|| before.get(url.as_str()).copied()).unwrap_or(now).min(now);
        let image = self.image.map(|(_, url)| url).or_else(|| embedded_image(&self.summary)).or_else(|| embedded_image(&self.content));
        (!title.is_empty()).then(|| Item { summary: plain(&self.summary, SUMMARY_CHARS), title, url, published, image: Some(image.unwrap_or_default()) })
    }
}

// Notas de un feed, de la más nueva a la más vieja; `None` si no es un feed. Nunca entra en pánico: la shell moriría con él.
pub fn parse(body: &str, before: &[Item], now: i64) -> Option<Vec<Item>> {
    let known: HashMap<&str, i64> = before.iter().map(|i| (i.url.as_str(), i.published)).collect();
    let mut items = Vec::new();
    let (mut feed, mut raw, mut depth, mut field) = (false, None::<Raw>, 0usize, "");
    for token in Tokens(body) {
        match (token, &mut raw) {
            (Token::Open { name: "item" | "entry", closed: false, .. }, _) => {
                items.extend(raw.replace(Raw::default()).and_then(|r| r.item(&known, now)));
                depth = 0;
            }
            (Token::Close("item" | "entry"), _) => items.extend(raw.take().and_then(|r| r.item(&known, now))),
            (Token::Open { name: "rss" | "feed" | "rdf:RDF", .. }, None) => feed = true,
            (Token::Open { name, attrs, closed }, Some(r)) => {
                r.offer(name, attrs);
                if depth == 0 {
                    // un campo repetido no se pega al anterior: vale el primero
                    field = if r.field(name).is_some_and(|f| f.is_empty()) { name } else { "" };
                    let alternate = attribute(attrs, "rel").is_none_or(|rel| rel == "alternate");
                    if let Some(href) = attribute(attrs, "href").filter(|_| name == "link" && alternate && r.link.is_empty()) {
                        r.link = decode(href);
                    }
                }
                depth += usize::from(!closed);
            }
            (Token::Close(_), Some(_)) => depth = depth.saturating_sub(1),
            // solo los hijos directos: el título de una imagen o el nombre del autor van más adentro
            (Token::Text(text), Some(r)) if depth == 1 => {
                if let Some(into) = r.field(field) {
                    into.push_str(&decode(text));
                }
            }
            (Token::Data(text), Some(r)) if depth == 1 => {
                if let Some(into) = r.field(field) {
                    into.push_str(text);
                }
            }
            _ => {}
        }
    }
    items.sort_by_key(|i: &Item| std::cmp::Reverse(i.published));
    items.truncate(PER_FEED);
    feed.then_some(items)
}

#[cfg(test)]
#[path = "news_model_tests.rs"]
mod tests;
