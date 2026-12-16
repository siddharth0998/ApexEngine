//! Bullish chart-pattern detection.
//!
//! How it works, in three steps:
//!
//! 1. **Swing points.** `pivots.rs` finds swing highs/lows, each with the bar
//!    at which it became known (`confirmed_at`).
//! 2. **Shapes.** Each detector (one file per family) looks at the swing
//!    points known at bar `t` and proposes `Shape`s: "a double bottom made of
//!    these three points, with its breakout line at this price". Rules follow
//!    Bulkowski's *Encyclopedia of Chart Patterns*, with every threshold in
//!    `config/patterns.yaml`.
//! 3. **Breakout check** (`evaluate`, shared by all patterns). Bar `t` is a
//!    breakout when its close is the *first* close above the line since the
//!    pattern formed, on volume >= `breakout_volume_ratio` x average, and
//!    the pattern hasn't failed (no undercut of its protective low).
//!
//! Detectors only read bars `0..=t` and pivots known at `t`, so results never
//! depend on the future.

pub mod bottoms;
pub mod cups;
pub mod flags;
pub mod lines;
pub mod vcp;
pub mod zones;

use serde::{Deserialize, Serialize};

use crate::bar::BarSeries;
use crate::config::PatternConfig;
use crate::geometry::{Line, RangeQuery};
use crate::indicators::sma;
use crate::pivots::{Pivot, PivotTracker, find_pivots};

/// Every pattern the engine can detect.
///
/// `Hash, Eq` let it be a `HashMap` key; `Ord` gives a stable sort order;
/// `Serialize, Deserialize` turn it into/from text like "double_bottom".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternKind {
    DoubleBottom,
    TripleBottom,
    InverseHeadShoulders,
    CupHandle,
    RoundingBottom,
    AscendingTriangle,
    SymmetricalTriangle,
    FallingWedge,
    Rectangle,
    TrendlineBreakout,
    BullFlag,
    BullPennant,
    HighTightFlag,
    Vcp,
    ResistanceBreakout,
}

impl PatternKind {
    pub const ALL: [PatternKind; 15] = [
        PatternKind::DoubleBottom,
        PatternKind::TripleBottom,
        PatternKind::InverseHeadShoulders,
        PatternKind::CupHandle,
        PatternKind::RoundingBottom,
        PatternKind::AscendingTriangle,
        PatternKind::SymmetricalTriangle,
        PatternKind::FallingWedge,
        PatternKind::Rectangle,
        PatternKind::TrendlineBreakout,
        PatternKind::BullFlag,
        PatternKind::BullPennant,
        PatternKind::HighTightFlag,
        PatternKind::Vcp,
        PatternKind::ResistanceBreakout,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            PatternKind::DoubleBottom => "double_bottom",
            PatternKind::TripleBottom => "triple_bottom",
            PatternKind::InverseHeadShoulders => "inverse_head_shoulders",
            PatternKind::CupHandle => "cup_handle",
            PatternKind::RoundingBottom => "rounding_bottom",
            PatternKind::AscendingTriangle => "ascending_triangle",
            PatternKind::SymmetricalTriangle => "symmetrical_triangle",
            PatternKind::FallingWedge => "falling_wedge",
            PatternKind::Rectangle => "rectangle",
            PatternKind::TrendlineBreakout => "trendline_breakout",
            PatternKind::BullFlag => "bull_flag",
            PatternKind::BullPennant => "bull_pennant",
            PatternKind::HighTightFlag => "high_tight_flag",
            PatternKind::Vcp => "vcp",
            PatternKind::ResistanceBreakout => "resistance_breakout",
        }
    }
}

/// Is bar `t` being checked for a breakout, or for a pattern still forming?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The pattern must be complete before `t`; `t` is the breakout bar.
    Breakout,
    /// The pattern may run up to `t`; price is still below the line.
    Forming,
}

/// A candidate pattern proposed by a detector, before the breakout check.
#[derive(Debug, Clone)]
pub struct Shape {
    pub kind: PatternKind,
    /// First and last bar of the pattern itself.
    pub start: usize,
    /// First bar of the breakout line when drawn (a flag's line starts at
    /// the pole top, not at the pole's start).
    pub line_from: usize,
    pub end: usize,
    /// From this bar on, no close may be above the line (or it already broke out).
    pub watch_from: usize,
    /// The breakout line (resistance / neckline / upper trendline).
    pub level: Line,
    /// A structure-based stop goes just below this price.
    pub protective_low: f64,
    /// Pattern height, for a measured-move target (0 = no standard target).
    pub height: f64,
    /// 0..100, how textbook the shape is.
    pub quality: f64,
    /// Key points (bar, price) for drawing the pattern.
    pub points: Vec<(usize, f64)>,
    /// The breakout is only valid within these bars (inclusive).
    pub earliest_breakout: usize,
    pub latest_breakout: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternStatus {
    Breakout,
    Forming,
}

/// A pattern that passed the breakout (or forming) check at `bar`.
#[derive(Debug, Clone, Serialize)]
pub struct PatternMatch {
    pub kind: PatternKind,
    pub status: PatternStatus,
    /// The bar this match was evaluated at.
    pub bar: usize,
    pub start: usize,
    pub end: usize,
    /// The breakout line's value at `bar`.
    pub breakout_level: f64,
    pub protective_low: f64,
    pub height: f64,
    pub quality: f64,
    pub volume_ratio: f64,
    /// Close vs the breakout level, in % (positive = above).
    pub distance_pct: f64,
    pub points: Vec<(usize, f64)>,
    /// The breakout line from the pattern start to `bar`: ((bar, price), (bar, price)).
    pub line: ((usize, f64), (usize, f64)),
}

/// Everything a detector may look at while checking bar `t`.
pub struct Context<'a> {
    pub s: &'a BarSeries,
    pub q: &'a RangeQuery,
    /// Swing points known at `t`, alternating high/low, oldest first.
    pub pivots: &'a [Pivot],
    pub t: usize,
    pub mode: Mode,
    pub cfg: &'a PatternConfig,
}

impl<'a> Context<'a> {
    /// Earliest bar any pattern may start at.
    pub fn window_start(&self) -> usize {
        self.t.saturating_sub(self.cfg.lookback_bars)
    }

    /// Known pivots inside the lookback window.
    ///
    /// The returned slice borrows from `self.pivots`, so it can live as long
    /// as the context's data (`'a`), not just as long as this call.
    pub fn recent_pivots(&self) -> &'a [Pivot] {
        let start = self.window_start();
        let first = self.pivots.partition_point(|p| p.index < start);
        &self.pivots[first..]
    }

    pub fn recent_highs(&self) -> Vec<Pivot> {
        self.recent_pivots()
            .iter()
            .filter(|p| p.is_high())
            .copied()
            .collect()
    }

    pub fn recent_lows(&self) -> Vec<Pivot> {
        self.recent_pivots()
            .iter()
            .filter(|p| p.is_low())
            .copied()
            .collect()
    }

    /// The last bar a pattern may include: before `t` when checking a
    /// breakout, `t` itself when checking a forming pattern.
    pub fn last_pattern_bar(&self) -> usize {
        match self.mode {
            Mode::Breakout => self.t - 1,
            Mode::Forming => self.t,
        }
    }

    /// Bar with the highest high in `a..=b` (the first one if tied).
    pub fn argmax_high(&self, a: usize, b: usize) -> usize {
        (a..=b).fold(a, |best, i| {
            if self.s.high[i] > self.s.high[best] {
                i
            } else {
                best
            }
        })
    }

    /// Bar with the lowest low in `a..=b`.
    pub fn argmin_low(&self, a: usize, b: usize) -> usize {
        (a..=b).fold(a, |best, i| {
            if self.s.low[i] < self.s.low[best] {
                i
            } else {
                best
            }
        })
    }
}

/// `a` is how many % above `b`.
pub fn pct_above(a: f64, b: f64) -> f64 {
    (a / b - 1.0) * 100.0
}

/// % difference between two prices, relative to the smaller one.
pub fn pct_apart(a: f64, b: f64) -> f64 {
    (a.max(b) / a.min(b) - 1.0) * 100.0
}

/// Map `value` to 0..1: 0 at `bad`, 1 at `good` (works either direction).
pub fn score_between(value: f64, bad: f64, good: f64) -> f64 {
    ((value - bad) / (good - bad)).clamp(0.0, 1.0)
}

/// Share of closes in `a..=b` that sit in the bottom third between `bottom`
/// and `top`. A V-shaped dip scores about 0.33; a rounded U scores more.
pub fn roundness(s: &BarSeries, a: usize, b: usize, bottom: f64, top: f64) -> f64 {
    let third = bottom + (top - bottom) / 3.0;
    let low_bars = (a..=b).filter(|&i| s.close[i] <= third).count();
    low_bars as f64 / (b - a + 1) as f64
}

/// The shared breakout / forming check. Returns `None` if the shape fails it.
pub fn evaluate(shape: &Shape, ctx: &Context, avg_volume: &[f64]) -> Option<PatternMatch> {
    let s = ctx.s;
    let t = ctx.t;
    let close = s.close[t];
    let level_now = shape.level.at(t);
    if level_now <= 0.0 || t > shape.latest_breakout {
        return None;
    }
    match ctx.mode {
        Mode::Breakout if shape.end >= t || t < shape.earliest_breakout => return None,
        Mode::Forming if shape.end > t => return None,
        _ => {}
    }

    // 1. Not broken out already: no close above the line before `t`.
    let check_until = match ctx.mode {
        Mode::Breakout => t - 1,
        Mode::Forming => t,
    };
    if shape.watch_from <= check_until {
        let already_above = if shape.level.slope == 0.0 {
            ctx.q.max_close(shape.watch_from, check_until) > shape.level.y0
        } else {
            (shape.watch_from..=check_until).any(|b| s.close[b] > shape.level.at(b))
        };
        if already_above {
            return None;
        }
    }

    // 2. Still intact: nothing after the pattern undercut its protective low.
    if shape.end + 1 < t && ctx.q.min_low(shape.end + 1, t - 1) < shape.protective_low * 0.99 {
        return None;
    }

    // 3. Breakout (or near it, for the forming list).
    let volume_ratio = if t > 0 && avg_volume[t - 1] > 0.0 {
        s.volume[t] / avg_volume[t - 1]
    } else {
        0.0
    };
    let status = match ctx.mode {
        Mode::Breakout => {
            if close <= level_now || volume_ratio < ctx.cfg.breakout_volume_ratio {
                return None;
            }
            PatternStatus::Breakout
        }
        Mode::Forming => {
            if close > level_now || close < level_now * (1.0 - ctx.cfg.near_breakout_pct / 100.0) {
                return None;
            }
            PatternStatus::Forming
        }
    };

    Some(PatternMatch {
        kind: shape.kind,
        status,
        bar: t,
        start: shape.start,
        end: shape.end,
        breakout_level: level_now,
        protective_low: shape.protective_low,
        height: shape.height,
        quality: shape.quality.clamp(0.0, 100.0),
        volume_ratio,
        distance_pct: pct_above(close, level_now),
        points: shape.points.clone(),
        line: (
            (shape.line_from, shape.level.at(shape.line_from)),
            (t, level_now),
        ),
    })
}

/// Run every enabled detector at bar `t`. Keeps the best match per pattern kind.
pub fn detect_at(ctx: &Context, avg_volume: &[f64]) -> Vec<PatternMatch> {
    let mut shapes: Vec<Shape> = Vec::new();
    let cfg = ctx.cfg;
    if cfg.double_bottom.enabled {
        shapes.extend(bottoms::double_bottom(ctx));
    }
    if cfg.triple_bottom.enabled {
        shapes.extend(bottoms::triple_bottom(ctx));
    }
    if cfg.inverse_head_shoulders.enabled {
        shapes.extend(bottoms::inverse_head_shoulders(ctx));
    }
    if cfg.cup_handle.enabled {
        shapes.extend(cups::cup_handle(ctx));
    }
    if cfg.rounding_bottom.enabled {
        shapes.extend(cups::rounding_bottom(ctx));
    }
    if cfg.ascending_triangle.enabled {
        shapes.extend(lines::ascending_triangle(ctx));
    }
    if cfg.symmetrical_triangle.enabled {
        shapes.extend(lines::symmetrical_triangle(ctx));
    }
    if cfg.falling_wedge.enabled {
        shapes.extend(lines::falling_wedge(ctx));
    }
    if cfg.rectangle.enabled {
        shapes.extend(lines::rectangle(ctx));
    }
    if cfg.trendline.enabled {
        shapes.extend(lines::trendline_breakout(ctx));
    }
    shapes.extend(flags::flags(ctx));
    if cfg.vcp.enabled {
        shapes.extend(vcp::vcp(ctx));
    }
    if cfg.resistance_zone.enabled {
        shapes.extend(zones::resistance_breakout(ctx));
    }

    let mut best: Vec<PatternMatch> = Vec::new();
    for found in shapes
        .iter()
        .filter_map(|shape| evaluate(shape, ctx, avg_volume))
    {
        match best.iter_mut().find(|m| m.kind == found.kind) {
            Some(existing) if existing.quality >= found.quality => {}
            Some(existing) => *existing = found,
            None => best.push(found),
        }
    }
    best.sort_by_key(|m| m.kind);
    best
}

/// All pattern results for one stock.
#[derive(Debug, Serialize)]
pub struct SeriesPatterns {
    /// Breakouts at bars >= `from_bar`, oldest first.
    pub breakouts: Vec<PatternMatch>,
    /// Patterns still forming (near their breakout level) at the last bar.
    pub forming: Vec<PatternMatch>,
}

/// Walk through the series bar by bar, revealing pivots as they get
/// confirmed, and check for pattern breakouts from `from_bar` on.
pub fn scan_series(s: &BarSeries, cfg: &PatternConfig, from_bar: usize) -> SeriesPatterns {
    let n = s.len();
    let mut result = SeriesPatterns {
        breakouts: Vec::new(),
        forming: Vec::new(),
    };
    if n < 30 {
        return result;
    }
    let pivots = find_pivots(&s.high, &s.low, &cfg.pivots);
    let mut tracker = PivotTracker::new(&pivots);
    let q = RangeQuery::new(&s.high, &s.low, &s.close);
    let avg_volume = sma(&s.volume, cfg.volume_avg_bars);
    // Latest bar each pattern kind was detected at (indexed by `kind as usize`).
    let mut last_seen: [Option<usize>; PatternKind::ALL.len()] = [None; PatternKind::ALL.len()];
    // A breakout can come at most this many bars after its pattern ends, so
    // detecting from this far before `from_bar` is enough for `last_seen`
    // to be exactly what a scan of the full history would have.
    let warmup = cfg
        .max_bars_after_pattern
        .max(cfg.cup_handle.max_handle_bars)
        + 1;
    let detect_from = from_bar.saturating_sub(warmup).max(2);

    for t in 1..n {
        tracker.advance_to(t);
        if t < detect_from {
            continue;
        }
        // Cheap filter first: no breakout without enough volume.
        if !(avg_volume[t - 1] > 0.0
            && s.volume[t] >= cfg.breakout_volume_ratio * avg_volume[t - 1])
        {
            continue;
        }
        let ctx = Context {
            s,
            q: &q,
            pivots: tracker.known(),
            t,
            mode: Mode::Breakout,
            cfg,
        };
        for found in detect_at(&ctx, &avg_volume) {
            // The same breakout re-detected a bar later (e.g. a flag whose
            // pause now includes yesterday's breakout bar) isn't new: a new
            // pattern of the same kind must finish after the last detection.
            let slot = &mut last_seen[found.kind as usize];
            let is_new = slot.is_none_or(|previous| found.end > previous);
            *slot = Some(t);
            if is_new && t >= from_bar {
                result.breakouts.push(found);
            }
        }
    }

    let ctx = Context {
        s,
        q: &q,
        pivots: tracker.known(),
        t: n - 1,
        mode: Mode::Forming,
        cfg,
    };
    result.forming = detect_at(&ctx, &avg_volume);
    result
}

#[cfg(test)]
pub mod testkit;

#[cfg(test)]
mod tests;
