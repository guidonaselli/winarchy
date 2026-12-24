//! Names inside an archive are untrusted: this decides what they become on disk and on screen.

const RESERVED: [&str; 6] = ["con", "prn", "aux", "nul", "conin$", "conout$"];

// deeper than this each level costs a held handle and nothing real goes there
const DEPTH: usize = 256;

/// The components to create for `name`, or `None` when it points outside the destination.
pub fn clean(name: &str) -> Option<Vec<String>> {
    if name.starts_with(['/', '\\']) || name.as_bytes().get(1) == Some(&b':') && name.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    let mut parts = Vec::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            _ if parts.len() == DEPTH => return None,
            _ => parts.push(component(part)),
        }
    }
    (!parts.is_empty()).then_some(parts)
}

/// One name Windows accepts and that means only that file: no streams, devices or silently dropped endings.
pub fn component(part: &str) -> String {
    let mut name: String = part.chars().map(|c| if c < ' ' || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    if name.ends_with(['.', ' ']) {
        let kept = name.trim_end_matches(['.', ' ']).len();
        name = format!("{}{}", &name[..kept], "_".repeat(name.len() - kept));
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_lowercase();
    let port = stem.strip_prefix("com").or_else(|| stem.strip_prefix("lpt"));
    if RESERVED.contains(&stem.as_str()) || port.is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n)) {
        name.insert(0, '_');
    }
    // NTFS takes 255 UTF-16 units per name
    if name.encode_utf16().count() > 255 {
        let extension = name.rfind('.').map(|at| name[at..].to_string()).filter(|e| e.len() <= 32).unwrap_or_default();
        let mut units = extension.encode_utf16().count();
        name = name.chars().take_while(|c| { units += c.len_utf16(); units <= 255 }).collect::<String>() + &extension;
    }
    name
}

/// Control, invisible and direction characters shown as code points, so a name cannot pose as another.
pub fn shown(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' => {
                format!("<U+{:04X}>", c as u32)
            }
            _ => c.to_string(),
        })
        .collect()
}

/// `name (2).ext`, the name tried when `name.ext` is taken.
pub fn numbered(name: &str, number: u32, dir: bool) -> String {
    let at = name.rfind('.').filter(|&at| at > 0 && !dir).unwrap_or(name.len());
    let (stem, extension) = name.split_at(at);
    format!("{stem} ({number}){extension}")
}
