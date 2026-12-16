//! Patterns drawn with straight lines through swing points: ascending
//! triangle, symmetrical triangle, falling wedge, rectangle and the plain
//! descending-trendline breakout.

use super::bottoms::width_score;
use super::{Context, PatternKind, Shape, pct_above, score_between};
use crate::geometry::Line;
use crate::pivots::Pivot;

/// The latest swing highs that sit within `tolerance_pct` of each other
/// (a flat top), growing backwards from the most recent one.
fn flat_run(highs: &[Pivot], tolerance_pct: f64) -> &[Pivot] {
    let mut start = highs.len().saturating_sub(1);
    while start > 0 {
        let run = &highs[start - 1..];
        let max = run.iter().map(|p| p.price).fold(f64::MIN, f64::max);
        let min = run.iter().map(|p| p.price).fold(f64::MAX, f64::min);
        if pct_above(max, min) > tolerance_pct {
            break;
        }
        start -= 1;
    }
    &highs[start..]
}

/// The latest run of swing points where each is lower than the one before.
fn falling_run(points: &[Pivot]) -> &[Pivot] {
    let mut start = points.len().saturating_sub(1);
    while start > 0 && points[start - 1].price > points[start].price * 1.005 {
        start -= 1;
    }
    &points[start..]
}

/// The latest run of swing points where each is higher than the one before.
fn rising_run(points: &[Pivot]) -> &[Pivot] {
    let mut start = points.len().saturating_sub(1);
    while start > 0 && points[start - 1].price * 1.005 < points[start].price {
        start -= 1;
    }
    &points[start..]
}

fn max_price(points: &[Pivot]) -> f64 {
    points.iter().map(|p| p.price).fold(f64::MIN, f64::max)
}

fn min_price(points: &[Pivot]) -> f64 {
    points.iter().map(|p| p.price).fold(f64::MAX, f64::min)
}

fn touch_score(touches: usize) -> f64 {
    match touches {
        0..=2 => 0.5,
        3 => 0.8,
        _ => 1.0,
    }
}

/// Key points of a pattern, sorted by bar, for drawing.
fn points_of(groups: &[&[Pivot]]) -> Vec<(usize, f64)> {
    let mut points: Vec<(usize, f64)> = groups
        .iter()
        .flat_map(|g| g.iter().map(|p| (p.index, p.price)))
        .collect();
    points.sort_by_key(|p| p.0);
    points
}

/// Bar where two lines cross (None if they're parallel).
fn apex(a: &Line, b: &Line) -> Option<f64> {
    if (a.slope - b.slope).abs() < 1e-12 {
        return None;
    }
    // a.y0 + a.slope (x - a.x0) = b.y0 + b.slope (x - b.x0)
    Some((b.y0 - a.y0 + a.slope * a.x0 - b.slope * b.x0) / (a.slope - b.slope))
}

/// Ascending triangle: a flat top (two or more swing highs at about the same
/// price) and rising swing lows. Breakout: close above the flat top.
pub fn ascending_triangle(ctx: &Context) -> Vec<Shape> {
    let cfg = &ctx.cfg.ascending_triangle;
    let (highs, lows) = (ctx.recent_highs(), ctx.recent_lows());
    let top_touches = flat_run(&highs, cfg.flat_tolerance_pct);
    if top_touches.len() < cfg.min_top_touches.max(2) {
        return Vec::new();
    }
    let first = top_touches[0];
    let after_first: Vec<Pivot> = lows
        .iter()
        .filter(|l| l.index > first.index)
        .copied()
        .collect();
    let rising = rising_run(&after_first);
    if rising.len() < cfg.min_rising_lows.max(2) || rising.len() != after_first.len() {
        return Vec::new();
    }
    let top = max_price(top_touches);
    // Lows must rise by more than the flat tolerance (else it's a rectangle)
    // and start clearly below the top.
    let low_rise = pct_above(rising.last().unwrap().price, rising[0].price);
    if low_rise < cfg.flat_tolerance_pct || pct_above(top, rising[0].price) < 3.0 {
        return Vec::new();
    }
    let end = top_touches
        .last()
        .unwrap()
        .index
        .max(rising.last().unwrap().index);
    let width = end - first.index;
    if width < cfg.min_bars || width > cfg.max_bars {
        return Vec::new();
    }
    let flatness = 1.0 - pct_above(top, min_price(top_touches)) / cfg.flat_tolerance_pct;
    let quality = 100.0
        * (0.35 * touch_score(top_touches.len())
            + 0.25 * flatness
            + 0.20 * touch_score(rising.len())
            + 0.20 * width_score(width, 25, 100));
    vec![Shape {
        kind: PatternKind::AscendingTriangle,
        start: first.index,
        line_from: first.index,
        end,
        watch_from: first.index,
        level: Line::flat(top),
        protective_low: rising.last().unwrap().price,
        height: top - rising[0].price,
        quality,
        points: points_of(&[top_touches, rising]),
        earliest_breakout: end + 1,
        latest_breakout: end + ctx.cfg.max_bars_after_pattern,
    }]
}

/// Rectangle (flat base / trading range): flat swing highs AND flat swing
/// lows. Breakout: close above the top of the range.
pub fn rectangle(ctx: &Context) -> Vec<Shape> {
    let cfg = &ctx.cfg.rectangle;
    let (highs, lows) = (ctx.recent_highs(), ctx.recent_lows());
    let tops = flat_run(&highs, cfg.flat_tolerance_pct);
    if tops.len() < 2 {
        return Vec::new();
    }
    let first = tops[0];
    let bottoms: Vec<Pivot> = lows
        .iter()
        .filter(|l| l.index > first.index)
        .copied()
        .collect();
    if bottoms.len() < 2
        || pct_above(max_price(&bottoms), min_price(&bottoms)) > cfg.flat_tolerance_pct
    {
        return Vec::new();
    }
    let (top, bottom) = (max_price(tops), min_price(&bottoms));
    let height_pct = pct_above(top, bottom);
    if height_pct < cfg.min_height_pct || height_pct > cfg.max_height_pct {
        return Vec::new();
    }
    let end = tops
        .last()
        .unwrap()
        .index
        .max(bottoms.last().unwrap().index);
    let width = end - first.index;
    if width < cfg.min_bars || width > cfg.max_bars {
        return Vec::new();
    }
    let flat_top = 1.0 - pct_above(top, min_price(tops)) / cfg.flat_tolerance_pct;
    let flat_bottom = 1.0 - pct_above(max_price(&bottoms), bottom) / cfg.flat_tolerance_pct;
    let quality = 100.0
        * (0.30 * touch_score(tops.len() + bottoms.len() - 1)
            + 0.25 * flat_top
            + 0.20 * flat_bottom
            + 0.25 * width_score(width, 30, 120));
    vec![Shape {
        kind: PatternKind::Rectangle,
        start: first.index,
        line_from: first.index,
        end,
        watch_from: first.index,
        level: Line::flat(top),
        protective_low: bottom,
        height: top - bottom,
        quality,
        points: points_of(&[tops, &bottoms]),
        earliest_breakout: end + 1,
        latest_breakout: end + ctx.cfg.max_bars_after_pattern,
    }]
}

/// The pieces shared by the symmetrical triangle and the falling wedge: a run
/// of falling swing highs and, after its first point, a run of swing lows.
struct Converging<'p> {
    highs: &'p [Pivot],
    lows: Vec<Pivot>,
    upper: Line,
    lower: Line,
    end: usize,
}

fn converging<'p>(
    highs: &'p [Pivot],
    lows: &[Pivot],
    low_run: fn(&[Pivot]) -> &[Pivot],
    min_touches: usize,
) -> Option<Converging<'p>> {
    let upper_points = falling_run(highs);
    if upper_points.len() < min_touches.max(2) {
        return None;
    }
    let first = upper_points[0];
    let after_first: Vec<Pivot> = lows
        .iter()
        .filter(|l| l.index > first.index)
        .copied()
        .collect();
    let lower_points = low_run(&after_first).to_vec();
    if lower_points.len() < min_touches.max(2) || lower_points.len() != after_first.len() {
        return None;
    }
    let last_high = *upper_points.last().unwrap();
    let upper = Line::through(first.index, first.price, last_high.index, last_high.price);
    // No swing high in between may stick out above the upper line.
    if upper_points
        .iter()
        .any(|p| p.price > upper.at(p.index) * 1.01)
    {
        return None;
    }
    let (l1, l2) = (lower_points[0], *lower_points.last().unwrap());
    let lower = Line::through(l1.index, l1.price, l2.index, l2.price);
    let end = last_high.index.max(l2.index);
    Some(Converging {
        highs: upper_points,
        lows: lower_points,
        upper,
        lower,
        end,
    })
}

fn converging_shape(
    ctx: &Context,
    kind: PatternKind,
    c: &Converging,
    min_bars: usize,
    max_bars: usize,
) -> Option<Shape> {
    let first = c.highs[0];
    let width = c.end - first.index;
    if width < min_bars || width > max_bars {
        return None;
    }
    // Breakouts after the lines have met are meaningless.
    let apex_bar = apex(&c.upper, &c.lower)?;
    if apex_bar <= c.end as f64 {
        return None;
    }
    let latest = (apex_bar as usize).min(c.end + ctx.cfg.max_bars_after_pattern);
    let widest = first.price - c.lower.at(first.index);
    let quality = 100.0
        * (0.35 * touch_score(c.highs.len())
            + 0.25 * touch_score(c.lows.len())
            + 0.20 * width_score(width, 25, 100)
            // Breaking out well before the apex is better (Bulkowski: ~60-75% of the way).
            + 0.20 * score_between((c.end - first.index) as f64 / (apex_bar - first.index as f64), 0.95, 0.6));
    Some(Shape {
        kind,
        start: first.index,
        line_from: first.index,
        end: c.end,
        watch_from: first.index,
        level: c.upper,
        protective_low: c.lows.last().unwrap().price,
        height: widest.max(0.0),
        quality,
        points: points_of(&[c.highs, &c.lows]),
        earliest_breakout: c.end + 1,
        latest_breakout: latest,
    })
}

/// Symmetrical triangle: falling swing highs and rising swing lows that
/// converge. Direction is neutral; we only take upside breakouts.
pub fn symmetrical_triangle(ctx: &Context) -> Vec<Shape> {
    let cfg = &ctx.cfg.symmetrical_triangle;
    let (highs, lows) = (ctx.recent_highs(), ctx.recent_lows());
    let Some(c) = converging(&highs, &lows, rising_run, cfg.min_touches) else {
        return Vec::new();
    };
    if !(c.upper.slope < 0.0 && c.lower.slope > 0.0) {
        return Vec::new();
    }
    // Roughly symmetric: neither side may be close to flat (that would be
    // an ascending or descending triangle). Each line must move at least a
    // quarter as fast as the other.
    let (falling, rising) = (-c.upper.slope_pct(c.end), c.lower.slope_pct(c.end));
    if rising < 0.25 * falling || falling < 0.25 * rising {
        return Vec::new();
    }
    converging_shape(
        ctx,
        PatternKind::SymmetricalTriangle,
        &c,
        cfg.min_bars,
        cfg.max_bars,
    )
    .into_iter()
    .collect()
}

/// Falling wedge: swing highs and swing lows both falling, with the highs
/// falling faster so the lines converge. A bullish reversal pattern.
pub fn falling_wedge(ctx: &Context) -> Vec<Shape> {
    let cfg = &ctx.cfg.falling_wedge;
    let (highs, lows) = (ctx.recent_highs(), ctx.recent_lows());
    let Some(c) = converging(&highs, &lows, falling_run, cfg.min_touches) else {
        return Vec::new();
    };
    // Compare slopes as % per bar so they're independent of the price level.
    let at = c.end;
    if !(c.upper.slope_pct(at) < c.lower.slope_pct(at) && c.lower.slope < 0.0) {
        return Vec::new();
    }
    let mut shape = converging_shape(
        ctx,
        PatternKind::FallingWedge,
        &c,
        cfg.min_bars,
        cfg.max_bars,
    );
    if let Some(s) = shape.as_mut() {
        // Measured move for a wedge: back to its first high.
        s.height = c.highs[0].price - min_price(&c.lows);
    }
    shape.into_iter().collect()
}

/// Descending trendline breakout: three or more falling swing highs lying on
/// one straight line. Breakout: close above the line.
pub fn trendline_breakout(ctx: &Context) -> Vec<Shape> {
    let cfg = &ctx.cfg.trendline;
    let (highs, lows) = (ctx.recent_highs(), ctx.recent_lows());
    let run = falling_run(&highs);
    if run.len() < cfg.min_touches.max(2) {
        return Vec::new();
    }
    let (first, last) = (run[0], *run.last().unwrap());
    let width = last.index - first.index;
    if width < cfg.min_bars || width > cfg.max_bars {
        return Vec::new();
    }
    let line = Line::through(first.index, first.price, last.index, last.price);
    if run
        .iter()
        .any(|p| p.price > line.at(p.index) * (1.0 + cfg.tolerance_pct / 100.0))
    {
        return Vec::new();
    }
    // A "touch" is a swing high within 3% below the line.
    let touches = run
        .iter()
        .filter(|p| p.price >= line.at(p.index) * 0.97)
        .count();
    if touches < cfg.min_touches {
        return Vec::new();
    }
    let last_low = lows.iter().rev().find(|l| l.index > first.index);
    let end = last.index.max(last_low.map_or(0, |l| l.index));
    let protective_low = match last_low {
        Some(l) => l.price,
        None => ctx.q.min_low(last.index, ctx.last_pattern_bar()),
    };
    let fit = run
        .iter()
        .map(|p| (line.at(p.index) - p.price).abs() / p.price * 100.0)
        .sum::<f64>()
        / run.len() as f64;
    let quality = 100.0
        * (0.45 * touch_score(touches)
            + 0.30 * (1.0 - fit / 3.0).max(0.0)
            + 0.25 * width_score(width, 40, 150));
    vec![Shape {
        kind: PatternKind::TrendlineBreakout,
        start: first.index,
        line_from: first.index,
        end,
        watch_from: first.index,
        level: line,
        protective_low,
        height: 0.0,
        quality,
        points: run.iter().map(|p| (p.index, p.price)).collect(),
        earliest_breakout: end + 1,
        latest_breakout: end + ctx.cfg.max_bars_after_pattern,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pivots::PivotKind;

    fn high(index: usize, price: f64) -> Pivot {
        Pivot {
            index,
            price,
            kind: PivotKind::High,
            confirmed_at: index,
        }
    }

    #[test]
    fn runs_and_apex() {
        let highs = [
            high(1, 130.0),
            high(5, 100.0),
            high(9, 101.0),
            high(13, 100.5),
        ];
        assert_eq!(flat_run(&highs, 2.0).len(), 3);
        let falling = [high(1, 130.0), high(5, 120.0), high(9, 110.0)];
        assert_eq!(falling_run(&falling).len(), 3);
        let a = Line::through(0, 100.0, 10, 90.0);
        let b = Line::through(0, 80.0, 10, 85.0);
        let x = apex(&a, &b).unwrap();
        assert!((a.at(x as usize) - b.at(x as usize)).abs() < 1.5);
    }
}
