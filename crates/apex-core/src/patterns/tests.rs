//! Pattern detector tests on synthetic price series.
//!
//! Each pattern gets a "textbook" example that must break out at the expected
//! bar, and a near-miss that must NOT be reported as that pattern.

use super::testkit::*;
use super::*;

fn flat_volume(_: usize) -> f64 {
    100_000.0
}

#[test]
fn double_bottom() {
    let s = series(
        &path(&[
            (0, 130.0),
            (30, 100.0),
            (45, 115.0),
            (60, 100.5),
            (78, 124.0),
        ]),
        spike(68, 76),
    );
    assert_breaks_out(&s, PatternKind::DoubleBottom, 70..=74);

    // Second low 12% below the first: not a double bottom.
    let s = series(
        &path(&[
            (0, 130.0),
            (30, 100.0),
            (45, 115.0),
            (60, 88.0),
            (80, 124.0),
        ]),
        spike(68, 79),
    );
    assert!(breakouts(&s, PatternKind::DoubleBottom).is_empty());

    // Perfect shape, but the breakout has no volume behind it.
    let s = series(
        &path(&[
            (0, 130.0),
            (30, 100.0),
            (45, 115.0),
            (60, 100.5),
            (78, 124.0),
        ]),
        flat_volume,
    );
    assert!(breakouts(&s, PatternKind::DoubleBottom).is_empty());
}

#[test]
fn double_bottom_shows_as_forming_before_the_breakout() {
    let closes = path(&[
        (0, 130.0),
        (30, 100.0),
        (45, 115.0),
        (60, 100.5),
        (78, 124.0),
    ]);
    let s = series(&closes[..=70], flat_volume); // stop just below the peak
    let result = scan_series(&s, &PatternConfig::default(), 0);
    let forming = result
        .forming
        .iter()
        .find(|m| m.kind == PatternKind::DoubleBottom)
        .expect("forming double bottom");
    assert!(forming.distance_pct < 0.0 && forming.distance_pct > -3.0);
    assert_eq!(forming.points.len(), 3);
}

#[test]
fn triple_bottom() {
    let s = series(
        &path(&[
            (0, 130.0),
            (25, 100.0),
            (37, 113.0),
            (50, 101.0),
            (62, 113.0),
            (75, 100.5),
            (92, 122.0),
        ]),
        spike(80, 90),
    );
    assert_breaks_out(&s, PatternKind::TripleBottom, 84..=88);

    // Middle low 8% lower: not a triple bottom.
    let s = series(
        &path(&[
            (0, 130.0),
            (25, 100.0),
            (37, 113.0),
            (50, 92.0),
            (62, 113.0),
            (75, 100.5),
            (92, 122.0),
        ]),
        spike(80, 90),
    );
    assert!(breakouts(&s, PatternKind::TripleBottom).is_empty());
}

#[test]
fn inverse_head_and_shoulders() {
    let s = series(
        &path(&[
            (0, 130.0),
            (25, 105.0),
            (35, 115.0),
            (50, 95.0),
            (60, 115.0),
            (70, 105.0),
            (82, 122.0),
        ]),
        spike(74, 81),
    );
    assert_breaks_out(&s, PatternKind::InverseHeadShoulders, 75..=80);

    // "Head" barely below the shoulders: no pattern.
    let s = series(
        &path(&[
            (0, 130.0),
            (25, 105.0),
            (35, 115.0),
            (50, 104.0),
            (60, 115.0),
            (70, 105.0),
            (82, 122.0),
        ]),
        spike(74, 81),
    );
    assert!(breakouts(&s, PatternKind::InverseHeadShoulders).is_empty());
}

#[test]
fn cup_and_handle() {
    let cup = [
        (0, 80.0),
        (30, 120.0),
        (40, 104.0),
        (55, 92.0),
        (70, 90.0),
        (85, 92.0),
        (100, 104.0),
        (110, 119.0),
        (118, 112.0),
        (128, 128.0),
    ];
    let s = series(&path(&cup), spike(119, 127));
    assert_breaks_out(&s, PatternKind::CupHandle, 120..=126);

    // A sharp "V" instead of a rounded "U".
    let v = [
        (0, 80.0),
        (30, 120.0),
        (70, 90.0),
        (110, 119.0),
        (118, 112.0),
        (128, 128.0),
    ];
    let s = series(&path(&v), spike(119, 127));
    assert!(breakouts(&s, PatternKind::CupHandle).is_empty());
}

#[test]
fn rounding_bottom() {
    let saucer = [
        (0, 100.0),
        (15, 120.0),
        (30, 104.0),
        (45, 95.0),
        (60, 93.0),
        (75, 95.0),
        (90, 104.0),
        (103, 119.0),
        (110, 126.0),
    ];
    let s = series(&path(&saucer), spike(103, 109));
    assert_breaks_out(&s, PatternKind::RoundingBottom, 103..=108);

    let v = [
        (0, 100.0),
        (15, 120.0),
        (60, 93.0),
        (103, 119.0),
        (110, 126.0),
    ];
    let s = series(&path(&v), spike(103, 109));
    assert!(breakouts(&s, PatternKind::RoundingBottom).is_empty());
}

#[test]
fn ascending_triangle() {
    let s = series(
        &path(&[
            (0, 95.0),
            (20, 120.0),
            (30, 105.0),
            (40, 120.0),
            (50, 112.0),
            (60, 120.0),
            (68, 115.0),
            (78, 127.0),
        ]),
        spike(70, 77),
    );
    assert_breaks_out(&s, PatternKind::AscendingTriangle, 71..=75);

    // Falling lows under a flat top: that's a descending structure.
    let s = series(
        &path(&[
            (0, 95.0),
            (20, 120.0),
            (30, 108.0),
            (40, 120.0),
            (50, 104.0),
            (60, 120.0),
            (68, 100.0),
            (80, 127.0),
        ]),
        spike(72, 79),
    );
    assert!(breakouts(&s, PatternKind::AscendingTriangle).is_empty());
}

#[test]
fn rectangle() {
    let s = series(
        &path(&[
            (0, 90.0),
            (15, 115.0),
            (27, 104.0),
            (40, 115.0),
            (52, 104.5),
            (65, 115.0),
            (75, 104.0),
            (88, 121.0),
        ]),
        spike(80, 87),
    );
    assert_breaks_out(&s, PatternKind::Rectangle, 82..=86);

    // A 35% tall "range" is not a rectangle.
    let s = series(
        &path(&[
            (0, 90.0),
            (15, 140.0),
            (27, 104.0),
            (40, 140.0),
            (52, 104.5),
            (65, 140.0),
            (75, 104.0),
            (95, 146.0),
        ]),
        spike(85, 94),
    );
    assert!(breakouts(&s, PatternKind::Rectangle).is_empty());
}

#[test]
fn symmetrical_triangle() {
    let s = series(
        &path(&[
            (0, 90.0),
            (15, 125.0),
            (28, 100.0),
            (40, 120.0),
            (52, 105.0),
            (64, 116.0),
            (74, 109.0),
            (86, 124.0),
        ]),
        spike(76, 85),
    );
    assert_breaks_out(&s, PatternKind::SymmetricalTriangle, 76..=80);

    // Expanding swings (higher highs, lower lows) are not a triangle.
    let s = series(
        &path(&[
            (0, 90.0),
            (15, 115.0),
            (28, 105.0),
            (40, 120.0),
            (52, 100.0),
            (64, 125.0),
            (74, 95.0),
            (86, 130.0),
        ]),
        spike(76, 85),
    );
    assert!(breakouts(&s, PatternKind::SymmetricalTriangle).is_empty());
}

#[test]
fn falling_wedge() {
    let s = series(
        &path(&[
            (0, 90.0),
            (10, 130.0),
            (22, 112.0),
            (34, 121.0),
            (46, 106.0),
            (58, 113.0),
            (70, 102.0),
            (82, 118.0),
        ]),
        spike(72, 80),
    );
    assert_breaks_out(&s, PatternKind::FallingWedge, 73..=77);

    // Lows falling faster than highs: the lines diverge.
    let s = series(
        &path(&[
            (0, 90.0),
            (10, 130.0),
            (22, 115.0),
            (34, 126.0),
            (46, 104.0),
            (58, 122.0),
            (70, 92.0),
            (82, 124.0),
        ]),
        spike(72, 80),
    );
    assert!(breakouts(&s, PatternKind::FallingWedge).is_empty());
}

#[test]
fn trendline_breakout() {
    let s = series(
        &path(&[
            (0, 100.0),
            (10, 140.0),
            (22, 118.0),
            (34, 130.0),
            (46, 108.0),
            (58, 120.0),
            (70, 100.0),
            (84, 125.0),
        ]),
        spike(73, 82),
    );
    assert_breaks_out(&s, PatternKind::TrendlineBreakout, 76..=80);

    // The middle high is far below the line: only two touches.
    let s = series(
        &path(&[
            (0, 100.0),
            (10, 140.0),
            (22, 118.0),
            (34, 121.0),
            (46, 108.0),
            (58, 120.0),
            (70, 100.0),
            (84, 125.0),
        ]),
        spike(73, 82),
    );
    assert!(breakouts(&s, PatternKind::TrendlineBreakout).is_empty());
}

#[test]
fn bull_flag() {
    let s = series(
        &path(&[
            (0, 100.0),
            (30, 100.0),
            (38, 125.0),
            (48, 118.0),
            (50, 128.0),
        ]),
        spike(49, 50),
    );
    assert_breaks_out(&s, PatternKind::BullFlag, 49..=49);

    // The "flag" gives back 75% of the pole: too deep.
    let s = series(
        &path(&[
            (0, 100.0),
            (30, 100.0),
            (38, 125.0),
            (48, 106.0),
            (50, 128.0),
        ]),
        spike(49, 50),
    );
    assert!(breakouts(&s, PatternKind::BullFlag).is_empty());
}

#[test]
fn bull_pennant() {
    let pennant = [
        (0, 100.0),
        (30, 100.0),
        (38, 125.0),
        (41, 120.5),
        (44, 124.0),
        (47, 121.5),
        (50, 123.0),
        (52, 130.0),
    ];
    let s = series(&path(&pennant), spike(50, 52));
    let bars = breakouts(&s, PatternKind::BullPennant);
    assert!(
        !bars.is_empty() && bars.iter().all(|b| (50..=52).contains(b)),
        "got {bars:?}"
    );
}

#[test]
fn high_tight_flag() {
    let s = series(
        &path(&[(0, 50.0), (20, 50.0), (50, 100.0), (60, 94.0), (62, 104.0)]),
        spike(61, 62),
    );
    assert_breaks_out(&s, PatternKind::HighTightFlag, 62..=62);

    // Only a 50% pole.
    let s = series(
        &path(&[(0, 50.0), (20, 50.0), (50, 75.0), (60, 71.0), (62, 79.0)]),
        spike(61, 62),
    );
    assert!(breakouts(&s, PatternKind::HighTightFlag).is_empty());
}

#[test]
fn volatility_contraction_pattern() {
    let closes = path(&[
        (0, 70.0),
        (30, 100.0),
        (40, 80.0),
        (50, 99.0),
        (58, 89.0),
        (64, 98.5),
        (68, 94.0),
        (73, 98.0),
        (76, 104.0),
    ]);
    let volume = |i: usize| match i {
        30..=40 => 150_000.0, // heavy selling in the first, deepest pullback
        64..=68 => 60_000.0,  // dried up in the last, tightest one
        74..=76 => 400_000.0, // breakout
        _ => 100_000.0,
    };
    let s = series(&closes, volume);
    assert_breaks_out(&s, PatternKind::Vcp, 74..=75);

    // The last pullback (13%) is deeper than the one before: no contraction.
    let closes = path(&[
        (0, 70.0),
        (30, 100.0),
        (40, 80.0),
        (50, 99.0),
        (58, 89.0),
        (64, 98.5),
        (68, 86.0),
        (73, 96.0),
        (76, 104.0),
    ]);
    let s = series(&closes, volume);
    assert!(breakouts(&s, PatternKind::Vcp).is_empty());
}

#[test]
fn resistance_zone_breakout() {
    let s = series(
        &path(&[
            (0, 90.0),
            (12, 110.0),
            (24, 96.0),
            (36, 110.5),
            (48, 99.0),
            (60, 110.2),
            (72, 101.0),
            (84, 118.0),
        ]),
        spike(76, 83),
    );
    assert_breaks_out(&s, PatternKind::ResistanceBreakout, 77..=81);

    // Only two touches of the level.
    let s = series(
        &path(&[
            (0, 90.0),
            (12, 110.0),
            (24, 96.0),
            (36, 104.0),
            (48, 99.0),
            (60, 110.2),
            (72, 101.0),
            (84, 118.0),
        ]),
        spike(76, 83),
    );
    assert!(breakouts(&s, PatternKind::ResistanceBreakout).is_empty());
}

#[test]
fn breakouts_do_not_depend_on_future_bars() {
    // Run the cup & handle series in full, then truncated at every bar:
    // whatever was reported at bar D must be reported identically when the
    // data simply ends at D.
    let cup = [
        (0, 80.0),
        (30, 120.0),
        (40, 104.0),
        (55, 92.0),
        (70, 90.0),
        (85, 92.0),
        (100, 104.0),
        (110, 119.0),
        (118, 112.0),
        (135, 140.0),
        (150, 125.0),
    ];
    let full = series(&path(&cup), spike(119, 140));
    let cfg = PatternConfig::default();
    let all = scan_series(&full, &cfg, 0).breakouts;
    for d in 40..full.len() {
        let mut truncated = full.clone();
        for column in [
            &mut truncated.open,
            &mut truncated.high,
            &mut truncated.low,
            &mut truncated.close,
            &mut truncated.volume,
        ] {
            column.truncate(d + 1);
        }
        truncated.ts.truncate(d + 1);
        let at_d: Vec<(PatternKind, f64)> = scan_series(&truncated, &cfg, d)
            .breakouts
            .iter()
            .map(|m| (m.kind, m.breakout_level))
            .collect();
        let expected: Vec<(PatternKind, f64)> = all
            .iter()
            .filter(|m| m.bar == d)
            .map(|m| (m.kind, m.breakout_level))
            .collect();
        assert_eq!(at_d, expected, "bar {d}");
    }
}
