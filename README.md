# ApexEngine

A personal screener and backtester for Indian stocks (Nifty 500). Each
evening it downloads the day's prices, looks for **chart-pattern breakouts**
(15 patterns, detected in Rust), filters and ranks them, and gives you a
short list of stocks to consider for the next session, with an entry, a
stop and a chart for each. Every rule can be backtested over 2015–today with
Indian trading costs.

The full specification is in [docs/SPEC.md](docs/SPEC.md).

**Status: Phases 1–6 done.** Data, indicators, patterns, ranking, reports,
Telegram alerts, backtester and the daily job all work. The launchd
schedule is installed and runs on weekdays at 19:15 and 21:15 (see [Scheduling](#scheduling)).

> This is a research tool, not investment advice. Backtests are optimistic
> (see [Honesty notes](#honesty-notes)); look at the chart before any trade.

---

## Quick start

```bash
# first time
uv sync                      # build the Rust engine + install Python deps
uv run apex backfill         # ~4 min: 11 years of history
uv run apex update           # catch up to the latest bhavcopy

# every trading day after ~7 PM IST
uv run apex daily            # update -> scan -> HTML report (-> Telegram if set up)
# or step by step:
uv run apex update
uv run apex scan             # prints the picks, writes data/reports/scan_<date>.html
```

Open `data/reports/scan_latest.html` in a browser for the charts, or run
`uv run apex web` to explore any stock interactively (see [Chart viewer](#chart-viewer-apex-web)).

### What the scan gives you

```
Market: Nifty 500 21,896 is 3.0% below its 50-day average (22,565) -> market filter BLOCKS new buys

TOP PICKS  (main strategy: chart_breakout; ranked by score, +3 per agreeing strategy)
   Symbol  Pick  Setup          Close    Stop  Risk %  Vol x  RS 3m  Strategies
1  ...
```

* **Top picks**: one row per stock, best signal first. Stocks with a
  `chart_breakout` (the main strategy) signal always rank first; each other
  strategy that also flags the stock adds 3 points.
* **Each strategy's list**: every strategy's own ranked signals.
* **Forming**: patterns within 3% *below* their breakout level. A watchlist,
  not a buy.
* **Market filter**: when the Nifty 500 is below its 50-day average, the
  tested strategies buy nothing. The scan then also shows what *would*
  qualify with the filter switched off, clearly labelled, as a watchlist for
  when the market recovers.
* **Plan per signal**: the entry is the next session's open. The stop sits
  just below the pattern's low (or 2×ATR if that is more than 10% away).
  The exit is a 3×ATR trailing stop.

---

## Architecture

```
          Python (python/apex)                              Rust (crates/)
 ┌────────────────────────────────────────┐   ┌─────────────────────────────────────┐
 │ cli.py       apex <command>            │   │ apex-core  (pure Rust, no Python)   │
 │ universe / backfill / update / store   │   │   bar.rs         Bar, BarSeries     │
 │   data/bars/*.parquet                  │   │   indicators.rs  SMA EMA RSI ATR BB │
 │ engine.py    parquet -> numpy ─────────┼──▶│   pivots.rs      swing highs/lows   │
 │ rules.py     YAML -> JSON ─────────────┼──▶│   geometry.rs    range max, lines   │
 │                                        │   │   patterns/      15 detectors       │
 │ scan.py      top picks, watchlist  ◀───┼───│   candles.rs     candlesticks       │
 │ backtest.py  stats, trades CSV     ◀───┼───│   strategy.rs    5 strategy layers  │
 │ report.py    HTML + SVG charts         │   │   backtest.rs    trades, portfolio  │
 │ alerts.py    Telegram                  │   │   engine.rs      rayon, all stocks  │
 │ daily.py     the evening job           │   │ apex-py   PyO3 bindings: Market,    │
 └────────────────────────────────────────┘   │           indicators (apex._engine) │
                                              └─────────────────────────────────────┘
```

* **Rust does all the analysis.** Python hands over every stock's bars as
  numpy arrays *once* (`apex._engine.Market`, about 0.1 s for 1.1M bars).
  Rust then runs every stock on a separate CPU core (rayon) with Python's
  interpreter lock released.
* **Configs go in as JSON, results come back as JSON.** That keeps
  `apex-core` free of Python types, so `cargo test` runs on its own. It
  also lets serde reject misspelled config keys with a clear message.
* **Nothing assumes daily bars.** Indicators and patterns count bars, not
  days, so intraday data can be added later as `data/bars/5m.parquet`.

### Speed (`uv run apex bench`, 497 stocks, 1.14M bars, M-series Mac)

| Stage | Time |
|---|---|
| read parquet | 70 ms |
| copy into Rust | 110 ms |
| scan, 6 strategies, 15 patterns | 80 ms |
| backtest, 6 strategies, 11 years | 430 ms |

---

## How pattern detection works

1. **Swing points** (`pivots.rs`). A swing high is the highest high within
   4 bars on each side, followed by a fall of at least 4%. Swing lows are
   the mirror image. Each swing point records the bar at which it became
   *known* (`confirmed_at`), and is only used from then on.
2. **Shapes** (`patterns/*.rs`). At each bar, each detector proposes
   patterns from the swing points known so far: "these three lows form a
   triple bottom, and its breakout line is at this price".
3. **Breakout** (`patterns/mod.rs`). Bar *t* is a breakout when all of these hold:
   * its close is the **first close above the line** since the pattern formed;
   * volume is at least 1.5× the 20-bar average;
   * the pattern is still intact (no undercut of its low);
   * it comes within 40 bars of the pattern's end.

Detection only ever reads bars up to *t*. Tests in Rust and Python cut the
data at every bar D and check that the result at D is identical to the
full-history run, so the scan can't peek into the future.

| Pattern | Rule in one line |
|---|---|
| double_bottom | two lows within 4%, peak ≥ 10% above them, after a 10%+ decline |
| triple_bottom | three lows within 4%, both peaks ≥ 8% above |
| inverse_head_shoulders | head ≥ 3% below shoulders within 6% of each other; neckline breakout |
| cup_handle | rounded 12–50% cup, rims within 5%, handle in the upper half |
| rounding_bottom | long saucer with its low in the middle, recovered 80%+ |
| ascending_triangle | flat top (2+ touches within 2.5%) and rising lows |
| symmetrical_triangle | falling highs and rising lows, converging, roughly symmetric |
| falling_wedge | highs and lows both falling, highs faster |
| rectangle | flat top and flat bottom, 4–20% tall |
| trendline_breakout | 3+ falling swing highs on one straight line |
| resistance_breakout | 3+ swing points clustered within 1.5% |
| bull_flag | +15% pole in ≤ 15 bars, short pause giving back ≤ 50% |
| bull_pennant | same pole, pause is a small converging triangle |
| high_tight_flag | ~+90% in ≤ 40 bars, tight pause giving back ≤ 25% |
| vcp | 2+ pullbacks, each ≤ 0.8× the previous, higher lows, volume drying up |

Every threshold is in `config/patterns.yaml`. To see what the engine finds
in one stock, run `uv run apex patterns ZYDUSLIFE`. It prints every breakout
and forming pattern, and writes `data/reports/patterns_ZYDUSLIFE.html` with
one chart per pattern.

---

## Strategies (`config/strategies/*.yaml`)

Each strategy is five layers:

1. **Tradability**: ≥ ₹10 cr/day traded, price ≥ ₹50, not circuit-locked.
2. **Trend**: stock and/or market trend filters.
3. **Setup**: which pattern(s) or other trigger fires the signal.
4. **Ranking**: score 0–100 built from four parts:
   * 35% relative strength vs the Nifty 500 (3 and 6 months);
   * 20% breakout volume;
   * 35% pattern quality;
   * 10% bullish candlestick.
5. **Plan**: structure or ATR stop, then a trailing stop or a fixed target.

### Results: 2015-01-01 → 2026-10-30, all costs included

Train = 2015–2021, test = 2022–2026. All rules were chosen using the train
period only. The portfolio columns use a model account of ₹10 lakh, risking
1% per trade, with at most 10 positions.

| Strategy | Setup | Test trades | Test expectancy | Train CAGR / max DD | Test CAGR / max DD |
|---|---|---|---|---|---|
| **chart_breakout** (main) | any of the 15 patterns, trend template, market filter | 2,281 | **+0.10R** | 14.8% / 16.5% | **14.2% / 25.8%** |
| continuation_breakout | cup, VCP, flags, ascending triangle, rectangle, resistance | 1,611 | +0.10R | 8.6% / 22.7% | 6.3% / 27.7% |
| reversal_breakout | bottoms, inverse H&S, wedge, triangle, trendline | 2,424 | +0.07R | 5.7% / 27.6% | 5.4% / 26.1% |
| momentum_breakout | close > 20-day high on 1.5× volume | 3,584 | +0.14R | 10.8% / 26.0% | 7.8% / 26.7% |
| pullback | bounce off the 20-day EMA | 5,453 | +0.12R | 14.5% / 17.2% | 6.5% / 31.1% |
| squeeze | Bollinger squeeze breakout | 749 | +0.04R | 5.6% / 23.4% | 0.0% / 22.5% |
| *Nifty 500 buy & hold* | | | | *12.0% / 38.3%* | *7.9% / 18.8%* |

*Expectancy* (+0.10R) is the average profit per trade in units of the risk
taken: risking ₹1,000 per trade earned about ₹100 on average. The win rate is
only ~33%. This is typical for breakout trading: many small losses and a few
large winners caught by the trailing stop.

### Calibration: what was tried and what was learned

The working is in docs/SPEC.md (decisions log). In short:

* Starting point: any pattern, close > SMA50, 2R target. Result: +0.67% per
  trade, a 4.9% CAGR portfolio with a 40% drawdown.
* Adding **SMA50 > SMA200 and within 25% of the yearly high** lifted train
  expectancy from 0.10R to 0.16R.
* A **3×ATR trailing exit** beat a fixed 2R target for the portfolio.
* A **market filter** (Nifty 500 > its SMA50) cut drawdowns the most.
  Breakouts taken while the market was below its SMA50 still made money,
  but less: +0.07R over 867 trades vs +0.13R over 3,873. The filter's main
  value is avoiding clustered losses in sell-offs.
* **Per-pattern results are not stable.** For example, ascending triangles
  were the best pattern in train (+0.32R) and lost money in test (−0.10R).
  So no pattern was dropped based on the backtest. The per-pattern table in
  the backtest report is for your judgement, with train and test side by side.
* Pattern rules were tightened only for *geometric* reasons, after looking
  at real examples: inverse H&S shoulders and neckline, symmetrical
  triangle symmetry, VCP higher lows. Backtest results were not used for this.

---

## Commands

```bash
uv run apex info                       # what's stored
uv run apex universe                   # refresh the Nifty 500 list
uv run apex backfill [--symbols TCS INFY] [--start 2020-01-01]
uv run apex update [--from 2026-10-01]

uv run apex scan                       # today's picks + HTML report
uv run apex scan --days 5              # signals from the last 5 sessions
uv run apex scan --strategy chart_breakout pullback --top 20
uv run apex patterns COFORGE           # raw pattern detection for one stock, with charts
uv run apex web                        # interactive chart viewer at http://127.0.0.1:8765/

uv run apex backtest                   # all strategies in scan.strategies
uv run apex backtest --strategy chart_breakout --start 2018-01-01 --split 2023-01-01

uv run apex daily                      # the evening job (exit 3 = data not out yet)
uv run apex daily --force --no-alert   # rerun today without Telegram
uv run apex telegram-test              # check the bot setup
uv run apex config strategy            # every setting with its default
uv run apex bench                      # timings
```

Add `-v` for debug logs. Every run is logged with its duration in
`data/logs/apex.log`.

### Reports (`data/reports/`)

| File | What |
|---|---|
| `scan_<date>.html` / `scan_latest.html` | top picks with charts, every strategy's list, forming watchlist |
| `scan_<date>.csv` | every signal and forming pattern with all numbers |
| `backtest_<date>.html` | portfolio vs index, equity curves, returns by year, per-pattern stats |
| `backtest_<date>_trades.csv` | every simulated trade |
| `patterns_<SYMBOL>.html` | `apex patterns` charts |

On the charts:
* candles, with volume underneath;
* purple = 50-day SMA;
* blue line and dots = the pattern's key swing points;
* orange dashed = its breakout line;
* red dashed = stop;
* green dashed = target or measured move.

---

## Chart viewer (`apex web`)

```bash
uv run apex web                  # opens http://127.0.0.1:8765/ in your browser; Ctrl+C to stop
uv run apex web --port 9000 --no-browser
```

A local web page for looking at one stock at a time:

* **Search** the stock pool by symbol or company name (press `/` to jump to
  the search box).
* **Candle size**: 1D, 1W or 1M. Weekly and monthly candles are built from
  the daily bars. 1h is shown but disabled: it needs intraday data, which
  isn't set up yet.
* **Time range**: 3M to All, or pick your own from/to dates.
* **On the chart**: candles, volume, and the 50- and 200-day averages.
  Every breakout in the range is marked. Green means the main strategy took
  it, and grey means the pattern was found but a filter failed. The labels
  are short codes: DB = double bottom, IHS = inverse head & shoulders, and
  so on.
* **Click a breakout** (on the chart or in the list) to draw its pattern
  (swing points, breakout line, stop and target) and see its details:
  * its score, if the strategy took it;
  * what the backtest trade did, with the exit marked on the chart;
  * if it was skipped, which filter failed and by how much.
* **Side panel**: how the stock looks today against every filter of the main
  strategy, key numbers (52-week range, averages, ATR, traded value,
  strength vs the Nifty 500, returns), patterns forming now, and the
  market's state.

### Drawing tools

The toolbar above the chart has free drawing tools, like TradingView's:

| Tool | Key | What it does |
|---|---|---|
| Trend | T | A line between two points. When selected it shows the % change and the number of bars. |
| Level | H | A horizontal line at a price, labelled on the price axis. |
| Box | R | A rectangle, e.g. around a base. Shows its top, bottom and height in %. |
| Fib | F | Fibonacci retracement: 0, 0.236, 0.382, 0.5, 0.618, 0.786, 1, plus 1.272 and 1.618. Draw from swing low to swing high to see pullback levels. |
| Long / Short | L / S | A position: entry, stop and target, with risk:reward, quantity, P&L at the target and at the stop (with Indian delivery charges), and what actually happened afterwards (target hit, stopped, or still open with its P&L). |
| Measure | M | Price change, % change, bars and calendar days between two points. |

* **Placing:** pick a tool, then click once (Level, Long, Short) or click
  twice / drag (the others). The **magnet** (G) snaps points to the
  nearest open, high, low or close.
* **Editing:** click a drawing to select it, drag its handles or its body,
  and type exact prices in the card at the top of the side panel.
  **Del** deletes it, **⌘Z / Ctrl+Z** undoes, **Esc** goes back to the cursor.
* **Positions:** a new one starts with the engine's defaults: stop
  2 × ATR away, target at 2R, quantity sized to risk 1% of your capital
  (capped at 20%), all from `config/backtest.yaml`. Type a quantity to
  override it.
* **Saving:** drawings are saved per stock in `data/drawings/<SYMBOL>.json`
  as you go. They're tied to dates and prices, so they stay in place on
  1D, 1W and 1M and across date ranges.

Patterns are always found on **daily** bars, the rules the backtest
tested, and then drawn on the weekly or monthly chart you're viewing. The
current view is saved in the address (e.g. `#s=TCS&tf=1W&r=3Y`), so you can
bookmark it.

How it's built:
* **Server:** `python/apex/web/server.py` is a small FastAPI app. It only
  listens on 127.0.0.1, so nothing outside your Mac can reach it.
* **Data:** `python/apex/web/service.py` loads the market once (about
  1.5 s), then each chart takes about 10 ms. When `apex update` writes new
  bars or you edit a YAML config, the next request reloads automatically.
* **Drawings:** `static/drawings.js` draws through Lightweight Charts'
  plugin API (a series primitive), so drawings move with the chart.
  `GET/PUT /api/drawings/<SYMBOL>` loads and saves them
  (`python/apex/web/drawings.py`).
* **Page:** `python/apex/web/static/` holds the HTML, CSS and JavaScript,
  using TradingView's free [Lightweight
  Charts](https://github.com/tradingview/lightweight-charts) v4.2.3
  (Apache-2.0). A copy is saved in `static/vendor/`, so the page works
  offline.

---

## Configuration

| File | What |
|---|---|
| `config/settings.yaml` | data sources, which strategies the scan runs, `main_strategy`, `top_k`, alerts |
| `config/patterns.yaml` | every pattern threshold, commented |
| `config/strategies/*.yaml` | one file per strategy; add a file to add a strategy |
| `config/backtest.yaml` | costs (STT, stamp, exchange, SEBI, GST, slippage), model portfolio, train/test split |

Any key left out uses the engine's default (`apex config <section>`). A
misspelled key is an error that names the file.

## Telegram alerts

1. In Telegram, message **@BotFather**, send `/newbot`, and copy the token.
2. Send any message to your new bot, then open
   `https://api.telegram.org/bot<TOKEN>/getUpdates` and copy `"chat":{"id":…}`.
3. Create `.env` in the project root (git-ignored):
   ```
   TELEGRAM_BOT_TOKEN=123456:ABC...
   TELEGRAM_CHAT_ID=123456789
   ```
4. `uv run apex telegram-test`

`apex daily` then sends the top 5 picks, the market status and the forming
watchlist.

## Scheduling

`scripts/com.apexengine.daily.plist` runs `scripts/apex-daily.sh` (→ `apex
daily`) at **19:15 and 21:15 on weekdays**, in the Mac's local time zone.
NSE usually publishes between 18:00 and 20:00:
* if the first run finds no data, it exits with code 3 and the second run
  tries again;
* once a day is done, later runs exit straight away.

launchd also runs a missed job when the Mac wakes from sleep.

```bash
cp scripts/com.apexengine.daily.plist ~/Library/LaunchAgents/
launchctl load ~/Library/LaunchAgents/com.apexengine.daily.plist
# remove: launchctl unload ~/Library/LaunchAgents/com.apexengine.daily.plist
```

## Tests

```bash
cargo test            # Rust: indicators vs known values, every pattern + a near-miss,
                      # no-look-ahead, trade exits, Indian charges, portfolio sizing
uv run pytest         # Python: offline (NSE, Yahoo and Telegram are faked)
```

---

## Honesty notes

* **Survivorship bias.** The universe is today's Nifty 500. Stocks that left
  the index, often after falling, are missing, so all backtest numbers are
  somewhat optimistic. Snapshots accumulate in `data/universe/` from now on.
* **Fills.** Entries are at the next open plus 0.1% slippage. If a bar
  touches both the stop and the target, the stop is assumed to come first.
  Lower-circuit days (where you can't sell) are not modelled.
* **Train vs test.** The rules were tuned on 2015–2021. Trust the 2022–2026
  column more.
* **The edge is modest.** Expect long losing streaks: with a 33% win rate,
  10 losses in a row will happen.

## Known data quirks (found on real data)

* **Yahoo sometimes adjusts for events NSE doesn't.** NATCOPHARM's Yahoo
  bars before 2026-10-01 were 0.82% below NSE's. The update detected this and
  rescaled the history to NSE's prices.
* **Yahoo's index volume uses different units from NSE's**, so index volume
  is stored as 0. Only the index close is used.
* **Symbol renames** are matched by ISIN (ICICIPRULI → ICICILIFE, 2026-10-23).

## Roadmap

1. ✅ Project structure + data layer
2. ✅ Rust indicators + Python bindings
3. ✅ Pivots, 15 chart patterns, candlesticks, with tests
4. ✅ Strategy layers, ranking, trade plans, reports, Telegram
5. ✅ Backtester with Indian costs, per-pattern stats, model portfolio
6. ✅ Daily job, launchd schedule (installed 2026-12-06), docs
7. *Proposed:* an ML "meta-label" model that learns which detected
   breakouts tend to work (from the backtest's trades) and re-ranks the
   picks. It would be judged on the test period only.
