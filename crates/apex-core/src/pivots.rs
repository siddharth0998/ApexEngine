//! Swing highs and lows ("pivots"): the turning points chart patterns are built from.
//!
//! A bar `i` is a **swing high** when:
//!   1. its high is the highest within `min_bars` bars on each side, and
//!   2. afterwards, before any higher high, price falls at least
//!      `min_move_pct` below it (its *prominence*).
//!
//! Swing lows are the mirror image.
//!
//! **No look-ahead.** We can only *know* bar `i` was a swing high once both
//! conditions have played out, at some later bar. That bar is stored as
//! `confirmed_at`, and the engine only uses a pivot from that bar on. So a
//! scan run on data that ends at day D sees exactly the pivots a backtest
//! sees at day D.

use serde::Serialize;

use crate::config::PivotConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PivotKind {
    High,
    Low,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Pivot {
    /// The bar where the swing high/low happened.
    pub index: usize,
    pub price: f64,
    pub kind: PivotKind,
    /// The first bar at which this pivot is known.
    pub confirmed_at: usize,
}

impl Pivot {
    pub fn is_high(&self) -> bool {
        self.kind == PivotKind::High
    }
    pub fn is_low(&self) -> bool {
        self.kind == PivotKind::Low
    }
}

/// Every swing high and low in the series, sorted by bar index.
pub fn find_pivots(high: &[f64], low: &[f64], cfg: &PivotConfig) -> Vec<Pivot> {
    let mut pivots = Vec::new();
    let n = high.len();
    let w = cfg.min_bars.max(1);
    if n <= 2 * w {
        return pivots;
    }
    for i in w..n - w {
        if let Some(confirmed_at) = confirm_swing_high(high, low, i, w, cfg.min_move_pct) {
            pivots.push(Pivot {
                index: i,
                price: high[i],
                kind: PivotKind::High,
                confirmed_at,
            });
        }
        if let Some(confirmed_at) = confirm_swing_low(high, low, i, w, cfg.min_move_pct) {
            pivots.push(Pivot {
                index: i,
                price: low[i],
                kind: PivotKind::Low,
                confirmed_at,
            });
        }
    }
    pivots
}

/// If bar `i` is a swing high, the bar at which that becomes known.
fn confirm_swing_high(
    high: &[f64],
    low: &[f64],
    i: usize,
    w: usize,
    min_move_pct: f64,
) -> Option<usize> {
    let peak = high[i];
    // Highest of its neighbourhood. `>=` on the left and `>` on the right
    // means a run of equal highs counts only once (at its last bar).
    let left_ok = high[i - w..i].iter().all(|&h| h <= peak);
    let right_ok = high[i + 1..=i + w].iter().all(|&h| h < peak);
    if !left_ok || !right_ok {
        return None;
    }
    // Prominence: walk forward until price has dropped enough, giving up if
    // a higher high comes first.
    let threshold = peak * (1.0 - min_move_pct / 100.0);
    for k in i + 1..high.len() {
        if high[k] > peak {
            return None;
        }
        if low[k] <= threshold {
            return Some(k.max(i + w));
        }
    }
    None // still waiting for the drop: not confirmed yet
}

/// Mirror image of `confirm_swing_high`.
fn confirm_swing_low(
    high: &[f64],
    low: &[f64],
    i: usize,
    w: usize,
    min_move_pct: f64,
) -> Option<usize> {
    let trough = low[i];
    let left_ok = low[i - w..i].iter().all(|&l| l >= trough);
    let right_ok = low[i + 1..=i + w].iter().all(|&l| l > trough);
    if !left_ok || !right_ok {
        return None;
    }
    let threshold = trough * (1.0 + min_move_pct / 100.0);
    for k in i + 1..low.len() {
        if low[k] < trough {
            return None;
        }
        if high[k] >= threshold {
            return Some(k.max(i + w));
        }
    }
    None
}

/// Make highs and lows alternate (H, L, H, L, ...). When two of the same
/// kind are next to each other, keep the more extreme one.
pub fn alternate(sorted_by_index: &[Pivot]) -> Vec<Pivot> {
    let mut out: Vec<Pivot> = Vec::with_capacity(sorted_by_index.len());
    for &pivot in sorted_by_index {
        match out.last_mut() {
            Some(last) if last.kind == pivot.kind => {
                let more_extreme = match pivot.kind {
                    PivotKind::High => pivot.price > last.price,
                    PivotKind::Low => pivot.price < last.price,
                };
                if more_extreme {
                    *last = pivot;
                }
            }
            _ => out.push(pivot),
        }
    }
    out
}

/// Replays pivots in the order they become known, so that at bar `t` the
/// engine sees only what a trader could have seen at bar `t`.
pub struct PivotTracker {
    by_confirmation: Vec<Pivot>,
    next: usize,
    confirmed: Vec<Pivot>,
    known: Vec<Pivot>,
}

impl PivotTracker {
    pub fn new(pivots: &[Pivot]) -> Self {
        let mut by_confirmation = pivots.to_vec();
        by_confirmation.sort_by_key(|p| (p.confirmed_at, p.index));
        PivotTracker {
            by_confirmation,
            next: 0,
            confirmed: Vec::new(),
            known: Vec::new(),
        }
    }

    /// Take in every pivot confirmed at or before bar `t`. Call with
    /// increasing `t`. Returns true if anything changed.
    pub fn advance_to(&mut self, t: usize) -> bool {
        let mut changed = false;
        while self.next < self.by_confirmation.len()
            && self.by_confirmation[self.next].confirmed_at <= t
        {
            let pivot = self.by_confirmation[self.next];
            // Keep `confirmed` sorted by bar index (a pivot can be confirmed
            // later than one that happened after it).
            let position = self
                .confirmed
                .partition_point(|p| (p.index, p.kind as u8) < (pivot.index, pivot.kind as u8));
            self.confirmed.insert(position, pivot);
            self.next += 1;
            changed = true;
        }
        if changed {
            self.known = alternate(&self.confirmed);
        }
        changed
    }

    /// Alternating pivots known at the last `advance_to` bar, oldest first.
    pub fn known(&self) -> &[Pivot] {
        &self.known
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bars that follow a path of closes; high/low are close +/- 0.5%.
    fn bars(closes: &[f64]) -> (Vec<f64>, Vec<f64>) {
        (
            closes.iter().map(|c| c * 1.005).collect(),
            closes.iter().map(|c| c * 0.995).collect(),
        )
    }

    /// Straight lines between (bar, price) waypoints.
    fn path(points: &[(usize, f64)]) -> Vec<f64> {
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

    #[test]
    fn finds_a_simple_zigzag_with_correct_confirmation_bar() {
        let closes = path(&[(0, 100.0), (20, 120.0), (40, 100.0), (60, 125.0)]);
        let (high, low) = bars(&closes);
        let cfg = PivotConfig {
            min_bars: 4,
            min_move_pct: 4.0,
        };
        let pivots = find_pivots(&high, &low, &cfg);

        assert_eq!(pivots.len(), 2);
        let top = pivots[0];
        assert_eq!((top.index, top.kind), (20, PivotKind::High));
        // The drop of 4% from 120.6 (= 120 * 1.005) to the low happens a few
        // bars after 20; confirmation can't be earlier than bar 24 (min_bars).
        assert!(
            top.confirmed_at >= 24 && top.confirmed_at <= 26,
            "confirmed at {}",
            top.confirmed_at
        );
        assert_eq!((pivots[1].index, pivots[1].kind), (40, PivotKind::Low));
    }

    #[test]
    fn small_wiggles_are_not_pivots() {
        // 2% wiggles with a 4% prominence requirement: nothing.
        let closes = path(&[
            (0, 100.0),
            (10, 102.0),
            (20, 100.0),
            (30, 102.0),
            (40, 100.0),
        ]);
        let (high, low) = bars(&closes);
        assert!(find_pivots(&high, &low, &PivotConfig::default()).is_empty());
    }

    #[test]
    fn pivots_known_at_t_do_not_depend_on_later_data() {
        let closes = path(&[
            (0, 100.0),
            (15, 130.0),
            (30, 110.0),
            (45, 140.0),
            (55, 120.0),
            (70, 150.0),
        ]);
        let (high, low) = bars(&closes);
        let cfg = PivotConfig::default();
        let full = find_pivots(&high, &low, &cfg);
        for t in 0..closes.len() {
            let truncated = find_pivots(&high[..=t], &low[..=t], &cfg);
            let known_full: Vec<_> = full.iter().filter(|p| p.confirmed_at <= t).collect();
            let known_truncated: Vec<_> =
                truncated.iter().filter(|p| p.confirmed_at <= t).collect();
            assert_eq!(known_full, known_truncated, "differs at bar {t}");
        }
    }

    #[test]
    fn alternate_keeps_the_more_extreme_of_two_same_kind_pivots() {
        let p = |index, price, kind| Pivot {
            index,
            price,
            kind,
            confirmed_at: index,
        };
        let merged = alternate(&[
            p(1, 10.0, PivotKind::Low),
            p(2, 20.0, PivotKind::High),
            p(3, 25.0, PivotKind::High),
            p(4, 12.0, PivotKind::Low),
        ]);
        let prices: Vec<f64> = merged.iter().map(|p| p.price).collect();
        assert_eq!(prices, vec![10.0, 25.0, 12.0]);
    }

    #[test]
    fn tracker_reveals_pivots_in_confirmation_order() {
        let closes = path(&[(0, 100.0), (20, 120.0), (40, 100.0), (60, 125.0)]);
        let (high, low) = bars(&closes);
        let pivots = find_pivots(&high, &low, &PivotConfig::default());
        let mut tracker = PivotTracker::new(&pivots);
        tracker.advance_to(21);
        assert!(tracker.known().is_empty()); // the top at bar 20 isn't confirmed yet
        tracker.advance_to(30);
        assert_eq!(tracker.known().len(), 1);
        tracker.advance_to(59);
        assert_eq!(tracker.known().len(), 2);
    }
}
