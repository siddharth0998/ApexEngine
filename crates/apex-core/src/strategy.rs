//! Strategy evaluation: from bars and pattern breakouts to ranked signals
//! with a trade plan.
//!
//! A strategy (one YAML file in `config/strategies/`) is five layers, each
//! applied at a bar `t` using only bars `0..=t`:
//!
//! 1. **Tradability** – liquid enough, not a penny stock, not circuit-locked.
//! 2. **Trend** – close above its moving averages, near its yearly high.
//! 3. **Setups** – what triggers a signal: chart-pattern breakouts, plain
//!    N-bar breakouts, pullbacks to the EMA, Bollinger squeezes.
//! 4. **Ranking** – a 0..100 score from relative strength, volume, pattern
//!    quality and candlestick confirmation.
//! 5. **Trade plan** – stop, target and (in the backtest) position size.

use serde::Serialize;

use crate::bar::BarSeries;
use crate::candles::{self, CandleKind};
use crate::config::{ExitMode, StopMethod, StrategyConfig, TradePlanConfig};
use crate::indicators::{
    Bollinger, atr, bollinger, ema, relative_strength, rolling_max, rolling_min, rsi, sma,
};
use crate::patterns::{PatternMatch, PatternStatus, SeriesPatterns};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupKind {
    ChartPattern,
    Breakout,
    Pullback,
    Squeeze,
}

/// One reason a signal fired.
#[derive(Debug, Clone, Serialize)]
pub struct Trigger {
    pub setup: SetupKind,
    /// The pattern name for chart patterns ("cup_handle"), else the setup name.
    pub label: String,
    /// 0..100. Pattern quality for chart patterns; a neutral 50 for the
    /// other setups, which have no shape to grade.
    pub quality: f64,
    /// A structure stop goes just below this price.
    pub protective_low: f64,
    pub pattern: Option<PatternMatch>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScoreParts {
    pub relative_strength: f64,
    pub volume: f64,
    pub pattern_quality: f64,
    pub candlestick: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TradePlan {
    /// Reference entry: the signal bar's close (the backtest really buys at
    /// the next bar's open). For a forming pattern, the breakout level.
    pub entry: f64,
    pub stop: f64,
    pub stop_method: StopMethod,
    /// (entry - stop) / entry, in %.
    pub risk_pct: f64,
    /// entry + target_r x risk; None when the exit is a trailing stop.
    pub target: Option<f64>,
    /// The pattern's classic measured-move target (breakout level + height).
    pub measured_target: Option<f64>,
    pub exit: ExitMode,
}

/// A candidate trade from one strategy, for one stock, at one bar.
#[derive(Debug, Clone, Serialize)]
pub struct Signal {
    pub symbol: String,
    pub bar: usize,
    pub ts: i64,
    /// Breakout = triggered at this bar; forming = a pattern still below
    /// its breakout level (watchlist).
    pub status: PatternStatus,
    pub close: f64,
    /// The best trigger's label.
    pub label: String,
    /// All triggers at this bar, best first.
    pub triggers: Vec<Trigger>,
    pub candles: Vec<CandleKind>,
    pub score: f64,
    pub scores: ScoreParts,
    pub volume_ratio: f64,
    pub rs_short: f64,
    pub rs_long: f64,
    pub atr: f64,
    pub plan: TradePlan,
}

/// Indicator columns a strategy needs, computed once per stock.
struct Columns {
    avg_value: Vec<f64>,
    avg_volume: Vec<f64>,
    trend_sma: Option<Vec<f64>>,
    fast_sma: Vec<f64>,
    slow_sma: Vec<f64>,
    recent_high: Vec<f64>,
    /// (index close, its SMA), lined up with this stock's bars.
    index_regime: Option<(Vec<f64>, Vec<f64>)>,
    atr: Vec<f64>,
    rs_short: Vec<f64>,
    rs_long: Vec<f64>,
    breakout_high: Option<Vec<f64>>,
    breakout_low: Option<Vec<f64>>,
    pullback_ema: Option<Vec<f64>>,
    pullback_rsi: Option<Vec<f64>>,
    squeeze_bands: Option<Bollinger>,
    squeeze_min_width: Option<Vec<f64>>,
}

/// Highest high of the last `period` bars, or of all bars so far for a
/// stock with less history (a recent listing still has a "yearly high").
fn highest_so_far(high: &[f64], period: usize) -> Vec<f64> {
    let mut out = rolling_max(high, period);
    let mut running = f64::MIN;
    for i in 0..high.len().min(period.saturating_sub(1)) {
        running = running.max(high[i]);
        out[i] = running;
    }
    out
}

impl Columns {
    fn new(s: &BarSeries, aligned_index: &[f64], cfg: &StrategyConfig) -> Self {
        let traded_value: Vec<f64> = s.close.iter().zip(&s.volume).map(|(c, v)| c * v).collect();
        let setups = &cfg.setups;
        Columns {
            avg_value: sma(&traded_value, cfg.tradability.avg_value_bars),
            avg_volume: sma(&s.volume, cfg.ranking.volume_avg_bars),
            trend_sma: cfg.trend.close_above_sma.map(|bars| sma(&s.close, bars)),
            fast_sma: sma(&s.close, cfg.trend.fast_sma),
            slow_sma: sma(&s.close, cfg.trend.slow_sma),
            recent_high: highest_so_far(&s.high, cfg.trend.high_lookback_bars),
            index_regime: cfg
                .trend
                .index_above_sma
                .map(|bars| (aligned_index.to_vec(), sma(aligned_index, bars))),
            atr: atr(&s.high, &s.low, &s.close, cfg.plan.atr_bars),
            rs_short: relative_strength(&s.close, aligned_index, cfg.ranking.rs_short_bars),
            rs_long: relative_strength(&s.close, aligned_index, cfg.ranking.rs_long_bars),
            // `as_ref().map(...)`: run the closure only if the setup is configured.
            breakout_high: setups
                .breakout
                .as_ref()
                .map(|b| rolling_max(&s.high, b.lookback_bars)),
            breakout_low: setups
                .breakout
                .as_ref()
                .map(|b| rolling_min(&s.low, b.lookback_bars)),
            pullback_ema: setups.pullback.as_ref().map(|p| ema(&s.close, p.ema_bars)),
            pullback_rsi: setups.pullback.as_ref().map(|p| rsi(&s.close, p.rsi_bars)),
            squeeze_bands: setups
                .squeeze
                .as_ref()
                .map(|q| bollinger(&s.close, q.bb_bars, q.bb_k)),
            squeeze_min_width: setups.squeeze.as_ref().map(|q| {
                let width = bollinger(&s.close, q.bb_bars, q.bb_k).width;
                rolling_min(&width, q.lookback_bars)
            }),
        }
    }

    /// Volume of bar `t` relative to the average of the bars before it.
    fn volume_ratio(&self, s: &BarSeries, t: usize) -> f64 {
        if t == 0 || !(self.avg_volume[t - 1] > 0.0) {
            return 0.0;
        }
        s.volume[t] / self.avg_volume[t - 1]
    }
}

/// Evaluates one strategy on one stock.
pub struct StrategyRunner<'a> {
    s: &'a BarSeries,
    cfg: &'a StrategyConfig,
    cols: Columns,
}

impl<'a> StrategyRunner<'a> {
    /// `aligned_index` is the benchmark's close lined up with this stock's
    /// bars (see `indicators::align_to`); all-NaN if there's no benchmark.
    pub fn new(s: &'a BarSeries, aligned_index: &[f64], cfg: &'a StrategyConfig) -> Self {
        StrategyRunner {
            s,
            cfg,
            cols: Columns::new(s, aligned_index, cfg),
        }
    }

    /// Layer 1. Comparisons with NaN are always false, so a stock without
    /// enough history fails these checks rather than passing them.
    pub fn tradable(&self, t: usize) -> bool {
        let (s, cfg) = (self.s, &self.cfg.tradability);
        let locked = cfg.skip_circuit_locked && s.high[t] == s.low[t];
        self.cols.avg_value[t] >= cfg.min_avg_traded_value && s.close[t] >= cfg.min_price && !locked
    }

    /// Layer 2.
    pub fn in_trend(&self, t: usize) -> bool {
        let (close, cfg) = (self.s.close[t], &self.cfg.trend);
        if let Some(trend_sma) = &self.cols.trend_sma
            && !(close > trend_sma[t])
        {
            return false;
        }
        if cfg.require_fast_above_slow && !(self.cols.fast_sma[t] > self.cols.slow_sma[t]) {
            return false;
        }
        if let Some(max_below) = cfg.max_pct_below_high
            && !(close >= self.cols.recent_high[t] * (1.0 - max_below / 100.0))
        {
            return false;
        }
        // With no benchmark data the index is NaN, so this check fails.
        if let Some((index, index_sma)) = &self.cols.index_regime
            && !(index[t] > index_sma[t])
        {
            return false;
        }
        true
    }

    /// Layer 3: every setup that fires at `t`. `patterns_at_t` are the
    /// chart-pattern matches at this bar (breakouts, or forming ones).
    pub fn triggers_at(&self, t: usize, patterns_at_t: &[PatternMatch]) -> Vec<Trigger> {
        let (s, setups) = (self.s, &self.cfg.setups);
        let mut found = Vec::new();

        if let Some(wanted) = &setups.chart_patterns {
            for m in patterns_at_t {
                if wanted.is_empty() || wanted.contains(&m.kind) {
                    found.push(Trigger {
                        setup: SetupKind::ChartPattern,
                        label: m.kind.as_str().to_string(),
                        quality: m.quality,
                        protective_low: m.protective_low,
                        pattern: Some(m.clone()),
                    });
                }
            }
        }

        let neutral = |setup: SetupKind, label: &str, protective_low: f64| Trigger {
            setup,
            label: label.to_string(),
            quality: 50.0,
            protective_low,
            pattern: None,
        };
        let volume_ratio = self.cols.volume_ratio(s, t);

        // N-bar high breakout: close above the highest high of the previous N bars.
        if let (Some(b), Some(highs), Some(lows)) = (
            &setups.breakout,
            &self.cols.breakout_high,
            &self.cols.breakout_low,
        ) && t >= 1
            && s.close[t] > highs[t - 1]
            && volume_ratio >= b.volume_ratio
        {
            found.push(neutral(SetupKind::Breakout, "breakout", lows[t - 1]));
        }

        // Pullback: touched the EMA recently, RSI cooled off, and today
        // closes above yesterday's high (the bounce).
        if let (Some(p), Some(line), Some(strength)) = (
            &setups.pullback,
            &self.cols.pullback_ema,
            &self.cols.pullback_rsi,
        ) {
            let first = t.saturating_sub(p.touch_within_bars);
            let touched =
                (first..=t).any(|i| s.low[i] <= line[i] * (1.0 + p.touch_tolerance_pct / 100.0));
            let bounce = t >= 1 && s.close[t] > s.high[t - 1] && s.close[t] > line[t];
            let rsi_ok = strength[t] >= p.rsi_min && strength[t] <= p.rsi_max;
            if touched && bounce && rsi_ok {
                let low = (first..=t).map(|i| s.low[i]).fold(f64::MAX, f64::min);
                found.push(neutral(SetupKind::Pullback, "pullback", low));
            }
        }

        // Squeeze: yesterday's bands were near their narrowest in months,
        // today closes above the upper band.
        if let (Some(q), Some(bands), Some(min_width)) = (
            &setups.squeeze,
            &self.cols.squeeze_bands,
            &self.cols.squeeze_min_width,
        ) && t >= 1
        {
            let was_tight =
                bands.width[t - 1] <= min_width[t - 1] * (1.0 + q.width_margin_pct / 100.0);
            if was_tight && s.close[t] > bands.upper[t] && volume_ratio >= q.volume_ratio {
                found.push(neutral(SetupKind::Squeeze, "squeeze", bands.middle[t]));
            }
        }

        // Best first: highest quality, pattern triggers ahead of neutral ones on ties.
        found.sort_by(|a, b| b.quality.total_cmp(&a.quality));
        found
    }

    /// Layers 4 and 5 for a bar where `triggers` fired.
    pub fn build_signal(&self, t: usize, triggers: Vec<Trigger>, status: PatternStatus) -> Signal {
        let (s, cfg) = (self.s, self.cfg);
        let best = &triggers[0];
        let candles = candles::detect(s, t);
        let volume_ratio = self.cols.volume_ratio(s, t);
        let (rs_short, rs_long) = (self.cols.rs_short[t], self.cols.rs_long[t]);

        // RS: logistic curve centred on "same as the index" (50). Beating the
        // index by 15 points maps to ~73, by 30 points to ~88.
        let rs_score = if rs_short.is_nan() || rs_long.is_nan() {
            50.0
        } else {
            100.0 / (1.0 + (-(0.5 * rs_short + 0.5 * rs_long) / 15.0).exp())
        };
        let scores = ScoreParts {
            relative_strength: rs_score,
            // 1x average volume -> 0, 4x or more -> 100.
            volume: ((volume_ratio - 1.0) / 3.0).clamp(0.0, 1.0) * 100.0,
            pattern_quality: best.quality,
            candlestick: if candles.is_empty() { 0.0 } else { 100.0 },
        };
        let w = &cfg.ranking;
        let weight_sum = w.relative_strength + w.volume + w.pattern_quality + w.candlestick;
        let score = if weight_sum > 0.0 {
            (w.relative_strength * scores.relative_strength
                + w.volume * scores.volume
                + w.pattern_quality * scores.pattern_quality
                + w.candlestick * scores.candlestick)
                / weight_sum
        } else {
            0.0
        };

        let entry = match (status, &best.pattern) {
            (PatternStatus::Forming, Some(m)) => m.breakout_level,
            _ => s.close[t],
        };
        let plan = plan_for(&cfg.plan, entry, best, self.cols.atr[t]);
        Signal {
            symbol: s.symbol.clone(),
            bar: t,
            ts: s.ts[t],
            status,
            close: s.close[t],
            label: best.label.clone(),
            triggers,
            candles,
            score,
            scores,
            volume_ratio,
            rs_short,
            rs_long,
            atr: self.cols.atr[t],
            plan,
        }
    }
}

/// Layer 5: where the stop and target go, for a trade triggered by `best`
/// with a reference entry price of `entry`.
pub fn plan_for(cfg: &TradePlanConfig, entry: f64, best: &Trigger, atr_now: f64) -> TradePlan {
    let atr_stop = entry - cfg.atr_multiple * atr_now;
    let (mut stop, mut method) = match cfg.stop {
        StopMethod::Structure => (
            best.protective_low * (1.0 - cfg.stop_buffer_pct / 100.0),
            StopMethod::Structure,
        ),
        StopMethod::Atr => (atr_stop, StopMethod::Atr),
    };
    // A structure stop that's above the entry, or too far below it, is
    // replaced by the ATR stop (when the ATR is known).
    let too_wide = (entry - stop) / entry * 100.0 > cfg.max_risk_pct;
    if method == StopMethod::Structure
        && (stop >= entry || too_wide)
        && atr_stop.is_finite()
        && atr_stop < entry
    {
        stop = atr_stop;
        method = StopMethod::Atr;
    }
    let risk = entry - stop;
    let measured_target = best
        .pattern
        .as_ref()
        .filter(|m| m.height > 0.0)
        .map(|m| m.breakout_level + m.height);
    TradePlan {
        entry,
        stop,
        stop_method: method,
        risk_pct: risk / entry * 100.0,
        target: match cfg.exit {
            ExitMode::Target => Some(entry + cfg.target_r * risk),
            ExitMode::Trailing => None,
        },
        measured_target,
        exit: cfg.exit,
    }
}

/// Everything one strategy produced for one stock.
pub struct StrategyOutput {
    /// Signals at bars >= `from_bar`, oldest first (at most one per bar).
    pub signals: Vec<Signal>,
    /// Patterns forming at the last bar that pass the strategy's filters.
    pub forming: Vec<Signal>,
}

/// Run one strategy over one stock, using its precomputed chart patterns.
pub fn evaluate(
    s: &BarSeries,
    aligned_index: &[f64],
    patterns: &SeriesPatterns,
    cfg: &StrategyConfig,
    from_bar: usize,
) -> StrategyOutput {
    let mut out = StrategyOutput {
        signals: Vec::new(),
        forming: Vec::new(),
    };
    let n = s.len();
    if n < 2 {
        return out;
    }
    let runner = StrategyRunner::new(s, aligned_index, cfg);
    // Pattern breakouts are sorted by bar; walk them alongside `t`.
    let breakouts = &patterns.breakouts;
    let mut next = breakouts.partition_point(|m| m.bar < from_bar);

    for t in from_bar.max(1)..n {
        let first = next;
        while next < breakouts.len() && breakouts[next].bar == t {
            next += 1;
        }
        let patterns_at_t = &breakouts[first..next];
        // Skip the indicator checks on the (many) bars where nothing can fire.
        let only_patterns = cfg.setups.breakout.is_none()
            && cfg.setups.pullback.is_none()
            && cfg.setups.squeeze.is_none();
        if only_patterns && patterns_at_t.is_empty() {
            continue;
        }
        if !runner.tradable(t) || !runner.in_trend(t) {
            continue;
        }
        let triggers = runner.triggers_at(t, patterns_at_t);
        if !triggers.is_empty() {
            let signal = runner.build_signal(t, triggers, PatternStatus::Breakout);
            if signal.score >= cfg.ranking.min_score {
                out.signals.push(signal);
            }
        }
    }

    // Watchlist: patterns close to breaking out at the last bar.
    let last = n - 1;
    if cfg.setups.chart_patterns.is_some() && runner.tradable(last) && runner.in_trend(last) {
        for m in &patterns.forming {
            let triggers = runner.triggers_at(last, std::slice::from_ref(m));
            // `triggers_at` may also add today's non-pattern setups; keep only the pattern.
            let pattern_triggers: Vec<Trigger> = triggers
                .into_iter()
                .filter(|tr| tr.pattern.is_some())
                .collect();
            if !pattern_triggers.is_empty() {
                out.forming.push(runner.build_signal(
                    last,
                    pattern_triggers,
                    PatternStatus::Forming,
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        BreakoutSetup, PatternConfig, SetupsConfig, TradabilityConfig, TrendConfig,
    };
    use crate::patterns::scan_series;
    use crate::patterns::testkit::{path, series, spike};

    fn loose_strategy(setups: SetupsConfig) -> StrategyConfig {
        StrategyConfig {
            tradability: TradabilityConfig {
                min_avg_traded_value: 0.0,
                min_price: 1.0,
                ..Default::default()
            },
            trend: TrendConfig {
                close_above_sma: None,
                require_fast_above_slow: false,
                max_pct_below_high: None,
                ..Default::default()
            },
            setups,
            ..Default::default()
        }
    }

    fn double_bottom_series() -> BarSeries {
        series(
            &path(&[
                (0, 130.0),
                (30, 100.0),
                (45, 115.0),
                (60, 100.5),
                (78, 124.0),
            ]),
            spike(68, 76),
        )
    }

    #[test]
    fn chart_pattern_signal_has_a_structure_stop_and_2r_target() {
        let s = double_bottom_series();
        let patterns = scan_series(&s, &PatternConfig::default(), 0);
        let no_index = vec![f64::NAN; s.len()];
        let double_bottom = |cfg: &StrategyConfig| {
            evaluate(&s, &no_index, &patterns, cfg, 0)
                .signals
                .into_iter()
                .find(|x| x.label == "double_bottom")
                .expect("double bottom signal")
        };

        // The lows are ~100 and the breakout ~116, so the structure stop
        // risks ~15%: more than max_risk_pct (10%) -> the ATR stop is used.
        let mut cfg = loose_strategy(SetupsConfig::default());
        let signal = double_bottom(&cfg);
        assert_eq!(signal.plan.stop_method, StopMethod::Atr);
        assert_eq!(signal.scores.relative_strength, 50.0); // no benchmark -> neutral
        assert!(signal.score > 0.0 && signal.score <= 100.0);

        cfg.plan.max_risk_pct = 20.0;
        let signal = double_bottom(&cfg);
        let plan = &signal.plan;
        assert_eq!(plan.stop_method, StopMethod::Structure);
        assert!(plan.stop < 100.0 && plan.stop > 95.0, "stop {}", plan.stop);
        let target = plan.target.unwrap();
        assert!((target - (plan.entry + 2.0 * (plan.entry - plan.stop))).abs() < 1e-9);
        assert!(plan.measured_target.unwrap() > plan.entry);
    }

    #[test]
    fn trend_filter_blocks_signals() {
        let s = double_bottom_series();
        let patterns = scan_series(&s, &PatternConfig::default(), 0);
        let no_index = vec![f64::NAN; s.len()];
        let mut strict = loose_strategy(SetupsConfig::default());
        strict.trend.require_fast_above_slow = true; // SMA200 needs 200 bars; this series has 79
        assert!(
            evaluate(&s, &no_index, &patterns, &strict, 0)
                .signals
                .is_empty()
        );
    }

    #[test]
    fn plain_breakout_setup() {
        let s = series(
            &path(&[(0, 100.0), (40, 104.0), (45, 112.0)]),
            spike(41, 45),
        );
        let patterns = scan_series(&s, &PatternConfig::default(), 0);
        let no_index = vec![f64::NAN; s.len()];
        let setups = SetupsConfig {
            chart_patterns: None,
            breakout: Some(BreakoutSetup::default()),
            pullback: None,
            squeeze: None,
        };
        let out = evaluate(&s, &no_index, &patterns, &loose_strategy(setups), 0);
        assert!(
            out.signals
                .iter()
                .any(|x| x.label == "breakout" && x.bar >= 41)
        );
        assert!(
            out.signals
                .iter()
                .all(|x| x.triggers.iter().all(|tr| tr.setup == SetupKind::Breakout))
        );
    }

    #[test]
    fn highest_so_far_fills_the_warmup() {
        let h = [1.0, 3.0, 2.0, 5.0, 4.0];
        assert_eq!(highest_so_far(&h, 3), vec![1.0, 3.0, 3.0, 5.0, 5.0]);
    }
}
