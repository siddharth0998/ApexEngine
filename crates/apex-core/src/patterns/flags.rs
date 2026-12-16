//! Flags and pennants: a sharp rise (the flagpole), then a short, tight
//! pause, then a breakout. These are measured directly on bars because the
//! pause is usually too small to produce swing points.
//!
//! * Bull flag – the pause drifts sideways or down inside a channel.
//! * Bull pennant – the pause is a small converging triangle.
//! * High tight flag – the pole nearly doubles price; the pause gives back
//!   little (Bulkowski's best-performing pattern).

use super::{Context, Mode, PatternKind, Shape, pct_above, score_between};
use crate::config::FlagConfig;
use crate::geometry::{Line, fit_line};

/// A flagpole and the pause after it, ending at bar `end`.
struct Flag {
    pole_start: usize,
    pole_top: usize,
    end: usize,
    /// Lines hugging the pause's highs (from above) and lows (from below).
    upper: Line,
    lower: Line,
    flag_low: f64,
    pole_rise_pct: f64,
    retrace: f64,
}

fn find_flag(ctx: &Context, cfg: &FlagConfig, end: usize) -> Option<Flag> {
    let s = ctx.s;
    if end <= cfg.flag_max_bars {
        return None;
    }
    // The pole top: the highest high a "flag length" before `end`, with no
    // higher high since.
    let pole_top = ctx.argmax_high(end - cfg.flag_max_bars, end - cfg.flag_min_bars);
    if ctx.q.max_high(pole_top, end) > s.high[pole_top] {
        return None;
    }
    let pole_start = ctx.argmin_low(pole_top.saturating_sub(cfg.pole_max_bars), pole_top - 1);
    let pole_rise_pct = pct_above(s.high[pole_top], s.low[pole_start]);
    if pole_rise_pct < cfg.pole_min_rise_pct {
        return None;
    }
    let flag_low = ctx.q.min_low(pole_top + 1, end);
    let retrace = (s.high[pole_top] - flag_low) / (s.high[pole_top] - s.low[pole_start]);
    if retrace > cfg.max_retrace {
        return None;
    }
    let upper =
        fit_line(&s.high, pole_top, end).raised_above((pole_top..=end).map(|i| (i, s.high[i])));
    let lower = fit_line(&s.low, pole_top + 1, end)
        .lowered_below((pole_top + 1..=end).map(|i| (i, s.low[i])));
    Some(Flag {
        pole_start,
        pole_top,
        end,
        upper,
        lower,
        flag_low,
        pole_rise_pct,
        retrace,
    })
}

fn flag_shape(ctx: &Context, kind: PatternKind, f: &Flag, level: Line, cfg: &FlagConfig) -> Shape {
    let s = ctx.s;
    let pole_height = s.high[f.pole_top] - s.low[f.pole_start];
    // Tight pause = small channel relative to the pole.
    let channel = (f.upper.at(f.end) - f.lower.at(f.end)) / pole_height;
    let pole_bars = (f.pole_top - f.pole_start).max(1) as f64;
    let quality = 100.0
        * (0.30
            * score_between(
                f.pole_rise_pct / pole_bars,
                cfg.pole_min_rise_pct / cfg.pole_max_bars as f64,
                3.0,
            )
            + 0.30 * (1.0 - f.retrace / cfg.max_retrace)
            + 0.25 * (1.0 - channel).clamp(0.0, 1.0)
            + 0.15
                * score_between(
                    pct_above(s.high[f.pole_top], s.low[f.pole_start]),
                    cfg.pole_min_rise_pct,
                    cfg.pole_min_rise_pct * 2.0,
                ));
    Shape {
        kind,
        start: f.pole_start,
        line_from: f.pole_top,
        end: f.end,
        watch_from: f.pole_top + 1,
        level,
        protective_low: f.flag_low,
        height: pole_height,
        quality,
        points: vec![
            (f.pole_start, s.low[f.pole_start]),
            (f.pole_top, s.high[f.pole_top]),
            (f.end, level.at(f.end)),
        ],
        earliest_breakout: f.end + 1,
        latest_breakout: f.end + 1,
    }
}

/// Bull flag, bull pennant and high tight flag, whichever are enabled.
pub fn flags(ctx: &Context) -> Vec<Shape> {
    let cfg = ctx.cfg;
    // When checking a breakout at `t`, the pause ends the bar before.
    let end = match ctx.mode {
        Mode::Breakout => ctx.t - 1,
        Mode::Forming => ctx.t,
    };
    let mut shapes = Vec::new();

    if cfg.bull_flag.enabled || cfg.bull_pennant.enabled {
        // Flags and pennants share the pole rules (bull_flag's config).
        if let Some(f) = find_flag(ctx, &cfg.bull_flag, end) {
            let upper_falling = f.upper.slope <= 0.0;
            let lower_rising = f.lower.slope > 0.0;
            if upper_falling && lower_rising && cfg.bull_pennant.enabled {
                shapes.push(flag_shape(
                    ctx,
                    PatternKind::BullPennant,
                    &f,
                    f.upper,
                    &cfg.bull_pennant,
                ));
            } else if upper_falling && !lower_rising && cfg.bull_flag.enabled {
                shapes.push(flag_shape(
                    ctx,
                    PatternKind::BullFlag,
                    &f,
                    f.upper,
                    &cfg.bull_flag,
                ));
            }
        }
    }
    if cfg.high_tight_flag.enabled
        && let Some(f) = find_flag(ctx, &cfg.high_tight_flag, end)
    {
        // Breakout above the top of the pause (the pole's high).
        let level = Line::flat(ctx.s.high[f.pole_top]);
        shapes.push(flag_shape(
            ctx,
            PatternKind::HighTightFlag,
            &f,
            level,
            &cfg.high_tight_flag,
        ));
    }
    shapes
}
