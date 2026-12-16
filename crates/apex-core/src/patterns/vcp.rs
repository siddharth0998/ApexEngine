//! Volatility Contraction Pattern (Mark Minervini).
//!
//! Inside a base, each pullback is smaller than the one before
//! (e.g. 25% -> 12% -> 6%), the highs stay near the same level, and volume
//! dries up as sellers run out. Breakout: close above the high of the last,
//! tightest contraction (the "pivot point").

use super::{Context, PatternKind, Shape, score_between};
use crate::geometry::Line;
use crate::pivots::Pivot;

/// One pullback: from a swing high down to the following swing low.
#[derive(Clone, Copy)]
struct Contraction {
    high: Pivot,
    low: Pivot,
    depth_pct: f64,
}

pub fn vcp(ctx: &Context) -> Vec<Shape> {
    let cfg = &ctx.cfg.vcp;
    let pivots = ctx.recent_pivots();
    let Some(last_low_pos) = pivots.iter().rposition(|p| p.is_low()) else {
        return Vec::new();
    };

    // Walk backwards through (high, low) pairs while each earlier pullback
    // is deeper than the next one.
    let mut contractions: Vec<Contraction> = Vec::new();
    let mut j = last_low_pos;
    while j >= 1 && pivots[j - 1].is_high() && pivots[j].is_low() {
        let (high, low) = (pivots[j - 1], pivots[j]);
        let c = Contraction {
            high,
            low,
            depth_pct: (high.price - low.price) / high.price * 100.0,
        };
        if let Some(later) = contractions.last()
            && later.depth_pct > cfg.max_contraction_ratio * c.depth_pct
        {
            break; // this earlier pullback wasn't deep enough to count
        }
        contractions.push(c);
        if j < 2 {
            break;
        }
        j -= 2;
    }
    contractions.reverse(); // oldest (deepest) first

    if contractions.len() < cfg.min_contractions.max(2) {
        return Vec::new();
    }
    // Higher lows: no pullback may undercut an earlier one (1% slack).
    if contractions
        .windows(2)
        .any(|pair| pair[1].low.price < pair[0].low.price * 0.99)
    {
        return Vec::new();
    }
    let first = contractions[0];
    let last = *contractions.last().unwrap();
    if first.depth_pct < cfg.min_first_depth_pct
        || first.depth_pct > cfg.max_first_depth_pct
        || last.depth_pct > cfg.max_final_depth_pct
    {
        return Vec::new();
    }
    // The highs stay close to the top of the base.
    let top = contractions
        .iter()
        .map(|c| c.high.price)
        .fold(f64::MIN, f64::max);
    if contractions
        .iter()
        .any(|c| c.high.price < top * (1.0 - cfg.max_high_spread_pct / 100.0))
    {
        return Vec::new();
    }
    // Volume dries up: lower average volume in the last pullback than the first.
    let average_volume = |c: &Contraction| {
        let bars = &ctx.s.volume[c.high.index..=c.low.index];
        bars.iter().sum::<f64>() / bars.len() as f64
    };
    let dryup = average_volume(&last) / average_volume(&first).max(1.0);
    if cfg.require_volume_dryup && dryup >= 1.0 {
        return Vec::new();
    }

    let quality = 100.0
        * (0.30 * score_between(contractions.len() as f64, 1.0, 4.0)
            + 0.30 * score_between(last.depth_pct, cfg.max_final_depth_pct, 3.0)
            + 0.25 * score_between(dryup, 1.0, 0.4)
            + 0.15
                * score_between(
                    last.high.price / top,
                    1.0 - cfg.max_high_spread_pct / 100.0,
                    1.0,
                ));
    let mut points = Vec::new();
    for c in &contractions {
        points.push((c.high.index, c.high.price));
        points.push((c.low.index, c.low.price));
    }
    vec![Shape {
        kind: PatternKind::Vcp,
        start: first.high.index,
        line_from: last.high.index,
        end: last.low.index,
        watch_from: last.high.index + 1,
        level: Line::flat(last.high.price),
        protective_low: last.low.price,
        height: first.high.price - first.low.price,
        quality,
        points,
        earliest_breakout: last.low.index + 1,
        latest_breakout: last.low.index + ctx.cfg.max_bars_after_pattern,
    }]
}
