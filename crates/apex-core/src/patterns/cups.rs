//! Cup & handle and rounding bottom (a cup without a handle).

use super::bottoms::width_score;
use super::{Context, PatternKind, Shape, pct_above, pct_apart, roundness, score_between};
use crate::geometry::Line;

/// Cup & handle (William O'Neil / Bulkowski): a rounded "U" between two rims
/// at about the same price, then a small pullback (the handle) in the cup's
/// upper half. Breakout: close above the right rim / handle high.
///
/// Swing points used: left rim (high), right rim (high), handle low (low).
/// The cup's bottom is simply the lowest low between the rims, so small
/// wiggles inside the cup don't matter.
pub fn cup_handle(ctx: &Context) -> Vec<Shape> {
    let cfg = &ctx.cfg.cup_handle;
    let pivots = ctx.recent_pivots();
    let mut shapes = Vec::new();

    // The handle low is one of the last two swing lows, with the right rim
    // being the swing high just before it.
    let low_positions: Vec<usize> = (0..pivots.len()).filter(|&i| pivots[i].is_low()).collect();
    for &handle_pos in low_positions.iter().rev().take(2) {
        if handle_pos == 0 || !pivots[handle_pos - 1].is_high() {
            continue;
        }
        let handle_low = pivots[handle_pos];
        let right_rim = pivots[handle_pos - 1];
        let handle_depth = (right_rim.price - handle_low.price) / right_rim.price * 100.0;
        if handle_depth > cfg.max_handle_depth_pct {
            continue;
        }

        let mut best: Option<Shape> = None;
        for left_rim in pivots[..handle_pos - 1]
            .iter()
            .rev()
            .filter(|p| p.is_high())
        {
            let cup_bars = right_rim.index - left_rim.index;
            if cup_bars < cfg.min_cup_bars {
                continue;
            }
            if cup_bars > cfg.max_cup_bars {
                break;
            }
            if pct_apart(left_rim.price, right_rim.price) > cfg.rim_tolerance_pct {
                continue;
            }
            let lower_rim = left_rim.price.min(right_rim.price);
            // Nothing inside the cup pokes meaningfully above the rims.
            if ctx.q.max_high(left_rim.index + 1, right_rim.index - 1) > lower_rim * 1.01 {
                continue;
            }
            let bottom_bar = ctx.argmin_low(left_rim.index, right_rim.index);
            let bottom = ctx.s.low[bottom_bar];
            let depth = (left_rim.price - bottom) / left_rim.price * 100.0;
            if depth < cfg.min_depth_pct || depth > cfg.max_depth_pct {
                continue;
            }
            // The handle stays in the upper half of the cup.
            if handle_low.price < bottom + 0.5 * (right_rim.price - bottom) {
                continue;
            }
            // Continuation pattern: price rose into the left rim.
            let prior_start = left_rim.index.saturating_sub(cup_bars / 2);
            let prior_rise = pct_above(left_rim.price, ctx.q.min_low(prior_start, left_rim.index));
            if prior_rise < cfg.min_prior_rise_pct {
                continue;
            }
            let round = roundness(ctx.s, left_rim.index, right_rim.index, bottom, lower_rim);
            if round < cfg.min_roundness {
                continue;
            }

            // Bottom near the middle = symmetric cup.
            let centre = (bottom_bar - left_rim.index) as f64 / cup_bars as f64;
            let quality = 100.0
                * (0.30 * score_between(round, cfg.min_roundness, 0.6)
                    + 0.20 * (1.0 - (depth - 22.0).abs() / 28.0).max(0.0)
                    + 0.20 * (1.0 - handle_depth / cfg.max_handle_depth_pct)
                    + 0.15 * (1.0 - (centre - 0.5).abs() * 2.0)
                    + 0.15 * width_score(cup_bars, 35, 150));
            let rim_level = ctx.q.max_high(right_rim.index, handle_low.index);
            let shape = Shape {
                kind: PatternKind::CupHandle,
                start: left_rim.index,
                line_from: left_rim.index,
                end: handle_low.index,
                watch_from: right_rim.index + 1,
                level: Line::flat(rim_level),
                protective_low: handle_low.price,
                height: left_rim.price - bottom,
                quality,
                points: vec![
                    (left_rim.index, left_rim.price),
                    (bottom_bar, bottom),
                    (right_rim.index, right_rim.price),
                    (handle_low.index, handle_low.price),
                ],
                earliest_breakout: right_rim.index + cfg.min_handle_bars,
                latest_breakout: right_rim.index + cfg.max_handle_bars,
            };
            if best.as_ref().is_none_or(|b| shape.quality > b.quality) {
                best = Some(shape);
            }
        }
        shapes.extend(best);
    }
    shapes
}

/// Rounding bottom (saucer): a long, rounded decline and recovery back up to
/// the starting high, with no handle. Breakout: close above the left rim.
///
/// The right side is still being built until the breakout, so this pattern
/// is measured on the bars up to the evaluation bar rather than on swing
/// points alone.
pub fn rounding_bottom(ctx: &Context) -> Vec<Shape> {
    let cfg = &ctx.cfg.rounding_bottom;
    let end = ctx.last_pattern_bar();
    let mut best: Option<Shape> = None;

    for left_rim in ctx.recent_highs().iter().rev() {
        let span = end.saturating_sub(left_rim.index);
        if span < cfg.min_bars {
            continue;
        }
        if span > cfg.max_bars {
            break;
        }
        // Every high since the left rim stayed below it (otherwise it's not
        // the rim; a later, higher swing would be). Intraday pokes of up to
        // 1% are fine: the breakout is judged on closes.
        if ctx.q.max_high(left_rim.index + 1, end) > left_rim.price * 1.01 {
            continue;
        }
        let bottom_bar = ctx.argmin_low(left_rim.index, end);
        let bottom = ctx.s.low[bottom_bar];
        let depth = (left_rim.price - bottom) / left_rim.price * 100.0;
        if depth < cfg.min_depth_pct || depth > cfg.max_depth_pct {
            continue;
        }
        // The bottom must sit in the middle half of the saucer...
        let centre = (bottom_bar - left_rim.index) as f64 / span as f64;
        if !(0.25..=0.75).contains(&centre) {
            continue;
        }
        // ...price must already have recovered most of the way...
        if ctx.s.close[end] < bottom + 0.8 * (left_rim.price - bottom) {
            continue;
        }
        // ...and the shape must be round, not a V.
        let round = roundness(ctx.s, left_rim.index, end, bottom, left_rim.price);
        if round < cfg.min_roundness {
            continue;
        }

        let recent_start = end - span / 5;
        let quality = 100.0
            * (0.45 * score_between(round, cfg.min_roundness, 0.65)
                + 0.30 * (1.0 - (centre - 0.5).abs() * 2.0)
                + 0.25 * width_score(span, 60, 200));
        let shape = Shape {
            kind: PatternKind::RoundingBottom,
            start: left_rim.index,
            line_from: left_rim.index,
            end,
            watch_from: left_rim.index + 1,
            level: Line::flat(left_rim.price),
            protective_low: ctx.q.min_low(recent_start, end),
            height: left_rim.price - bottom,
            quality,
            points: vec![
                (left_rim.index, left_rim.price),
                (bottom_bar, bottom),
                (end, ctx.s.close[end]),
            ],
            earliest_breakout: left_rim.index + cfg.min_bars,
            latest_breakout: left_rim.index + cfg.max_bars,
        };
        if best.as_ref().is_none_or(|b| shape.quality > b.quality) {
            best = Some(shape);
        }
    }
    best.into_iter().collect()
}
