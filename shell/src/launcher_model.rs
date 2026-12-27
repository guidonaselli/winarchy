// Modelo del menú: árbol de acciones y apps, navegación, búsqueda y confirmación. Sin Win32: todo entra como datos.
use crate::start_model::{Edit, Search};
use serde::Deserialize;
use std::cmp::Reverse;
use std::collections::HashMap;

// id del submenú cuyas filas salen de buscar en el disco
pub const FILES: &str = "files";

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub enum Verb {
    Reveal,
    Copy,
    Elevate,
    Extract,
    // `open` es el id del elemento: repone el portapapeles y AHK lo pega
    Paste,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub text: String,
    pub hint: String,
    // código de Segoe MDL2 Assets
    pub ic: u32,
    // índice de la acción dentro de la apertura; la ejecuta AHK
    pub run: Option<u32>,
    pub open: String,
    pub danger: bool,
    pub current: bool,
    pub header: bool,
    // id del submenú cuyas filas llegan después de abrir
    pub late: String,
    // `hint` es su carpeta y `open` su ruta
    pub file: bool,
    // clave del ícono, si no es la de `open`
    pub icon: String,
    // se dibuja en el lugar del ícono
    pub emoji: String,
    // imagen que se muestra al lado mientras está elegida
    pub pic: String,
    // qué hacer con `open` en vez de abrirlo
    pub verb: Option<Verb>,
    pub kids: Vec<Entry>,
}

impl Entry {
    pub fn is_menu(&self) -> bool {
        !self.kids.is_empty() || !self.late.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub path: Vec<usize>,
    // letras del nombre que coinciden con la búsqueda, por posición
    pub marks: Vec<usize>,
}

struct Place {
    path: Vec<usize>,
    query: String,
    sel: usize,
    top: usize,
}

#[derive(Debug, PartialEq)]
pub enum Act {
    None,
    Changed,
    Run { index: u32, confirmed: bool },
    Open(String),
    Do(Verb, String),
}

const MAX_HITS: usize = 50;
// con archivos debajo, para que se vean sin bajar
const HITS_OVER_FILES: usize = 7;

#[derive(Default)]
pub struct Launcher {
    root: Entry,
    path: Vec<usize>,
    back: Vec<Place>,
    pub search: Search,
    pub rows: Vec<Row>,
    pub sel: usize,
    pub top: usize,
    pub visible: usize,
    pub armed: bool,
    pub uses: HashMap<String, u32>,
    // búsqueda a la que corresponden las filas de archivos, y si se buscó en todos los discos
    files_for: String,
    files_done: bool,
    // la persona ya movió la elección desde que escribió
    moved: bool,
}

pub fn fold(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    match c {
        'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' | 'ø' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        c => c,
    }
}

// Nombre plegado letra por letra (misma posición que el original) y dónde empieza cada palabra.
struct Name {
    chars: Vec<char>,
    starts: Vec<usize>,
}

impl Name {
    fn new(text: &str) -> Name {
        let raw: Vec<char> = text.chars().collect();
        let starts = (0..raw.len())
            .filter(|&i| {
                let c = raw[i];
                c.is_alphanumeric()
                    && (i == 0 || {
                        let p = raw[i - 1];
                        !p.is_alphanumeric() || (p.is_lowercase() && c.is_uppercase()) || p.is_numeric() != c.is_numeric()
                    })
            })
            .collect();
        Name { chars: raw.into_iter().map(fold).collect(), starts }
    }

    fn at(&self, i: usize, part: &[char]) -> bool {
        self.chars[i..].starts_with(part)
    }

    fn word(&self, part: &[char]) -> Option<usize> {
        self.starts.iter().copied().find(|&i| self.at(i, part))
    }

    // La consulta sin espacios como tramos que arrancan palabras en orden: "vscode" en "Visual Studio Code".
    fn initials(&self, q: &[char]) -> Option<Vec<usize>> {
        fn go(name: &Name, q: &[char], qi: usize, w: usize, dead: &mut std::collections::HashSet<(usize, usize)>, out: &mut Vec<usize>) -> bool {
            if qi == q.len() {
                return true;
            }
            if dead.contains(&(qi, w)) {
                return false;
            }
            for k in w..name.starts.len() {
                let start = name.starts[k];
                let end = name.starts.get(k + 1).copied().unwrap_or(name.chars.len());
                let same = q[qi..].iter().zip(&name.chars[start..end]).take_while(|(a, b)| a == b).count();
                for n in (1..=same).rev() {
                    out.extend(start..start + n);
                    if go(name, q, qi + n, k + 1, dead, out) {
                        return true;
                    }
                    out.truncate(out.len() - n);
                }
            }
            dead.insert((qi, w));
            false
        }
        let mut out = Vec::new();
        go(self, q, 0, 0, &mut Default::default(), &mut out).then_some(out)
    }
}

struct Query {
    whole: Vec<char>,
    tokens: Vec<Vec<char>>,
}

impl Query {
    fn new(text: &str) -> Option<Query> {
        let tokens: Vec<Vec<char>> = text.split_whitespace().map(|t| t.chars().map(fold).collect()).collect();
        (!tokens.is_empty()).then(|| Query { whole: tokens.join(&' '), tokens })
    }

    // 0 exacto, 1 empieza igual, 2 empieza una palabra, 3 todas las palabras o iniciales, 4 contiene.
    fn rank(&self, text: &str, trail: &[&Name], app: bool, contains: bool) -> Option<(u8, Vec<usize>)> {
        let name = Name::new(text);
        let q = &self.whole;
        let run = |i: usize| (i..i + q.len()).collect::<Vec<_>>();
        if name.at(0, q) {
            return Some((u8::from(name.chars.len() != q.len()), run(0)));
        }
        if let Some(i) = name.word(q) {
            return Some((2, run(i)));
        }
        let mut marks = Vec::new();
        let all = self.tokens.iter().all(|t| match name.word(t) {
            Some(i) => {
                marks.extend(i..i + t.len());
                true
            }
            None => trail.iter().any(|p| p.word(t).is_some()),
        });
        if all && !marks.is_empty() {
            marks.sort_unstable();
            marks.dedup();
            return Some((3, marks));
        }
        let joined = self.tokens.concat();
        if app && joined.len() > 1 {
            if let Some(marks) = name.initials(&joined) {
                return Some((3, marks));
            }
        }
        let found = contains.then(|| (0..name.chars.len()).find(|&i| name.at(i, q))).flatten()?;
        Some((4, run(found)))
    }
}

fn node<'a>(root: &'a Entry, path: &[usize]) -> Option<&'a Entry> {
    path.iter().try_fold(root, |e, &i| e.kids.get(i))
}

fn used(uses: &HashMap<String, u32>, e: &Entry) -> u32 {
    if e.open.is_empty() { 0 } else { uses.get(&e.open).copied().unwrap_or(0) }
}

fn late_path(e: &Entry, id: &str, path: &mut Vec<usize>) -> bool {
    if e.late == id {
        return true;
    }
    for (i, kid) in e.kids.iter().enumerate() {
        path.push(i);
        if late_path(kid, id, path) {
            return true;
        }
        path.pop();
    }
    false
}

impl Launcher {
    // `start`: submenú donde abrir, por índices; una ruta que no existe abre en la raíz.
    pub fn new(root: Entry, start: Vec<usize>, visible: usize) -> Launcher {
        let path = if node(&root, &start).is_some_and(|e| start.is_empty() || e.is_menu()) { start } else { Vec::new() };
        let mut l = Launcher { root, path, visible: visible.max(1), ..Default::default() };
        l.refresh();
        l.select_first();
        l
    }

    pub fn entry(&self, row: &Row) -> &Entry {
        node(&self.root, &row.path).expect("rows point into the tree")
    }

    pub fn at_root(&self) -> bool {
        self.path.is_empty()
    }

    pub fn searching(&self) -> bool {
        !self.search.text.trim().is_empty()
    }

    // Nombres desde `from` hasta el elemento, sin incluirlo.
    fn names(&self, path: &[usize], from: usize) -> Vec<&str> {
        (from + 1..=path.len()).filter_map(|n| node(&self.root, &path[..n])).map(|e| e.text.as_str()).collect()
    }

    // La raíz solo tiene nombre en un menú de una sola cosa (emojis, portapapeles).
    pub fn crumb(&self) -> String {
        let root = Some(self.root.text.as_str()).filter(|t| !t.is_empty());
        root.into_iter().chain(self.names(&self.path, 0)).collect::<Vec<_>>().join(" › ")
    }

    // Submenú del que sale un resultado, respecto de donde se busca.
    pub fn trail(&self, row: &Row) -> String {
        if self.entry(row).file {
            return self.entry(row).hint.clone();
        }
        self.names(&row.path[..row.path.len() - 1], self.path.len()).join(" › ")
    }

    // El submenú actual todavía espera sus filas.
    pub fn waiting(&self) -> bool {
        match self.wants_files() {
            Some(text) => self.files_for != text,
            None => node(&self.root, &self.path).is_some_and(|e| e.kids.is_empty() && !e.late.is_empty() && e.late != FILES),
        }
    }

    // En Archivos y sin nada escrito.
    pub fn asks_to_type(&self) -> bool {
        !self.searching() && node(&self.root, &self.path).is_some_and(|e| e.late == FILES)
    }

    fn files_path(&self) -> Option<Vec<usize>> {
        let mut at = Vec::new();
        late_path(&self.root, FILES, &mut at).then_some(at)
    }

    // Lo que hay que buscar en el disco: desde la raíz o dentro de Archivos.
    pub fn wants_files(&self) -> Option<&str> {
        (self.searching() && self.files_path().is_some_and(|at| self.at_root() || self.path == at)).then_some(self.search.text.as_str())
    }

    // `None`: el motor no contestó, `label` lo dice y se ofrecen las acciones que el submenú traía para activarlo. `quick`: llegó antes de que alguien pudiera leer la lista anterior.
    // Lo que responde a otra búsqueda se descarta.
    pub fn set_files(&mut self, text: &str, files: Option<Vec<Entry>>, label: &str, done: bool, quick: bool) -> bool {
        if self.wants_files() != Some(text) {
            return false;
        }
        let Some(at) = self.files_path() else { return false };
        let chosen = self.selected().map(|r| (r.path.clone(), self.entry(r).file, self.entry(r).open.clone()));
        let (offset, was_armed) = (self.sel.saturating_sub(self.top), self.armed);
        let down = files.is_none();
        let head = Entry { text: label.to_owned(), header: true, danger: down, ..Default::default() };
        let kids = &mut at.iter().fold(&mut self.root, |e, &i| &mut e.kids[i]).kids;
        let fixes: Vec<Entry> = kids.drain(..).filter(|k| k.run.is_some()).collect();
        *kids = std::iter::once(head).chain(files.unwrap_or_default()).chain(fixes).collect();
        self.files_for = text.to_owned();
        self.files_done = done;
        self.refresh();
        let moved = self.moved;
        let same = chosen.filter(|_| moved || !quick).and_then(|(path, file, open)| {
            self.rows.iter().position(|r| if file { self.entry(r).file && self.entry(r).open == open } else { r.path == path })
        });
        self.select_first();
        if let Some(i) = same {
            self.sel = i;
            self.top = i.saturating_sub(offset);
            self.armed = was_armed;
            self.scroll_to_sel();
        }
        true
    }

    // Lo que se puede hacer con el resultado elegido, como un submenú que desaparece al volver.
    pub fn open_actions(&mut self, kids: Vec<Entry>) -> bool {
        let Some(row) = self.selected().cloned() else { return false };
        if kids.is_empty() {
            return false;
        }
        if self.reveal_sel() {
            return true;
        }
        let text = self.entry(&row).text.clone();
        self.root.kids.push(Entry { text, header: true, kids, ..Default::default() });
        self.go(vec![self.root.kids.len() - 1]);
        true
    }

    fn go(&mut self, path: Vec<usize>) {
        let query = std::mem::take(&mut self.search).text;
        self.back.push(Place { path: std::mem::replace(&mut self.path, path), query, sel: self.sel, top: self.top });
        self.refresh();
        self.select_first();
    }

    // El submenú actual muestra la imagen de lo elegido, también mientras se busca adentro.
    pub fn pictured(&self) -> bool {
        node(&self.root, &self.path).is_some_and(|e| e.kids.iter().any(|k| !k.pic.is_empty()))
    }

    pub fn count(&self) -> usize {
        self.rows.iter().filter(|r| !self.entry(r).header).count()
    }

    fn refresh(&mut self) {
        let rows = {
            let Some(here) = node(&self.root, &self.path) else { return };
            match Query::new(&self.search.text) {
                None if here.late == FILES => Vec::new(),
                None => (0..here.kids.len()).map(|i| Row { path: [&self.path[..], &[i]].concat(), marks: Vec::new() }).collect(),
                Some(q) => {
                    let mut hits = Vec::new();
                    fn walk(e: &Entry, path: &mut Vec<usize>, trail: &mut Vec<Name>, q: &Query, deep: bool, uses: &HashMap<String, u32>, hits: &mut Vec<((u8, bool, Reverse<u32>, usize, usize), Row)>) {
                        if e.late == FILES {
                            return;
                        }
                        for (i, kid) in e.kids.iter().enumerate().filter(|(_, k)| !k.header) {
                            path.push(i);
                            let names: Vec<&Name> = trail.iter().collect();
                            if let Some((rank, marks)) = q.rank(&kid.text, &names, !kid.open.is_empty(), deep) {
                                hits.push(((rank, kid.open.is_empty(), Reverse(used(uses, kid)), path.len(), hits.len()), Row { path: path.clone(), marks }));
                            }
                            if !kid.kids.is_empty() {
                                trail.push(Name::new(&kid.text));
                                walk(kid, path, trail, q, deep, uses, hits);
                                trail.pop();
                            }
                            path.pop();
                        }
                    }
                    walk(here, &mut self.path.clone(), &mut Vec::new(), &q, !self.path.is_empty(), &self.uses, &mut hits);
                    hits.sort_by_key(|(key, _)| *key);
                    let files = self.wants_files().and_then(|_| self.files_path());
                    hits.truncate(if files.is_some() { HITS_OVER_FILES } else { MAX_HITS });
                    let mut rows = hits.into_iter().map(|(_, row)| row).collect::<Vec<_>>();
                    if let Some(at) = files {
                        rows.extend(self.file_rows(&at, &q));
                    }
                    rows
                }
            }
        };
        self.rows = rows;
    }

    // Mientras llega la respuesta nueva quedan las filas anteriores que todavía coinciden.
    fn file_rows(&self, at: &[usize], q: &Query) -> Vec<Row> {
        let Some(node) = node(&self.root, at) else { return Vec::new() };
        let fresh = self.files_for == self.search.text;
        let mut hits: Vec<_> = node
            .kids
            .iter()
            .enumerate()
            .filter(|(_, k)| k.file)
            .filter_map(|(i, k)| {
                // el índice también encuentra por ruta o comodín, que acá no se marcan
                let (rank, marks) = q.rank(&k.text, &[], false, true).or(fresh.then(|| (5, Vec::new())))?;
                Some(((rank, Reverse(used(&self.uses, k)), i), Row { path: [at, &[i]].concat(), marks }))
            })
            .collect();
        hits.sort_by_key(|(key, _)| *key);
        hits.truncate(MAX_HITS);
        let down = fresh && node.kids.first().is_some_and(|h| h.header && h.danger);
        let head = node.kids.first().filter(|h| h.header && (down || fresh && !self.files_done || !hits.is_empty() && self.at_root()));
        let plain = |i| Row { path: [at, &[i]].concat(), marks: Vec::new() };
        let fixes = (0..node.kids.len()).filter(|&i| down && node.kids[i].run.is_some()).map(plain);
        head.map(|_| plain(0)).into_iter().chain(hits.into_iter().map(|(_, row)| row)).chain(fixes).collect()
    }

    fn select_first(&mut self) {
        let first = |f: fn(&Entry) -> bool| self.rows.iter().position(|r| !self.entry(r).header && f(self.entry(r)));
        let current = if self.searching() { None } else { first(|e| e.current) };
        self.sel = current.or_else(|| first(|_| true)).unwrap_or(0);
        self.top = 0;
        self.armed = false;
        if current.is_some() {
            self.scroll_to_sel();
        }
    }

    // La rueda puede dejar lo elegido fuera de la vista: primero se muestra, no se ejecuta a ciegas.
    fn reveal_sel(&mut self) -> bool {
        let hidden = !(self.top..self.top + self.visible).contains(&self.sel);
        if hidden {
            self.scroll_to_sel();
        }
        hidden
    }

    pub fn scroll_to_sel(&mut self) {
        self.top = self.top.min(self.sel).max((self.sel + 1).saturating_sub(self.visible)).min(self.rows.len().saturating_sub(self.visible));
    }

    pub fn selected(&self) -> Option<&Row> {
        self.rows.get(self.sel).filter(|r| !self.entry(r).header)
    }

    pub fn select(&mut self, i: usize) -> bool {
        if !self.rows.get(i).is_some_and(|r| !self.entry(r).header) {
            return false;
        }
        // señalar la que ya estaba elegida también es elegirla
        self.moved = true;
        if i == self.sel {
            return false;
        }
        self.sel = i;
        self.armed = false;
        true
    }

    // Un paso da la vuelta en los extremos; un salto se queda en ellos.
    pub fn step(&mut self, by: isize) {
        let usable: Vec<usize> = (0..self.rows.len()).filter(|&i| !self.entry(&self.rows[i]).header).collect();
        let Some(at) = usable.iter().position(|&i| i == self.sel) else { return };
        let n = usable.len() as isize;
        let to = at as isize + by;
        let to = if by.abs() == 1 { to.rem_euclid(n) } else { to.clamp(0, n - 1) };
        self.select(usable[to as usize]);
        self.scroll_to_sel();
        if usable[..to as usize].is_empty() {
            self.top = 0;
        }
    }

    pub fn wheel(&mut self, by: isize) {
        let last = self.rows.len().saturating_sub(self.visible) as isize;
        self.top = (self.top as isize + by).clamp(0, last) as usize;
    }

    pub fn edit(&mut self, edit: Edit) -> bool {
        let (before, marked) = (self.search.text.clone(), self.search.selected);
        self.search.apply(edit);
        if self.search.text != before {
            self.moved = false;
            self.refresh();
            self.select_first();
        }
        self.search.text != before || self.search.selected != marked
    }

    pub fn enter(&mut self) -> Act {
        let Some(row) = self.selected().cloned() else { return Act::None };
        if self.reveal_sel() {
            return Act::Changed;
        }
        let e = self.entry(&row);
        if e.is_menu() {
            self.go(row.path);
            return Act::Changed;
        }
        if e.danger && !self.armed {
            self.armed = true;
            return Act::Changed;
        }
        if let Some(verb) = e.verb {
            return Act::Do(verb, e.open.clone());
        }
        match (e.run, e.open.is_empty()) {
            (Some(index), _) => Act::Run { index, confirmed: self.armed },
            (None, false) => Act::Open(e.open.clone()),
            _ => Act::None,
        }
    }

    pub fn enter_menu(&mut self) -> bool {
        self.selected().is_some_and(|r| self.entry(r).is_menu()) && self.enter() == Act::Changed
    }

    pub fn leave(&mut self) -> bool {
        let place = match self.back.pop() {
            Some(p) => p,
            None => {
                let Some(from) = self.path.last().copied() else { return false };
                Place { path: self.path[..self.path.len() - 1].to_vec(), query: String::new(), sel: from, top: 0 }
            }
        };
        let from = std::mem::replace(&mut self.path, place.path);
        if matches!(from[..], [i] if self.root.kids[i].header) {
            self.root.kids.pop();
        }
        self.search = Search::default();
        self.search.text = place.query;
        self.refresh();
        self.select_first();
        self.select(place.sel);
        self.top = place.top;
        self.scroll_to_sel();
        true
    }

    // Esc deshace de a un paso; `false` cuando no queda nada que deshacer y hay que cerrar.
    pub fn escape(&mut self) -> bool {
        if self.armed {
            self.armed = false;
            return true;
        }
        if !self.search.text.is_empty() {
            return self.edit(Edit::Clear);
        }
        !self.back.is_empty() && self.leave()
    }

    // Llegan las filas de un submenú: nada de lo elegido ni de lo recorrido puede cambiar de elemento.
    pub fn fill(&mut self, id: &str, kids: Vec<Entry>) -> bool {
        let mut at = Vec::new();
        if id.is_empty() || !late_path(&self.root, id, &mut at) {
            return false;
        }
        let chosen = self.selected().map(|r| r.path.clone());
        let (offset, was_armed) = (self.sel.saturating_sub(self.top), self.armed);
        let target = at.iter().fold(&mut self.root, |e, &i| &mut e.kids[i]);
        let old = std::mem::replace(&mut target.kids, kids);
        let new: Vec<(String, Option<u32>, String, bool)> = target.kids.iter().map(|k| (k.text.clone(), k.run, k.open.clone(), k.is_menu())).collect();
        // la acción cuenta además del nombre: dos ventanas pueden llamarse igual
        let remap = |path: &[usize]| -> Option<Vec<usize>> {
            let Some(&was) = path.strip_prefix(&at[..]).and_then(|rest| rest.first()) else { return Some(path.to_vec()) };
            let was = old.get(was)?;
            let same = |k: &&(String, Option<u32>, String, bool)| k.0 == was.text && k.2 == was.open && k.3 == was.is_menu();
            let i = new.iter().position(|k| same(&k) && k.1 == was.run).or_else(|| new.iter().position(|k| same(&k)))?;
            let mut path = path.to_vec();
            path[at.len()] = i;
            Some(path)
        };
        let here = remap(&self.path);
        for place in &mut self.back {
            place.path = remap(&place.path).unwrap_or_else(|| at.clone());
        }
        let chosen = chosen.and_then(|p| remap(&p));
        let lost = here.is_none();
        self.path = here.unwrap_or_else(|| at.clone());
        if lost {
            self.search = Search::default();
            self.back.retain(|p| !p.path.starts_with(&at));
        }
        self.refresh();
        self.select_first();
        if let Some(i) = chosen.and_then(|p| self.rows.iter().position(|r| r.path == p)) {
            self.sel = i;
            self.top = i.saturating_sub(offset);
            self.armed = was_armed;
            self.scroll_to_sel();
        }
        true
    }
}

#[cfg(test)]
#[path = "launcher_model_tests.rs"]
mod tests;
