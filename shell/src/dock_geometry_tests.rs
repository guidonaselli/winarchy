use super::*;

const MONITORS: [MonRect; 6] = [
    (0, 0, 1920, 1080),
    (-2560, -360, 0, 1080),
    (1920, 0, 3000, 1920),
    (0, 0, 3840, 2160),
    (0, 0, 1366, 768),
    (0, 0, 5120, 1440),
];

fn every_layout(mut check: impl FnMut(usize, MonRect, bool, bool, &Layout, &str)) {
    for mon in MONITORS {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for gap in [0, 4, 12] {
                for (bottom, reserve) in [(true, true), (true, false), (false, true), (false, false)] {
                    for n in 0..80 {
                        let case = format!("n={n} mon={mon:?} scale={scale} gap={gap} bottom={bottom} reserve={reserve}");
                        check(n, mon, bottom, reserve, &layout_for(n, scale, mon, bottom, gap, reserve), &case);
                    }
                }
            }
        }
    }
}

#[test]
fn the_bar_stays_inside_its_monitor() {
    every_layout(|_, mon, _, _, l, case| {
        assert!(l.bar.x >= mon.0 && l.bar.x + l.bar.w <= mon.2, "{case}: {:?}", l.bar);
        assert!(l.bar.y >= mon.1 && l.bar.y + l.bar.h <= mon.3, "{case}: {:?}", l.bar);
    });
}

#[test]
fn every_app_is_either_shown_or_counted_in_the_overflow() {
    every_layout(|n, _, _, _, l, case| {
        let shown = l.cells.len() - usize::from(l.overflow > 0);
        assert_eq!(shown + l.overflow, n, "{case}");
    });
}

#[test]
fn cells_do_not_overlap_and_stay_inside_the_bar() {
    every_layout(|_, _, _, reserve, l, case| {
        let mut row = vec![l.brand];
        row.extend(&l.cells);
        if !reserve {
            row.push(l.tray);
        }
        assert!(row.windows(2).all(|pair| pair[0].x + pair[0].w <= pair[1].x), "{case}: {row:?}");
        assert!(row.iter().all(|c| c.x >= 0 && c.y >= 0 && c.x + c.w <= l.bar.w && c.y + c.h <= l.bar.h), "{case}: {row:?}");
    });
}

#[test]
fn clicking_the_centre_of_a_cell_hits_that_cell() {
    every_layout(|_, _, _, reserve, l, case| {
        let hit = |c: &R| hit_test(l, l.bar.x + c.x + c.w / 2, l.bar.y + c.y + c.h / 2);
        assert_eq!(hit(&l.brand), Some(Hit::Brand), "{case}");
        for (i, cell) in l.cells.iter().enumerate() {
            let expected = if l.overflow > 0 && i == l.cells.len() - 1 { Hit::Overflow } else { Hit::Item(i) };
            assert_eq!(hit(cell), Some(expected), "{case} cell {i}");
        }
        if !reserve {
            assert_eq!(hit(&l.tray), Some(Hit::Tray), "{case}");
        }
    });
}
