// De lo escrito a filas. El texto se arma como términos sueltos: nada de lo que se escribe es un operador.
use fmf_contract::options::{CaseMode, SortKey};
use fmf_core::wtf8::wtf8_to_utf16;
use fmf_runtime::engine::{Engine, EngineError, VolumeState};
use fmf_runtime::query::{Ast, QueryOptions, Term};
use index_client::{Health, Reply, Request, Row, Volume};
use std::num::NonZeroU32;

// con menos resultados que estos se busca también donde casi nunca hay un documento
const ENOUGH: usize = 5;
const BROAD: u16 = 1000;
const MAX_WORDS: usize = 32;
const NOISE: [&str; 10] = [
    r"\AppData\",
    r"\ProgramData\",
    r"\node_modules\",
    r"\.git\",
    r"\$Recycle.Bin\",
    r"C:\Windows\",
    r"C:\Program Files",
    r"\target\debug\",
    r"\target\release\",
    r"\__pycache__\",
];

pub fn answer(engine: &Engine, request: &[u8]) -> Reply {
    match Request::decode(request) {
        Some(Request::Status) => Reply::Status(
            engine
                .status()
                .into_iter()
                .map(|(label, state, entries)| Volume { label, health: health(state), entries })
                .collect(),
        ),
        Some(Request::Search { text, folder, limit }) => search(engine, &text, &folder, limit, BROAD),
        None => Reply::Refused,
    }
}

fn health(state: VolumeState) -> Health {
    match state {
        VolumeState::Ready => Health::Ready,
        VolumeState::Scanning | VolumeState::Rescanning => Health::Reading,
        VolumeState::Failed => Health::Failed,
    }
}

fn search(engine: &Engine, text: &str, folder: &str, limit: u16, broad: u16) -> Reply {
    let status = engine.status();
    let reading = |only: Option<&str>| status.iter().any(|(l, s, _)| only.is_none_or(|o| o.eq_ignore_ascii_case(l)) && health(*s) == Health::Reading);
    let words = words(text);
    // en una carpeta no hace falta: su disco sin leer ya se rechaza abajo
    let unread = folder.is_empty() && status.iter().any(|s| health(s.1) == Health::Failed);
    let (stages, complete) = if folder.is_empty() {
        if !status.iter().any(|s| health(s.1) != Health::Failed) {
            return Reply::NotCovered;
        }
        (menu_stages(text, &words), !reading(None))
    } else {
        let drive = folder.get(..2).unwrap_or_default();
        if !status.iter().any(|(l, s, _)| l.eq_ignore_ascii_case(drive) && health(*s) != Health::Failed) {
            return Reply::NotCovered;
        }
        let inside = Term::Path(format!("{}\\", folder.trim_end_matches('\\')));
        (vec![std::iter::once(inside).chain(words.iter().cloned()).collect()], !reading(Some(drive)))
    };
    let mut rows: Vec<Row> = Vec::new();
    let single = text.trim().chars().count() == 1;
    // con una letra común la búsqueda amplia nunca entra entera
    let common = single && text.trim().chars().all(|c| c.is_ascii_alphabetic());
    if folder.is_empty() && !words.is_empty() && !common {
        // si la búsqueda amplia entra entera, las otras etapas son estas mismas filas en otro orden
        match run(engine, words.clone(), broad) {
            Ok(all) if all.len() < broad as usize => return Reply::Rows { rows: in_stages(text, all, limit), complete, unread },
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, "search failed");
                return Reply::Refused;
            }
        }
    }
    if !words.is_empty() {
        let last = stages.len() - 1;
        for (i, terms) in stages.into_iter().enumerate() {
            match run(engine, terms, limit) {
                Ok(found) => {
                    for row in found {
                        if rows.len() < limit as usize && !rows.contains(&row) {
                            rows.push(row);
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "search failed");
                    return Reply::Refused;
                }
            }
            // una sola letra está en casi todos los nombres: alcanza con los que empiezan con ella
            if i < last && rows.len() >= ENOUGH && (i + 1 == last || single) {
                break;
            }
        }
    }
    Reply::Rows { rows, complete, unread }
}

fn in_stages(text: &str, all: Vec<Row>, limit: u16) -> Vec<Row> {
    let start = clean(text).to_lowercase();
    let noise = NOISE.map(str::to_ascii_lowercase);
    let stage = |row: &Row| {
        let path = row.path().to_string_lossy().to_lowercase();
        if noise.iter().any(|n| path.contains(n)) {
            2
        } else {
            u8::from(!String::from_utf16_lossy(&row.name).to_lowercase().starts_with(&start))
        }
    };
    let mut rows: Vec<(u8, Row)> = all.into_iter().map(|r| (stage(&r), r)).collect();
    rows.sort_by_key(|r| r.0);
    if rows.iter().filter(|r| r.0 < 2).count() >= ENOUGH {
        rows.retain(|r| r.0 < 2);
    }
    rows.into_iter().map(|r| r.1).take(limit as usize).collect()
}

// Ningún nombre lleva " ni /: lo primero se ignora y lo segundo separa carpetas.
fn clean(text: &str) -> String {
    text.trim().replace('"', "").replace('/', "\\")
}

fn words(text: &str) -> Vec<Term> {
    let text = clean(text);
    let words: Vec<&str> = text.split_whitespace().take(MAX_WORDS).collect();
    // sin una palabra suelta que busque por nombre, el final de la ruta va en el nombre: comparar rutas enteras es diez veces más lento
    let ends = words.iter().all(|w| w.contains('\\')).then(|| words.last()?.rsplit('\\').next()).flatten().filter(|end| !end.is_empty());
    words
        .iter()
        .copied()
        .chain(ends)
        .map(|w| match (w.contains(['*', '?']), w.contains('\\')) {
            (true, true) => Term::PathWildcard(w.to_owned()),
            (true, false) => Term::Wildcard(w.to_owned()),
            (false, true) => Term::Path(w.to_owned()),
            (false, false) => Term::Name(w.to_owned()),
        })
        .collect()
}

// Lo que empieza igual va aparte: entre miles de coincidencias recientes, un nombre exacto pero viejo quedaría afuera.
fn menu_stages(text: &str, words: &[Term]) -> Vec<Vec<Term>> {
    let quiet = |mut terms: Vec<Term>| {
        terms.extend(NOISE.iter().map(|n| Term::Not(Box::new(Term::Path((*n).to_owned())))));
        terms
    };
    let start = clean(text);
    let mut stages = Vec::new();
    if !start.contains(['\\', '*', '?']) {
        stages.push(quiet(vec![Term::Wildcard(format!("{start}*"))]));
    }
    stages.push(quiet(words.to_vec()));
    stages.push(words.to_vec());
    stages
}

fn run(engine: &Engine, terms: Vec<Term>, limit: u16) -> Result<Vec<Row>, EngineError> {
    let ast = Ast { groups: vec![terms] };
    let options = QueryOptions {
        sort: SortKey::Mtime,
        desc: true,
        case: CaseMode::Insensitive,
        include_hidden_system: true,
        limit: NonZeroU32::new(u32::from(limit)),
        ..QueryOptions::default()
    };
    let once = || engine.query_ast(&ast, &options)?.live_page(0, limit as usize);
    // una relectura del disco entre buscar y traer las filas deja vieja la lista
    let page = match once() {
        Err(EngineError::Stale) => once()?,
        other => other?,
    };
    let wide = |bytes: &[u8]| {
        let mut out = Vec::with_capacity(bytes.len());
        wtf8_to_utf16(bytes, &mut out).ok().map(|()| out)
    };
    Ok(page
        .into_iter()
        .filter_map(|r| Some(Row { folder: wide(&r.parent_path)?, name: wide(&r.name)?, is_folder: r.flags & 1 != 0 }))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmf_runtime::engine::EngineConfig;
    use fmf_runtime::index::testutil::{TestDir, raw, u16s};
    use fmf_runtime::index::{VolumeIndex, VolumeIndexBuilder};
    use std::sync::Arc;

    const ROOT: u64 = 5;

    // (carpeta padre por posición, nombre, es carpeta, fecha); 0 = raíz
    fn volume(label: &str, rows: &[(usize, &str, bool, i64)]) -> VolumeIndex {
        let mut b = VolumeIndexBuilder::new_synthetic(label, ROOT);
        for (i, (parent, name, dir, at)) in rows.iter().enumerate() {
            let parent = if *parent == 0 { ROOT } else { 99 + *parent as u64 };
            b.push(raw(100 + i as u64, parent, &u16s(name), *dir, 0, *at));
        }
        b.finish()
    }

    fn engine(dir: &TestDir) -> Arc<Engine> {
        let e = Engine::new(EngineConfig { index_dir: dir.path().to_owned() }).unwrap();
        e.insert_ready_volume(
            "C:",
            volume(
                "C:",
                &[
                    (0, "Users", true, 1),
                    (1, "AppData", true, 1),
                    (2, "informe cache.txt", false, 900),
                    (1, "Informe viejo.txt", false, 10),
                    (1, "copia del informe.txt", false, 500),
                    (1, "a!b size.txt", false, 5),
                    (1, "año nuevo", true, 7),
                ],
            ),
        );
        e.insert_ready_volume("D:", volume("D:", &[(0, "src", true, 1), (1, "main.rs", false, 50), (0, "src2", true, 1), (3, "main.rs", false, 60)]));
        e
    }

    fn found(e: &Engine, text: &str, folder: &str) -> Vec<String> {
        let request = Request::Search { text: text.into(), folder: folder.into(), limit: 60 }.encode();
        let Reply::Rows { rows, complete: true, .. } = answer(e, &request) else { panic!("{text}: no rows") };
        rows.iter().map(|r| r.path().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn the_menu_order_is_starts_with_then_recent_then_the_noisy_folders() {
        let dir = TestDir::new();
        let e = engine(&dir);
        assert_eq!(found(&e, "informe", ""), [r"C:\Users\Informe viejo.txt", r"C:\Users\copia del informe.txt", r"C:\Users\AppData\informe cache.txt"]);
        assert_eq!(found(&e, " INFORME  copia ", ""), [r"C:\Users\copia del informe.txt"]);
        assert_eq!(found(&e, "main", ""), [r"D:\src2\main.rs", r"D:\src\main.rs"]);
    }

    #[test]
    fn what_is_typed_is_literal_except_wildcards_and_folders() {
        let dir = TestDir::new();
        let e = engine(&dir);
        assert_eq!(found(&e, "a!b", ""), [r"C:\Users\a!b size.txt"]);
        for none in ["!informe", "size:>1", "ext:rs", "regex:.*", "a|b", "folder:"] {
            assert_eq!(found(&e, none, ""), [""; 0], "{none}");
        }
        assert_eq!(found(&e, "\"año\"", ""), [r"C:\Users\año nuevo"]);
        assert_eq!(found(&e, "*.rs", "").len(), 2);
        assert_eq!(found(&e, "src/main", ""), [r"D:\src\main.rs"]);
        assert_eq!(found(&e, r"src\*.rs", ""), [r"D:\src\main.rs"]);
        // el final va en el nombre; con la barra al final se lista lo de adentro
        assert_eq!(found(&e, r"d:\src", ""), [r"D:\src2", r"D:\src"]);
        assert_eq!(found(&e, r"src\", ""), [r"D:\src\main.rs"]);
        assert_eq!(found(&e, r"src\ main", ""), [r"D:\src\main.rs"]);
        for nothing in ["", "   ", "\"\"", "\u{3000}"] {
            assert_eq!(found(&e, nothing, ""), [""; 0]);
        }
    }

    #[test]
    fn a_folder_limits_the_search_to_what_is_inside() {
        let dir = TestDir::new();
        let e = engine(&dir);
        for folder in [r"D:\src", r"d:\SRC\"] {
            assert_eq!(found(&e, "main", folder), [r"D:\src\main.rs"]);
        }
        assert_eq!(found(&e, "main", r"D:\"), [r"D:\src2\main.rs", r"D:\src\main.rs"]);
        for outside in [r"E:\x", r"\\server\share", "x", "ñ"] {
            let request = Request::Search { text: "main".into(), folder: outside.into(), limit: 60 }.encode();
            assert_eq!(answer(&e, &request), Reply::NotCovered, "{outside}");
        }
    }

    #[test]
    fn the_limit_holds_and_a_broken_request_is_refused() {
        let dir = TestDir::new();
        let e = engine(&dir);
        let request = Request::Search { text: "e".into(), folder: String::new(), limit: 2 }.encode();
        let Reply::Rows { rows, .. } = answer(&e, &request) else { panic!() };
        assert_eq!(rows.len(), 2);
        // por etapas o en una sola pasada, sale lo mismo
        for text in ["informe", "main", "in", "src", r"d:\src", "*.rs"] {
            assert_eq!(search(&e, text, "", 60, 1), search(&e, text, "", 60, BROAD), "{text}");
        }
        // el mismo término repetido 1.500 veces no tumba ni demora la búsqueda
        assert!(!found(&e, &"a ".repeat(1500), r"C:\").is_empty());
        for bad in [&[][..], &[9, 9], &[1, 0, 0, 0, 0, 0]] {
            assert_eq!(answer(&e, bad), Reply::Refused);
        }
        let Reply::Status(v) = answer(&e, &Request::Status.encode()) else { panic!() };
        assert_eq!((v.len(), v[0].label.as_str(), v[0].health, v[0].entries), (2, "C:", Health::Ready, 8));
    }

    #[test]
    fn without_any_volume_nothing_is_covered() {
        let dir = TestDir::new();
        let e = Engine::new(EngineConfig { index_dir: dir.path().to_owned() }).unwrap();
        let request = Request::Search { text: "a".into(), folder: String::new(), limit: 2 }.encode();
        assert_eq!(answer(&e, &request), Reply::NotCovered);
    }
}
