use super::*;
use crate::wpn::Badge;

fn item(aumid: Option<&str>) -> Item {
    Item {
        key: "pin:chat.lnk".to_string(),
        exe: r"C:\Apps\Chat.exe".to_string(),
        aumid: aumid.map(str::to_string),
        wins: Vec::new(),
        active: false,
        other_ws: false,
        pin: Some("chat.lnk".to_string()),
    }
}

#[test]
fn a_pinned_app_finds_its_badge_by_case_insensitive_aumid() {
    let badges = HashMap::from([("chat.app!main".to_string(), Badge::Count(7))]);
    assert_eq!(app_badge(&item(Some("Chat.App!Main")), &badges), Some(&Badge::Count(7)));
}

#[test]
fn an_app_without_a_matching_identity_has_no_badge() {
    let badges = HashMap::from([("chat.app!main".to_string(), Badge::Count(7))]);
    assert_eq!(app_badge(&item(Some("Other.App!Main")), &badges), None);
    assert_eq!(app_badge(&item(None), &badges), None);
}

#[test]
fn a_cleared_snapshot_removes_the_badge_from_the_same_pinned_app() {
    let app = item(Some("Chat.App!Main"));
    let mut badges = HashMap::from([("chat.app!main".to_string(), Badge::Count(7))]);
    assert_eq!(app_badge(&app, &badges), Some(&Badge::Count(7)));
    badges.clear();
    assert_eq!(app_badge(&app, &badges), None);
}

#[test]
fn numeric_badges_show_the_count_until_the_two_digit_limit() {
    assert_eq!(badge_label(&Badge::Count(1)), "1");
    assert_eq!(badge_label(&Badge::Count(99)), "99");
    assert_eq!(badge_label(&Badge::Count(100)), "99+");
    assert_eq!(badge_label(&Badge::Count(u32::MAX)), "99+");
}

#[test]
fn a_glyph_badge_is_drawn_as_a_dot() {
    assert_eq!(badge_label(&Badge::Glyph("attention".to_string())), "•");
}
