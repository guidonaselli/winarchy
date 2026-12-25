use super::*;
use windows::Win32::System::Com::COINIT_MULTITHREADED;

#[test]
fn a_saved_thumbnail_decodes_at_its_size_and_the_oldest_are_pruned() {
    let dir = std::env::temp_dir().join(format!("winarchy-news-img-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.jpg");
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        write_jpeg(&file, &vec![0xff20_40c0; 32 * 18], 32, 18).unwrap();
        let back = crate::center_images::load_file(file.to_str().unwrap(), 16, 9).unwrap();
        assert_eq!(back.len(), 16 * 9);
        assert!((back[0] >> 16 & 255).abs_diff(0x20) < 8 && (back[0] & 255).abs_diff(0xc0) < 8, "{:08x}", back[0]);
    }
    assert!(picture(&std::fs::read(&file).unwrap()) && !picture(b"<html>") && !picture(b"GIF89a"));
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(dir.join("b.jpg"), "x").unwrap();
    prune(&dir, 1);
    assert!(!file.exists() && dir.join("b.jpg").exists());
    std::fs::remove_dir_all(dir).unwrap();
}
