//! Helpers for building synthetic price series in tests.

use crate::bar::{Bar, BarSeries, Timeframe};
use crate::config::PatternConfig;
use crate::patterns::{PatternKind, scan_series};

/// Closing prices along straight lines between (bar, price) waypoints.
pub fn path(points: &[(usize, f64)]) -> Vec<f64> {
    let mut out = Vec::new();
    for pair in points.windows(2) {
        let ((x1, y1), (x2, y2)) = (pair[0], pair[1]);
        for x in x1..x2 {
            out.push(y1 + (y2 - y1) * (x - x1) as f64 / (x2 - x1) as f64);
        }
    }
    out.push(points.last().unwrap().1);
    out
}

/// Turn closes into OHLCV bars: a tiny deterministic wiggle on the close,
/// open = previous close, high/low 0.4% beyond the body, and the given volume.
pub fn series(closes: &[f64], volume: impl Fn(usize) -> f64) -> BarSeries {
    let mut bars = Vec::with_capacity(closes.len());
    let mut previous = closes[0];
    for (i, &c) in closes.iter().enumerate() {
        let close = c * (1.0 + 0.0015 * (1.7 * i as f64).sin());
        let open = previous;
        bars.push(Bar {
            ts: i as i64 * 86_400_000,
            open,
            high: open.max(close) * 1.004,
            low: open.min(close) * 0.996,
            close,
            volume: volume(i),
        });
        previous = close;
    }
    BarSeries::from_bars("TEST", Timeframe::Daily, &bars)
}

/// Normal volume, with a 4x spike on bars `from..=to` (the breakout zone).
pub fn spike(from: usize, to: usize) -> impl Fn(usize) -> f64 {
    move |i| {
        if (from..=to).contains(&i) {
            400_000.0
        } else {
            100_000.0
        }
    }
}

/// Bars at which `kind` broke out, using the default config.
pub fn breakouts(s: &BarSeries, kind: PatternKind) -> Vec<usize> {
    breakouts_with(s, kind, &PatternConfig::default())
}

pub fn breakouts_with(s: &BarSeries, kind: PatternKind, cfg: &PatternConfig) -> Vec<usize> {
    scan_series(s, cfg, 0)
        .breakouts
        .iter()
        .filter(|m| m.kind == kind)
        .map(|m| m.bar)
        .collect()
}

/// Assert exactly one breakout of `kind`, inside `expected` bars.
pub fn assert_breaks_out(
    s: &BarSeries,
    kind: PatternKind,
    expected: std::ops::RangeInclusive<usize>,
) {
    let bars = breakouts(s, kind);
    assert!(
        bars.len() == 1 && expected.contains(&bars[0]),
        "{:?}: expected one breakout in {:?}, got {:?}",
        kind,
        expected,
        bars
    );
}
