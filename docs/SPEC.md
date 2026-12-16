# Project: ApexEngine — Indian stock screener & backtester

> The original specification, kept as the reference for every phase.
> Decisions made along the way are recorded at the bottom.

## Goal
Build a fast personal tool that downloads daily price data for Nifty 500 stocks,
runs my own buy strategies (indicator rules + chart pattern recognition), ranks the
best swing-trading candidates each evening, and backtests every strategy on history.
Design it so intraday timeframes can be added later without a rewrite.

## Tech stack
- **Rust core engine** (indicators, pivot detection, chart patterns, candlestick
  patterns, strategy evaluation, backtester). Use `rayon` to process stocks in
  parallel. Expose it to Python with **PyO3 + maturin**.
- **Python layer**: data fetching, storage, CLI, Telegram alerts, scheduling,
  and later ML experiments.
- **Storage**: Parquet files (one table of OHLCV bars), optionally DuckDB for queries.
- **Config**: strategies and parameters in YAML, so I can change rules without
  recompiling.

## Code style (important)
I'm learning Rust and this domain, so:
- Write simple, readable, well-commented code. Prefer clarity over clever idioms.
- Explain non-obvious Rust concepts (lifetimes, traits, PyO3 bindings) in comments.
- Keep functions small and named clearly.

## Data layer (Python)
1. **Universe**: download the Nifty 500 constituents CSV from
   `https://www.niftyindices.com/IndexConstituent/ind_nifty500list.csv`.
   Save with a date so I can track changes (index rebalances twice a year).
2. **Backfill**: pull 5+ years of split-adjusted daily OHLCV via `yfinance`
   (symbols as `SYMBOL.NS`). Handle failures and retries per symbol.
3. **Daily update**: download NSE's UDiFF CM bhavcopy, one zip per day containing
   all stocks:
   `https://nsearchives.nseindia.com/content/cm/BhavCopy_NSE_CM_0_0_0_YYYYMMDD_F_0000.csv.zip`
   - Send a browser-like User-Agent, keep requests slow, cache every file locally.
   - Download one sample first and verify the column names (expected fields like
     TckrSymb, SctySrs, OpnPric, HghPric, LwPric, ClsPric, PrvsClsgPric,
     TtlTradgVol, TradDt). Filter to series EQ and Nifty 500 symbols.
   - Skip weekends and NSE holidays gracefully (a missing file is not an error).
4. **Corporate actions**: bhavcopy prices are NOT split/bonus adjusted. Detect a
   corporate action when today's previous-close field doesn't match my stored last
   close (beyond a small tolerance). When that happens, re-fetch adjusted history
   for that symbol and log it.
5. **Data model**: a `Bar` with symbol, timestamp, open, high, low, close, volume,
   plus a `Timeframe` enum (Daily now; Min1/Min5/Min15 later). Nothing in the
   engine should assume daily bars.

## Core engine (Rust)
### Indicators
SMA, EMA, RSI, ATR, rolling max/min, average volume, Bollinger Band width,
relative strength vs the Nifty 500 index (3- and 6-month returns).

### Pivot detection
Find swing highs and lows using a minimum bar distance and a minimum % move
(prominence). Pivots must only use data available up to the current bar
(no look-ahead).

### Chart patterns (bullish)
Each detector returns: matched (bool), breakout level, pattern start/end, and a
quality score 0–100. Use Thomas Bulkowski's *Encyclopedia of Chart Patterns*
identification rules as the reference.
- Double bottom
- Inverse head & shoulders
- Cup & handle
- Ascending triangle
- Bull flag
- VCP (volatility contraction pattern: successively smaller pullbacks)
- Support/resistance zones (clustered pivots)

Require a breakout close above the pattern's resistance/neckline with volume
≥ 1.5× the 20-day average (make thresholds configurable).

### Candlestick patterns
Hammer, bullish engulfing, morning star, piercing line, used as entry triggers.

### Strategy pipeline (layers, all configurable in YAML)
1. **Tradability**: min average traded value, min price, skip circuit-locked stocks.
2. **Trend**: close > 50 SMA, 50 SMA > 200 SMA, within X% of 52-week high.
3. **Setup**: any of breakout / pullback-in-uptrend / volatility squeeze /
   chart pattern breakout.
4. **Ranking**: weighted score of relative strength, volume ratio, pattern
   quality, candlestick confirmation.
5. **Trade plan for each pick**: entry, stop-loss (structure-based or entry − 2×ATR),
   target (2R) or trailing exit rule, position size risking 1% of capital.

## Backtester (Rust)
- Entry at the NEXT bar's open after the signal (no look-ahead).
- Configurable costs: brokerage, STT, exchange charges, slippage.
- Report per strategy AND per individual pattern: number of trades, win rate,
  average win/loss, expectancy, profit factor, max drawdown, CAGR.
- Train/test split (e.g. tune on 2020–2024, validate on 2025–2026) to catch
  overfitting.
- Warn when trades < 100 (results not statistically meaningful).
- Note survivorship bias in the report, and support historical constituent lists
  if I provide them.

## Output & automation (Python)
- CLI commands: `backfill`, `update`, `scan`, `backtest --strategy <name>`.
- `scan` prints a ranked table and saves CSV + a simple HTML report.
- Send the top picks (with trade plan) to me via a Telegram bot.
- Cron job at ~7 PM IST on weekdays: update → scan → alert. Log every run.

## Performance targets
- Daily scan of 500 stocks (all indicators + all patterns): < 1 second.
- Full 5-year backtest of all strategies: < 30 seconds.
- Benchmark and print timings.

## Testing
- Unit tests for each indicator against known values.
- Pattern detector tests on synthetic price series: generate a perfect double
  bottom, cup & handle, etc., plus near-misses that must NOT match.
- A look-ahead test: running the scanner on data truncated at day D must give
  the same signals as running on full data and reading day D.

## How to work
Build in phases and stop after each one to show me results before continuing:
1. Project structure + data layer (backfill + daily update working).
2. Rust indicators + Python bindings + simple trend/breakout scan.
3. Pivots + chart pattern detectors + candlestick patterns, with tests.
4. Ranking + trade plans + Telegram output.
5. Backtester with per-pattern reports.
6. Automation, README, and setup instructions.

Ask me before any major design decision. Keep a README explaining the
architecture and how to run each command.

## Future (design for it, don't build yet)
- Intraday data from a broker API (e.g. Zerodha Kite Connect) via the same
  `Bar` + `Timeframe` model.
- ML pattern discovery: label price windows by forward outcome (e.g. +8% before
  −4% within 20 bars) and train a 1D-CNN in Python on engine-generated features.

---

## Decisions log

| Date | Decision | Why |
|---|---|---|
| 2026-10-31 | Project name ApexEngine; Python package `apex`, CLI `apex` | from the repo folder |
| 2026-10-31 | Rust installed with official rustup | user's choice |
| 2026-10-31 | One Parquet file per timeframe (`data/bars/daily.parquet`), rewritten atomically | user's choice; ~1.1M rows, ~19 MB |
| 2026-10-31 | Bhavcopy series EQ + BE; REITs (RR) not tracked | user's choice; keeps stocks moved to trade-for-trade continuous |
| 2026-10-31 | Cargo workspace: `apex-core` (pure Rust) + `apex-py` (PyO3 0.30) | `cargo test` without Python; engine reusable |
| 2026-10-31 | Yahoo `auto_adjust=False` (split-adjusted, not dividend-adjusted) | matches NSE's previous-close convention |
| 2026-10-31 | Benchmark stored in its own file `index_daily.parquet`, volume = 0 | never scanned as a stock; volume units differ by source |
| 2026-10-31 | Bhavcopy rows matched by symbol, then ISIN | handles renames (ICICIPRULI → ICICILIFE) |
| 2026-10-31 | Phases 2–6 built in one go | user: "do every phase", final outcome = top-k stocks with chart-pattern breakout as the main filter |
| 2026-10-31 | Patterns = rule-based geometry over swing points; ML deferred to a proposed Phase 7 (meta-labelling) | explainable, testable per pattern; ML needs the backtest's trades as training data first |
| 2026-10-31 | A swing point is usable only from its `confirmed_at` bar; tests compare truncated vs full history | guarantees no look-ahead in scan and backtest |
| 2026-10-31 | 15 patterns: double/triple bottom, inverse H&S, cup & handle, rounding bottom, ascending/symmetrical triangle, falling wedge, rectangle, trendline, resistance, bull flag, pennant, high tight flag, VCP | the common bullish breakout patterns; bearish ones skipped (long-only) |
| 2026-10-31 | Breakout = first close above the line since the pattern, volume ≥ 1.5× 20-bar avg, pattern low not undercut, within 40 bars | one rule shared by every pattern, all thresholds in `config/patterns.yaml` |
| 2026-10-31 | Bars handed to Rust once as a `Market` object; configs and results cross as JSON | one copy per run; serde `deny_unknown_fields` catches YAML typos; `apex-core` stays Python-free |
| 2026-10-31 | Strategies as YAML files with five layers (tradability, trend, setup, ranking, plan) | add a strategy without code |
| 2026-10-31 | Main strategy `chart_breakout`: all patterns, SMA50 > SMA200, within 25% of the 52-week high, Nifty 500 > SMA50, 3×ATR trailing exit, 120-bar max hold | best train-period (2015–2021) result; test 2022–2026: +0.10R, 14.2% CAGR, 25.8% max DD |
| 2026-10-31 | No pattern removed based on backtest results | per-pattern expectancy flips between train and test (e.g. ascending triangle +0.32R → −0.10R) |
| 2026-10-31 | Pattern rules tightened only for geometric reasons after visual QA (IH&S shoulders/neckline, triangle symmetry, VCP higher lows, flag line) | avoid fitting rules to backtest noise |
| 2026-10-31 | When the market filter blocks buys, the scan also shows a clearly labelled "ignoring the market filter" list | still useful as a watchlist; the backtest shows weak-market breakouts earn about half as much (+0.07R vs +0.13R) |
| 2026-10-31 | Top picks: main-strategy signals first, then by score + 3 per other strategy agreeing | the main filter the user asked for stays primary |
| 2026-10-31 | Fills: next open + 0.1% slippage, stop assumed hit before target on the same bar, delivery charges (STT, stamp, exchange, SEBI, GST) | conservative and realistic for swing trades |
| 2026-10-31 | Model portfolio: ₹10 lakh, 1% risk per trade, max 10 positions, max 20% per position | default until the user gives their capital |
| 2026-10-31 | Reports are self-contained HTML with inline SVG charts (no JS libraries) | open offline, light/dark mode, nothing to install |
| 2026-10-31 | Telegram credentials from env vars or git-ignored `.env`; token never logged | secrets stay out of the repo and logs |
| 2026-10-31 | `apex daily` via launchd at 19:15 and 21:15 IST weekdays; exit 3 = data not published yet; once per day via `data/state/daily.json` | NSE publishes 18:00–20:00; the second run covers late days. Plist written, not installed (awaiting approval) |
| 2026-11-06 | Chart viewer `apex web`: local FastAPI server (127.0.0.1 only) + static page with TradingView Lightweight Charts v4.2.3, vendored | user's choice (local web app over Streamlit); trading-app feel, works offline |
| 2026-11-06 | Viewer timeframes 1D / 1W / 1M built from daily bars; 1h disabled until an intraday source is chosen | user's choice: skip hourly for now (Yahoo hourly ≈ 2 years only; Kite Connect is paid) |
| 2026-11-06 | Patterns found on daily bars only, then drawn on the weekly/monthly chart | user's choice: only daily rules are backtested |
| 2026-12-06 | `apex update` tries every calendar day, not only weekdays; it stops if ≥20 stocks and >25% of a day's stocks fail the previous-close check | the Sunday 2026-11-08 Diwali Muhurat session was skipped, so 347 stocks were wrongly rescaled as "corporate actions" (reversed, then re-processed from 11-08) |
| 2026-12-07 | Chart drawing tools in `apex web` (trend, level, box, Fib retracement, long/short position, measure), built on Lightweight Charts' series-primitive plugin API | user asked for free TradingView-style tools; LC has none built in. Anchored to date + price so they survive timeframe/range changes; saved server-side per stock in `data/drawings/` (not localStorage) so they don't depend on the browser |
| 2026-12-07 | Position tool defaults = engine defaults (2×ATR stop, 2R target, 1% risk, 20% cap, delivery charges from backtest.yaml); "result" is simulated on the candles on screen, stop first if one bar hits both | same assumptions as the backtest, so the numbers agree |
