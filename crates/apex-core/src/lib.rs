//! apex-core: the pure-Rust heart of ApexEngine.
//!
//! This crate knows nothing about Python. The `apex-py` crate wraps it with
//! PyO3 so Python can call it.
//!
//! Modules:
//!   * `bar`        – the data model: `Timeframe`, `Bar`, `BarSeries`.
//!   * `indicators` – SMA, EMA, RSI, ATR, Bollinger, relative strength, ...
//!   * `pivots`     – swing highs/lows, revealed only once confirmed.
//!   * `geometry`   – fast range max/min, trendlines, regression.
//!   * `patterns`   – the 15 bullish chart-pattern detectors.
//!   * `candles`    – bullish candlestick patterns.
//!   * `strategy`   – the five strategy layers: filters, setups, score, plan.
//!   * `backtest`   – trade simulation, Indian charges, stats, portfolio.
//!   * `engine`     – runs scans and backtests over the whole universe in parallel.
//!   * `config`     – every tunable threshold (filled from YAML).

// Two clippy style lints we turn off on purpose:
// * `!(a > b)` is NOT the same as `a <= b` when a value is NaN ("not enough
//   history yet"): the first fails a filter, the second would pass it.
//   We want the first, so these comparisons are written deliberately.
// * Price data lives in parallel columns (open[i], high[i], ...), and
//   `for i in a..b` reads more clearly than zipped iterator chains.
#![allow(clippy::neg_cmp_op_on_partial_ord, clippy::needless_range_loop)]

// `pub mod bar;` tells the compiler "there is a module in src/bar.rs, and
// code outside this crate may use it".
pub mod backtest;
pub mod bar;
pub mod candles;
pub mod config;
pub mod engine;
pub mod geometry;
pub mod indicators;
pub mod patterns;
pub mod pivots;
pub mod strategy;

// Re-export the most used types so callers can write `apex_core::Bar`
// instead of `apex_core::bar::Bar`.
pub use bar::{Bar, BarError, BarSeries, Timeframe};
