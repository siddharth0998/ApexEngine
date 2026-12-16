//! Support / resistance zones: prices where several swing points cluster.
//!
//! A zone touched three or more times is a level the market remembers.
//! Breaking above one (that has acted as resistance) is the
//! `resistance_breakout` pattern. The zones themselves are also returned for
//! drawing and for placing stops below support.

use serde::Serialize;

use super::{Context, Mode, PatternKind, Shape, score_between};
use crate::config::ZoneConfig;
use crate::geometry::Line;
use crate::pivots::Pivot;

#[derive(Debug, Clone, Serialize)]
pub struct Zone {
    pub low: f64,
    pub high: f64,
    pub touches: usize,
    pub first_bar: usize,
    pub last_bar: usize,
    #[serde(skip)]
    pub points: Vec<(usize, f64)>,
}

/// Group swing points whose prices lie within `zone_width_pct` of each other.
/// Only pivots from `from_bar..=to_bar` are used.
pub fn find_zones(pivots: &[Pivot], from_bar: usize, to_bar: usize, cfg: &ZoneConfig) -> Vec<Zone> {
    let mut points: Vec<(usize, f64)> = pivots
        .iter()
        .filter(|p| p.index >= from_bar && p.index <= to_bar)
        .map(|p| (p.index, p.price))
        .collect();
    // `partial_cmp` because f64 isn't totally ordered (NaN); prices never are NaN.
    points.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());

    let mut zones: Vec<Zone> = Vec::new();
    let mut cluster: Vec<(usize, f64)> = Vec::new();
    for point in points {
        let starts_new = cluster
            .first()
            .is_some_and(|first| point.1 > first.1 * (1.0 + cfg.zone_width_pct / 100.0));
        if starts_new {
            push_zone(&mut zones, &cluster, cfg);
            cluster.clear();
        }
        cluster.push(point);
    }
    push_zone(&mut zones, &cluster, cfg);
    zones
}

fn push_zone(zones: &mut Vec<Zone>, cluster: &[(usize, f64)], cfg: &ZoneConfig) {
    if cluster.len() < cfg.min_touches {
        return;
    }
    zones.push(Zone {
        low: cluster.iter().map(|p| p.1).fold(f64::MAX, f64::min),
        high: cluster.iter().map(|p| p.1).fold(f64::MIN, f64::max),
        touches: cluster.len(),
        first_bar: cluster.iter().map(|p| p.0).min().unwrap(),
        last_bar: cluster.iter().map(|p| p.0).max().unwrap(),
        points: cluster.to_vec(),
    });
}

/// Breakout above the highest resistance zone that the close has just cleared
/// (or, in forming mode, the nearest zone just above the close).
pub fn resistance_breakout(ctx: &Context) -> Vec<Shape> {
    let cfg = &ctx.cfg.resistance_zone;
    let t = ctx.t;
    let last_touch_allowed = t.saturating_sub(cfg.min_bars_since_touch);
    let zones = find_zones(
        ctx.pivots,
        t.saturating_sub(cfg.lookback_bars),
        last_touch_allowed,
        cfg,
    );
    let close = ctx.s.close[t];

    let chosen = match ctx.mode {
        // The highest zone below today's close (the one just broken).
        Mode::Breakout => zones
            .iter()
            .filter(|z| z.high < close)
            .max_by(|a, b| a.high.partial_cmp(&b.high).unwrap()),
        // The nearest zone above today's close.
        Mode::Forming => zones
            .iter()
            .filter(|z| z.high >= close)
            .min_by(|a, b| a.high.partial_cmp(&b.high).unwrap()),
    };
    let Some(zone) = chosen else {
        return Vec::new();
    };
    let span = zone.last_bar - zone.first_bar;
    let tightness = (zone.high / zone.low - 1.0) * 100.0;
    let quality = 100.0
        * (0.45 * score_between(zone.touches as f64, 2.0, 6.0)
            + 0.30 * score_between(tightness, cfg.zone_width_pct, 0.3)
            + 0.25 * score_between(span as f64, 10.0, 150.0));
    let mut points = zone.points.clone();
    points.sort_by_key(|p| p.0);
    // Price always pulls back from resistance; the stop goes below the low of
    // that pullback, not below the zone itself.
    let pullback_low = ctx.q.min_low(zone.last_bar, ctx.last_pattern_bar());
    vec![Shape {
        kind: PatternKind::ResistanceBreakout,
        start: zone.first_bar,
        line_from: zone.first_bar,
        end: zone.last_bar,
        watch_from: zone.last_bar + 1,
        level: Line::flat(zone.high),
        protective_low: pullback_low,
        height: 0.0,
        quality,
        points,
        earliest_breakout: zone.last_bar + 1,
        latest_breakout: zone.last_bar + ctx.cfg.max_bars_after_pattern,
    }]
}
