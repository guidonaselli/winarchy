use super::*;

#[test]
fn numeric_badges_keep_the_count_from_either_xml_quote_style() {
    assert_eq!(badge_value(r#"<?xml version="1.0"?><badge value="12"/>"#), Some(Badge::Count(12)));
    assert_eq!(badge_value("<badge value='1'/>"), Some(Badge::Count(1)));
}

#[test]
fn a_zero_or_none_badge_clears_the_count() {
    assert_eq!(badge_value(r#"<badge value="0"/>"#), None);
    assert_eq!(badge_value(r#"<badge value="none"/>"#), None);
}

#[test]
fn a_glyph_badge_keeps_its_name() {
    assert_eq!(badge_value(r#"<badge value="attention"/>"#), Some(Badge::Glyph("attention".to_string())));
}

#[test]
fn missing_or_invalid_badge_values_have_no_badge() {
    for xml in ["", "<badge/>", r#"<badge value=""/>"#, r#"<badge value="-1"/>"#, r#"<badge value="1.5"/>"#, r#"<badge value="4294967296"/>"#, r#"<toast value="12"/>"#] {
        assert_eq!(badge_value(xml), None, "{xml}");
    }
}

#[test]
fn an_expired_latest_badge_does_not_restore_an_older_count() {
    let path = std::env::temp_dir().join(format!("winarchy-wpn-badges-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    unsafe {
        let lib = LoadLibraryW(w!("winsqlite3.dll")).unwrap();
        type Open = unsafe extern "system" fn(*const c_char, *mut *mut c_void) -> c_int;
        type Exec = unsafe extern "system" fn(*mut c_void, *const c_char, *mut c_void, *mut c_void, *mut *mut c_char) -> c_int;
        type Close = unsafe extern "system" fn(*mut c_void) -> c_int;
        let open: Open = std::mem::transmute(GetProcAddress(lib, PCSTR(b"sqlite3_open\0".as_ptr())).unwrap());
        let exec: Exec = std::mem::transmute(GetProcAddress(lib, PCSTR(b"sqlite3_exec\0".as_ptr())).unwrap());
        let close: Close = std::mem::transmute(GetProcAddress(lib, PCSTR(b"sqlite3_close\0".as_ptr())).unwrap());
        let mut db = std::ptr::null_mut();
        let filename = CString::new(path.to_str().unwrap()).unwrap();
        assert_eq!(open(filename.as_ptr(), &mut db), 0);
        let sql = CString::new(r#"
            CREATE TABLE NotificationHandler (RecordId INTEGER, PrimaryId TEXT);
            CREATE TABLE Notification (Id INTEGER, HandlerId INTEGER, Type TEXT, ArrivalTime INTEGER, ExpiryTime INTEGER, Payload TEXT);
            INSERT INTO NotificationHandler VALUES (1, 'Chat.App!Main'), (2, 'Mail.App!Main'), (3, 'Cleared.App!Main'), (4, 'Expired.App!Main');
            INSERT INTO Notification VALUES
                (1, 1, 'badge', 10, 0, '<badge value="2"/>'),
                (2, 1, 'badge', 20, 0, '<badge value="7"/>'),
                (3, 1, 'badge', 20, 0, '<badge value="9"/>'),
                (4, 1, 'badge', 30, 100, '<badge value="99"/>'),
                (5, 2, 'badge', 10, 101, '<badge value="attention"/>'),
                (6, 3, 'badge', 10, 0, '<badge value="3"/>'),
                (7, 3, 'badge', 20, 0, '<badge value="0"/>'),
                (8, 4, 'badge', 10, 100, '<badge value="4"/>'),
                (9, 2, 'toast', 50, 0, '<badge value="88"/>');
        "#).unwrap();
        let result = exec(db, sql.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        let closed = close(db);
        assert_eq!(result, 0);
        assert_eq!(closed, 0);
    }
    let before_expiry = live_badges(path.to_str().unwrap(), 99);
    let at_expiry = live_badges(path.to_str().unwrap(), 100);
    std::fs::remove_file(path).unwrap();
    assert_eq!(before_expiry, Some(std::collections::HashMap::from([
        ("chat.app!main".to_string(), Badge::Count(99)),
        ("expired.app!main".to_string(), Badge::Count(4)),
        ("mail.app!main".to_string(), Badge::Glyph("attention".to_string())),
    ])));
    assert_eq!(at_expiry, Some(std::collections::HashMap::from([
        ("mail.app!main".to_string(), Badge::Glyph("attention".to_string())),
    ])));
}
