//! Reversal bottoms: double bottom, triple bottom, inverse head & shoulders.
//!
//! All three end at one of the two most recent swing lows (the right-hand
//! bottom or shoulder). Price then rallies through the resistance formed by
//! the peaks between the lows.

use super::{Context, PatternKind, Shape, pct_above, pct_apart, score_between};
use crate::geometry::Line;
use crate::pivots::Pivot;

/// The last two swing lows: the candidates for a pattern's right-hand low.
fn right_hand_lows(lows: &[Pivot]) -> impl Iterator<Item = (usize, Pivot)> + '_ {
    let n = lows.len();
    (n.saturating_sub(2)..n).rev().map(move |i| (i, lows[i]))
}

/// Double bottom ("W"): two lows at about the same price with a clear peak
/// between them. Breakout: close above that peak.
pub fn double_bottom(ctx: &Context) -> Vec<Shape> {
    let cfg = &ctx.cfg.double_bottom;
    let lows = ctx.recent_lows();
    let mut shapes = Vec::new();

    for (right_pos, l2) in right_hand_lows(&lows) {
        let mut best: Option<Shape> = None;
        for &l1 in lows[..right_pos].iter().rev() {
            let width = l2.index - l1.index;
            if width < cfg.min_width_bars {
                continue;
            }
            if width > cfg.max_width_bars {
                break;
            }
            let bottom = l1.price.min(l2.price);
            let bottom_diff = pct_apart(l1.price, l2.price);
            if bottom_diff > cfg.max_bottom_diff_pct {
                continue;
            }
            // The two lows must be the lowest points of the pattern.
            if ctx.q.min_low(l1.index, l2.index) < bottom {
                continue;
            }
            let peak_bar = ctx.argmax_high(l1.index, l2.index);
            let peak = ctx.s.high[peak_bar];
            let rise = pct_above(peak, bottom);
            if rise < cfg.min_rise_pct {
                continue;
            }
            // A reversal needs something to reverse: a decline into the first low.
            let prior_start = l1.index.saturating_sub(width.max(20));
            let prior_decline = pct_above(ctx.q.max_high(prior_start, l1.index), l1.price);
            if prior_decline < cfg.min_prior_decline_pct {
                continue;
            }

            let quality = 100.0
                * (0.35 * (1.0 - bottom_diff / cfg.max_bottom_diff_pct)
                    + 0.25 * score_between(rise, cfg.min_rise_pct, 25.0)
                    + 0.20 * width_score(width, 20, 100)
                    + 0.20 * score_between(prior_decline, cfg.min_prior_decline_pct, 30.0));
            let shape = Shape {
                kind: PatternKind::DoubleBottom,
                start: l1.index,
                line_from: l1.index,
                end: l2.index,
                watch_from: l2.index + 1,
                level: Line::flat(peak),
                protective_low: bottom,
                height: peak - bottom,
                quality,
                points: vec![(l1.index, l1.price), (peak_bar, peak), (l2.index, l2.price)],
                earliest_breakout: l2.index + 1,
                latest_breakout: l2.index + ctx.cfg.max_bars_after_pattern,
            };
            if best.as_ref().is_none_or(|b| shape.quality > b.quality) {
                best = Some(shape);
            }
        }
        shapes.extend(best);
    }
    shapes
}

/// Triple bottom: three lows at about the same price. Breakout: close above
/// the higher of the two peaks between them.
pub fn triple_bottom(ctx: &Context) -> Vec<Shape> {
    let cfg = &ctx.cfg.triple_bottom;
    let lows = ctx.recent_lows();
    let mut shapes = Vec::new();

    for (right_pos, l3) in right_hand_lows(&lows) {
        let mut best: Option<Shape> = None;
        for mid_pos in (0..right_pos).rev() {
            let l2 = lows[mid_pos];
            if l3.index - l2.index < cfg.min_spacing_bars {
                continue;
            }
            for &l1 in lows[..mid_pos].iter().rev() {
                if l2.index - l1.index < cfg.min_spacing_bars {
                    continue;
                }
                if l3.index - l1.index > cfg.max_width_bars {
                    break;
                }
                let prices = [l1.price, l2.price, l3.price];
                let bottom = prices.iter().cloned().fold(f64::MAX, f64::min);
                let top_of_lows = prices.iter().cloned().fold(f64::MIN, f64::max);
                let spread = pct_above(top_of_lows, bottom);
                if spread > cfg.max_bottom_diff_pct || ctx.q.min_low(l1.index, l3.index) < bottom {
                    continue;
                }
                let peak1 = ctx.argmax_high(l1.index, l2.index);
                let peak2 = ctx.argmax_high(l2.index, l3.index);
                let (h1, h2) = (ctx.s.high[peak1], ctx.s.high[peak2]);
                let weaker_rise = pct_above(h1.min(h2), bottom);
                if weaker_rise < cfg.min_rise_pct {
                    continue;
                }
                let level = h1.max(h2);
                let quality = 100.0
                    * (0.4 * (1.0 - spread / cfg.max_bottom_diff_pct)
                        + 0.3 * score_between(weaker_rise, cfg.min_rise_pct, 20.0)
                        + 0.3 * (1.0 - pct_apart(h1, h2) / 20.0).max(0.0));
                let shape = Shape {
                    kind: PatternKind::TripleBottom,
                    start: l1.index,
                    line_from: l1.index,
                    end: l3.index,
                    watch_from: l3.index + 1,
                    level: Line::flat(level),
                    protective_low: bottom,
                    height: level - bottom,
                    quality,
                    points: vec![
                        (l1.index, l1.price),
                        (peak1, h1),
                        (l2.index, l2.price),
                        (peak2, h2),
                        (l3.index, l3.price),
                    ],
                    earliest_breakout: l3.index + 1,
                    latest_breakout: l3.index + ctx.cfg.max_bars_after_pattern,
                };
                if best.as_ref().is_none_or(|b| shape.quality > b.quality) {
                    best = Some(shape);
                }
            }
        }
        shapes.extend(best);
    }
    shapes
}

/// Inverse head & shoulders: a low (left shoulder), a lower low (head), then
/// a higher low (right shoulder) at about the left shoulder's level.
/// Breakout: close above the neckline joining the two peaks in between.
pub fn inverse_head_shoulders(ctx: &Context) -> Vec<Shape> {
    let cfg = &ctx.cfg.inverse_head_shoulders;
    let lows = ctx.recent_lows();
    let mut shapes = Vec::new();

    for (right_pos, rs) in right_hand_lows(&lows) {
        let mut best: Option<Shape> = None;
        for head_pos in (0..right_pos).rev() {
            let head = lows[head_pos];
            for &ls in lows[..head_pos].iter().rev() {
                let width = rs.index - ls.index;
                if width > cfg.max_width_bars {
                    break;
                }
                if width < cfg.min_width_bars {
                    continue;
                }
                // The head is clearly the lowest point.
                let head_depth = pct_above(ls.price.min(rs.price), head.price);
                if head_depth < cfg.min_head_depth_pct
                    || ctx.q.min_low(ls.index, rs.index) < head.price
                {
                    continue;
                }
                let shoulder_diff = pct_apart(ls.price, rs.price);
                if shoulder_diff > cfg.max_shoulder_diff_pct {
                    continue;
                }
                // Roughly symmetric in time.
                let left_bars = (head.index - ls.index) as f64;
                let right_bars = (rs.index - head.index) as f64;
                let time_ratio = left_bars.max(right_bars) / left_bars.min(right_bars).max(1.0);
                if time_ratio > cfg.max_time_ratio {
                    continue;
                }
                // Neckline through the highest peak on each side of the head.
                let n1 = ctx.argmax_high(ls.index, head.index);
                let n2 = ctx.argmax_high(head.index, rs.index);
                let neckline = Line::through(n1, ctx.s.high[n1], n2, ctx.s.high[n2]);
                // Both shoulders must sit clearly below the neckline.
                let below = |p: &Pivot| pct_above(neckline.at(p.index), p.price);
                if below(&ls) < 3.0 || below(&rs) < 3.0 {
                    continue;
                }
                // Steep necklines are unreliable: limit how much the neckline
                // rises or falls from the left shoulder to the right one.
                let neck_change = pct_apart(neckline.at(ls.index), neckline.at(rs.index));
                if neck_change > cfg.max_neckline_change_pct {
                    continue;
                }
                // Price must not have closed above the neckline inside the
                // pattern; if it did, the "breakout" already happened.
                if (ls.index..=rs.index).any(|b| ctx.s.close[b] > neckline.at(b)) {
                    continue;
                }

                let quality = 100.0
                    * (0.25 * (1.0 - shoulder_diff / cfg.max_shoulder_diff_pct)
                        + 0.25 * (1.0 - (time_ratio - 1.0) / (cfg.max_time_ratio - 1.0).max(0.1))
                        + 0.25 * score_between(head_depth, cfg.min_head_depth_pct, 12.0)
                        + 0.25 * (1.0 - neck_change / cfg.max_neckline_change_pct.max(0.1)));
                let shape = Shape {
                    kind: PatternKind::InverseHeadShoulders,
                    start: ls.index,
                    line_from: ls.index,
                    end: rs.index,
                    watch_from: rs.index + 1,
                    level: neckline,
                    protective_low: rs.price,
                    height: neckline.at(head.index) - head.price,
                    quality,
                    points: vec![
                        (ls.index, ls.price),
                        (n1, ctx.s.high[n1]),
                        (head.index, head.price),
                        (n2, ctx.s.high[n2]),
                        (rs.index, rs.price),
                    ],
                    earliest_breakout: rs.index + 1,
                    latest_breakout: rs.index + ctx.cfg.max_bars_after_pattern,
                };
                if best.as_ref().is_none_or(|b| shape.quality > b.quality) {
                    best = Some(shape);
                }
            }
        }
        shapes.extend(best);
    }
    shapes
}

/// 1.0 inside `ideal_min..=ideal_max` bars, falling off outside it.
pub fn width_score(width: usize, ideal_min: usize, ideal_max: usize) -> f64 {
    if width < ideal_min {
        width as f64 / ideal_min as f64
    } else if width > ideal_max {
        ideal_max as f64 / width as f64
    } else {
        1.0
    }
}
