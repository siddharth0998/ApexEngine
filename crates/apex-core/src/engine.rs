//! The universe-wide entry points: `scan` (today's signals) and `backtest`
//! (every historical signal, simulated).
//!
//! Each stock is independent, so the work is split across CPU cores with
//! `rayon`: `.par_iter()` is a drop-in replacement for `.iter()` that runs
//! the closure on a thread pool. Rust's ownership rules guarantee at compile
//! time that the threads can't step on each other's data.

use rayon::prelude::*;
use serde::Serialize;

use crate::backtest::{
    Entry, GroupStats, PortfolioResult, Trade, group_stats, simulate, simulate_portfolio,
};
use crate::bar::BarSeries;
use crate::config::{BacktestConfig, PatternConfig, StrategyConfig};
use crate::indicators::{align_to, atr};
use crate::patterns::{SeriesPatterns, scan_series};
use crate::strategy::{Signal, StrategyOutput, evaluate};

/// All stocks plus the benchmark index.
pub struct Market {
    pub series: Vec<BarSeries>,
    pub index_ts: Vec<i64>,
    pub index_close: Vec<f64>,
}

/// Patterns and strategy outputs for one stock.
struct Analysis {
    outputs: Vec<StrategyOutput>,
}

fn analyze(
    market: &Market,
    s: &BarSeries,
    patterns: &PatternConfig,
    strategies: &[StrategyConfig],
    from_ts: i64,
) -> Analysis {
    // First bar at or after `from_ts`.
    let from_bar = s.ts.partition_point(|&ts| ts < from_ts);
    let found: SeriesPatterns = scan_series(s, patterns, from_bar);
    let aligned = align_to(&s.ts, &market.index_ts, &market.index_close);
    Analysis {
        outputs: strategies
            .iter()
            .map(|cfg| evaluate(s, &aligned, &found, cfg, from_bar))
            .collect(),
    }
}

fn analyze_all(
    market: &Market,
    patterns: &PatternConfig,
    strategies: &[StrategyConfig],
    from_ts: i64,
) -> Vec<Analysis> {
    market
        .series
        .par_iter()
        .map(|s| analyze(market, s, patterns, strategies, from_ts))
        .collect()
}

// ---------------------------------------------------------------------------
// Scan
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct StrategyScan {
    pub name: String,
    pub description: String,
    /// Signals with ts >= from_ts, best score first.
    pub signals: Vec<Signal>,
    /// Patterns about to break out (watchlist), best score first.
    pub forming: Vec<Signal>,
}

#[derive(Debug, Serialize)]
pub struct ScanReport {
    pub symbols: usize,
    pub bars: usize,
    pub strategies: Vec<StrategyScan>,
}

fn by_score_desc(signals: &mut [Signal]) {
    signals.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.symbol.cmp(&b.symbol))
    });
}

/// Signals at or after `from_ts` (e.g. today's date) for every strategy.
pub fn scan(
    market: &Market,
    patterns: &PatternConfig,
    strategies: &[StrategyConfig],
    from_ts: i64,
) -> ScanReport {
    let analyses = analyze_all(market, patterns, strategies, from_ts);
    let mut report = ScanReport {
        symbols: market.series.len(),
        bars: market.series.iter().map(|s| s.len()).sum(),
        strategies: Vec::new(),
    };
    for (k, cfg) in strategies.iter().enumerate() {
        let mut signals: Vec<Signal> = Vec::new();
        let mut forming: Vec<Signal> = Vec::new();
        for a in &analyses {
            signals.extend(a.outputs[k].signals.iter().cloned());
            forming.extend(a.outputs[k].forming.iter().cloned());
        }
        by_score_desc(&mut signals);
        by_score_desc(&mut forming);
        report.strategies.push(StrategyScan {
            name: cfg.name.clone(),
            description: cfg.description.clone(),
            signals,
            forming,
        });
    }
    report
}

// ---------------------------------------------------------------------------
// Backtest
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct BacktestResult {
    pub strategy: String,
    pub signals: usize,
    /// Signals with no trade: the next bar opened below the stop, or the
    /// signal is on the last bar.
    pub no_entry: usize,
    /// Trades still open at the end of the data (excluded from stats).
    pub open_trades: usize,
    pub summary: GroupStats,
    /// One group per setup / pattern. Each trigger of a signal counts, so a
    /// bar with a double bottom AND a resistance breakout appears in both.
    pub by_label: Vec<GroupStats>,
    pub portfolio: PortfolioResult,
    pub trades: Vec<Trade>,
    pub warnings: Vec<String>,
}

/// Trades for one stock and one strategy: one list taking each signal's
/// best trigger (no two trades in this stock at once), and one per trigger
/// label (no overlap within a label).
fn trades_for(
    series_index: usize,
    s: &BarSeries,
    signals: &[Signal],
    cfg: &StrategyConfig,
    bt: &BacktestConfig,
) -> (Vec<Trade>, Vec<Trade>, usize) {
    let atr_column = atr(&s.high, &s.low, &s.close, cfg.plan.atr_bars);
    let mut strategy_trades = Vec::new();
    let mut label_trades: Vec<Trade> = Vec::new();
    let mut busy_until: Option<usize> = None; // exit bar of the current strategy trade
    let mut label_busy: Vec<(String, usize)> = Vec::new();
    let mut no_entry = 0;

    for signal in signals {
        let free = busy_until.is_none_or(|exit_bar| signal.bar >= exit_bar);
        if free {
            let entry = Entry {
                series: series_index,
                signal_bar: signal.bar,
                stop: signal.plan.stop,
                label: &signal.label,
                score: signal.score,
            };
            match simulate(s, &atr_column, &entry, &cfg.plan, &bt.costs) {
                Some(trade) => {
                    // An open trade blocks the rest of the series.
                    busy_until = Some(if trade.is_open() {
                        usize::MAX
                    } else {
                        trade.exit_bar
                    });
                    strategy_trades.push(trade);
                }
                None => no_entry += 1,
            }
        }
        for trigger in &signal.triggers {
            let slot = label_busy
                .iter()
                .position(|(label, _)| *label == trigger.label);
            if slot.is_some_and(|i| signal.bar < label_busy[i].1) {
                continue;
            }
            let plan = crate::strategy::plan_for(&cfg.plan, signal.close, trigger, signal.atr);
            let entry = Entry {
                series: series_index,
                signal_bar: signal.bar,
                stop: plan.stop,
                label: &trigger.label,
                score: signal.score,
            };
            if let Some(trade) = simulate(s, &atr_column, &entry, &cfg.plan, &bt.costs) {
                let until = if trade.is_open() {
                    usize::MAX
                } else {
                    trade.exit_bar
                };
                match slot {
                    Some(i) => label_busy[i].1 = until,
                    None => label_busy.push((trigger.label.clone(), until)),
                }
                label_trades.push(trade);
            }
        }
    }
    (strategy_trades, label_trades, no_entry)
}

/// Every trading day across all stocks from `start_ts` on.
fn timeline(market: &Market, start_ts: i64) -> Vec<i64> {
    let mut days: Vec<i64> = market
        .series
        .iter()
        .flat_map(|s| s.ts.iter().copied().filter(|&ts| ts >= start_ts))
        .collect();
    days.sort_unstable();
    days.dedup();
    days
}

pub fn backtest(
    market: &Market,
    patterns: &PatternConfig,
    strategies: &[StrategyConfig],
    bt: &BacktestConfig,
) -> Vec<BacktestResult> {
    let start_ts = bt.start_ts.unwrap_or(i64::MIN);
    let analyses = analyze_all(market, patterns, strategies, start_ts);
    let days = timeline(market, start_ts);

    let mut results = Vec::new();
    for (k, cfg) in strategies.iter().enumerate() {
        // Per stock, in parallel: (strategy trades, per-label trades, no-entry count).
        let per_series: Vec<(Vec<Trade>, Vec<Trade>, usize)> = market
            .series
            .par_iter()
            .enumerate()
            .map(|(i, s)| trades_for(i, s, &analyses[i].outputs[k].signals, cfg, bt))
            .collect();

        let signals: usize = analyses.iter().map(|a| a.outputs[k].signals.len()).sum();
        let no_entry: usize = per_series.iter().map(|p| p.2).sum();
        let mut trades: Vec<Trade> = Vec::new();
        let mut label_trades: Vec<Trade> = Vec::new();
        for (st, lt, _) in per_series {
            trades.extend(st);
            label_trades.extend(lt);
        }
        trades.sort_by(|a, b| {
            a.entry_ts
                .cmp(&b.entry_ts)
                .then_with(|| a.symbol.cmp(&b.symbol))
        });

        let all: Vec<&Trade> = trades.iter().collect();
        let summary = group_stats(&cfg.name, &all, bt.split_ts);
        let mut labels: Vec<String> = label_trades.iter().map(|t| t.label.clone()).collect();
        labels.sort();
        labels.dedup();
        let by_label = labels
            .iter()
            .map(|label| {
                let group: Vec<&Trade> =
                    label_trades.iter().filter(|t| &t.label == label).collect();
                group_stats(label, &group, bt.split_ts)
            })
            .collect();
        let portfolio =
            simulate_portfolio(&trades, &market.series, &days, &bt.portfolio, &bt.costs);
        let open_trades = trades.iter().filter(|t| t.is_open()).count();

        let mut warnings = Vec::new();
        if summary.all.trades < 100 {
            warnings.push(format!(
                "Only {} closed trades: too few to trust these numbers (aim for 100+).",
                summary.all.trades
            ));
        }
        warnings.push(
            "Survivorship bias: the universe is today's Nifty 500, so stocks that dropped out of the index \
             (often after falling) are missing. Real results would likely be worse."
                .to_string(),
        );

        results.push(BacktestResult {
            strategy: cfg.name.clone(),
            signals,
            no_entry,
            open_trades,
            summary,
            by_label,
            portfolio,
            trades,
            warnings,
        });
    }
    results
}
