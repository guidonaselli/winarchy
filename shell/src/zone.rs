// Horas entre zonas con el ICU de Windows. Enfoque de `calendar/zone.rs` de PixelPerch (MIT, ver THIRD_PARTY_NOTICES.md).
// Los instantes son minutos desde 1970: UTC, o la hora de reloj de una zona.

use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::PCSTR;
use windows::Win32::Globalization::*;

const DAY: i64 = 1440;

struct Cal(*mut *mut core::ffi::c_void);

impl Drop for Cal {
    fn drop(&mut self) {
        unsafe { ucal_close(self.0) }
    }
}

thread_local!(static OPEN: RefCell<HashMap<String, Cal>> = RefCell::new(HashMap::new()));

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn text(fill: impl FnOnce(*mut u16, i32, *mut UErrorCode) -> i32) -> Option<String> {
    let mut buf = [0u16; 128];
    let mut status = U_ZERO_ERROR;
    let len = fill(buf.as_mut_ptr(), buf.len() as i32, &mut status);
    (status.0 <= 0 && len > 0 && len as usize <= buf.len()).then(|| String::from_utf16_lossy(&buf[..len as usize]))
}

// Zona de esta máquina.
pub fn host() -> String {
    text(|buf, cap, status| unsafe { ucal_getHostTimeZone(buf, cap, status) }).unwrap_or_else(|| "Etc/UTC".into())
}

// TZID de un feed (IANA, o nombre de Windows como manda Outlook) → nombre IANA que ICU conoce.
pub fn resolve(tzid: &str) -> Option<String> {
    let name = wide(tzid.trim_matches('"'));
    if name.is_empty() || name.len() > 64 {
        return None;
    }
    let iana = text(|buf, cap, status| unsafe { ucal_getCanonicalTimeZoneID(name.as_ptr(), name.len() as i32, buf, cap, std::ptr::null_mut(), status) });
    iana.or_else(|| text(|buf, cap, status| unsafe { ucal_getTimeZoneIDForWindowsID(name.as_ptr(), name.len() as i32, PCSTR::null(), buf, cap, status) }))
}

// Minutos que la zona va por delante de UTC en ese instante.
fn ahead(zone: &str, at: i64) -> i64 {
    OPEN.with_borrow_mut(|open| {
        if !open.contains_key(zone) {
            let id = wide(zone);
            let mut status = U_ZERO_ERROR;
            let cal = unsafe { ucal_open(id.as_ptr(), id.len() as i32, PCSTR(c"en".as_ptr().cast()), UCAL_GREGORIAN, &mut status) };
            if status.0 > 0 || cal.is_null() {
                return 0;
            }
            open.insert(zone.to_string(), Cal(cal));
        }
        let cal = open[zone].0;
        let mut status = U_ZERO_ERROR;
        unsafe {
            ucal_setMillis(cal, (at * 60_000) as f64, &mut status);
            let zone = ucal_get(cal as *const _, UCAL_ZONE_OFFSET, &mut status);
            let dst = ucal_get(cal as *const _, UCAL_DST_OFFSET, &mut status);
            if status.0 > 0 { 0 } else { (zone + dst) as i64 / 60_000 }
        }
    })
}

// Hora de reloj de la zona para un instante UTC.
pub fn clock(zone: &str, utc: i64) -> i64 {
    utc + ahead(zone, utc)
}

// Instante UTC de una hora de reloj: la repetida toma la primera; la salteada, una hora después.
pub fn utc(zone: &str, wall: i64) -> i64 {
    let when = |at: i64| [at - DAY, at + DAY].into_iter().map(|p| at - ahead(zone, p)).filter(|u| clock(zone, *u) == at).min();
    when(wall).or_else(|| when(wall + 60)).unwrap_or(wall)
}
