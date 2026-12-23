// Un pedido y una respuesta por conexión. Los dos lados desconfían de lo que llega: todo largo se comprueba.
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

pub const VERSION: u8 = 1;
pub const MAX_REQUEST: usize = 4 * 1024;
pub const MAX_REPLY: usize = 1024 * 1024;
pub const MAX_ROWS: u16 = 500;

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    // sin carpeta busca en todos los discos y ordena como el menú; el texto es literal salvo * y ?
    Search { text: String, folder: String, limit: u16 },
    Status,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub folder: Vec<u16>,
    pub name: Vec<u16>,
    pub is_folder: bool,
}

impl Row {
    pub fn path(&self) -> PathBuf {
        PathBuf::from(OsString::from_wide(&self.folder)).join(OsString::from_wide(&self.name))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Health {
    Ready,
    Reading,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub label: String,
    pub health: Health,
    pub entries: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    // complete es falso mientras algún disco de la búsqueda se está leyendo
    // y unread es verdadero si alguno no se pudo leer
    Rows { rows: Vec<Row>, complete: bool, unread: bool },
    Status(Vec<Volume>),
    // la carpeta está en un disco sin índice
    NotCovered,
    // el servicio es de otra versión, o el pedido no se entiende
    Refused,
}

impl Request {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![VERSION];
        match self {
            Self::Status => out.push(1),
            Self::Search { text, folder, limit } => {
                out.push(0);
                out.extend(limit.to_le_bytes());
                out.extend((folder.len() as u16).to_le_bytes());
                out.extend(folder.as_bytes());
                out.extend(text.as_bytes());
            }
        }
        out
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
        let mut r = Reader(data);
        if data.len() > MAX_REQUEST || r.byte()? != VERSION {
            return None;
        }
        match r.byte()? {
            0 => {
                let limit = r.short()?;
                let len = r.short()?;
                let folder = String::from_utf8(r.take(len as usize)?.to_vec()).ok()?;
                let text = String::from_utf8(r.0.to_vec()).ok()?;
                (1..=MAX_ROWS).contains(&limit).then_some(Self::Search { text, folder, limit })
            }
            1 if r.0.is_empty() => Some(Self::Status),
            _ => None,
        }
    }
}

impl Reply {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![VERSION];
        match self {
            Self::Rows { rows, complete, unread } => {
                out.extend([0, *complete as u8 | (*unread as u8) << 1]);
                for row in rows {
                    let size = 5 + 2 * (row.folder.len() + row.name.len());
                    if out.len() + size > MAX_REPLY {
                        out[2] &= 2;
                        break;
                    }
                    out.push(row.is_folder as u8);
                    for text in [&row.folder, &row.name] {
                        out.extend((text.len() as u16).to_le_bytes());
                        out.extend(text.iter().flat_map(|u| u.to_le_bytes()));
                    }
                }
            }
            Self::Status(volumes) => {
                out.push(1);
                for v in volumes {
                    out.extend([v.health as u8, v.label.len() as u8]);
                    out.extend(v.entries.to_le_bytes());
                    out.extend(v.label.as_bytes());
                }
            }
            Self::NotCovered => out.push(2),
            Self::Refused => out.push(3),
        }
        out
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
        let mut r = Reader(data);
        // un servicio de otra versión contesta con la suya
        if r.byte()? != VERSION {
            return Some(Self::Refused);
        }
        Some(match r.byte()? {
            0 => {
                let flags = r.byte()?;
                let mut rows = Vec::new();
                while !r.0.is_empty() {
                    let is_folder = r.byte()? & 1 != 0;
                    rows.push(Row { is_folder, folder: r.wide()?, name: r.wide()? });
                }
                Self::Rows { rows, complete: flags & 1 != 0, unread: flags & 2 != 0 }
            }
            1 => {
                let mut volumes = Vec::new();
                while !r.0.is_empty() {
                    let health = [Health::Ready, Health::Reading, Health::Failed].get(r.byte()? as usize).copied()?;
                    let len = r.byte()? as usize;
                    let entries = u64::from_le_bytes(r.take(8)?.try_into().ok()?);
                    volumes.push(Volume { label: String::from_utf8(r.take(len)?.to_vec()).ok()?, health, entries });
                }
                Self::Status(volumes)
            }
            2 => Self::NotCovered,
            _ => Self::Refused,
        })
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn short(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn wide(&mut self) -> Option<Vec<u16>> {
        let len = self.short()? as usize * 2;
        Some(self.take(len)?.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn what_is_sent_is_what_arrives_and_a_cut_or_dirty_frame_never_panics() {
        let requests = [Request::Status, Request::Search { text: "año \"x\" !y".into(), folder: r"D:\Mis cosas".into(), limit: 60 }];
        for r in requests {
            let data = r.encode();
            assert_eq!(Request::decode(&data), Some(r));
            for at in 0..data.len() {
                let _ = Request::decode(&data[..at]);
                for v in [0, 1, 0x7F, 0xFF] {
                    let mut bad = data.clone();
                    bad[at] = v;
                    let _ = Request::decode(&bad);
                }
            }
        }
        let replies = [
            // un nombre con medio par sustituto existe en NTFS y tiene que llegar igual
            Reply::Rows { rows: vec![Row { folder: wide(r"C:\"), name: vec![0xD800, 0x61], is_folder: true }], complete: true, unread: true },
            Reply::Rows { rows: vec![], complete: false, unread: false },
            Reply::Status(vec![Volume { label: "C:".into(), health: Health::Failed, entries: u64::MAX }]),
            Reply::NotCovered,
            Reply::Refused,
        ];
        for r in replies {
            let data = r.encode();
            assert_eq!(Reply::decode(&data), Some(r));
            for at in 0..data.len() {
                let _ = Reply::decode(&data[..at]);
                for v in [0, 1, 0x7F, 0xFF] {
                    let mut bad = data.clone();
                    bad[at] = v;
                    let _ = Reply::decode(&bad);
                }
            }
        }
    }

    #[test]
    fn a_request_out_of_range_is_refused() {
        for limit in [0, MAX_ROWS + 1] {
            assert_eq!(Request::decode(&Request::Search { text: "a".into(), folder: String::new(), limit }.encode()), None);
        }
        let mut other = Request::Status.encode();
        other[0] = VERSION + 1;
        assert_eq!(Request::decode(&other), None);
        other = Reply::NotCovered.encode();
        other[0] = VERSION + 1;
        assert_eq!(Reply::decode(&other), Some(Reply::Refused));
    }

    #[test]
    fn a_reply_that_does_not_fit_is_cut_and_says_so() {
        let row = Row { folder: vec![0x61; 30_000], name: vec![0x62; 255], is_folder: false };
        let data = Reply::Rows { rows: vec![row; 40], complete: true, unread: true }.encode();
        assert!(data.len() <= MAX_REPLY);
        let Some(Reply::Rows { rows, complete, unread: true }) = Reply::decode(&data) else { panic!() };
        assert_eq!((rows.len(), complete), (17, false));
    }
}
