"""`apex update`: add the latest trading days from NSE's bhavcopy.

For every day after the last stored bar (weekends too, for Muhurat sessions):
  1. Get that day's bhavcopy (from the cache, or a polite download).
     No file means a weekend, a holiday, or not published yet: skip the day.
  2. Keep series EQ/BE (configurable) and current Nifty 500 symbols.
  3. Compare NSE's previous close with our stored last close to spot
     corporate actions (see corporate_actions.py).
  4. Append the day's bars.
Then repair corporate actions, fetch history for symbols new to the index,
save, and extend the benchmark index.

If a download fails for real (not a 404), we stop at that day so no gap
is left in the data. The next run resumes from there.
"""

from __future__ import annotations

import logging
from dataclasses import dataclass, field
from datetime import date, timedelta

import pandas as pd

from apex import yahoo
from apex.bhavcopy import parse_bhavcopy
from apex.config import Settings
from apex.corporate_actions import (
    PriceMismatch,
    append_log,
    find_price_mismatches,
    log_record,
    pct_difference,
    scale_history,
)
from apex.dates import days_between, ist_midnight, today_ist
from apex.indices import parse_index_close
from apex.models import BAR_COLUMNS, Timeframe
from apex.nse import NseClient, NseDownloadError
from apex.store import BarStore, last_close_by_symbol, merge_bars, replace_history
from apex.universe import load_tracked_universe

log = logging.getLogger(__name__)

# If more than this share (and at least this many) of a day's stocks disagree
# with our stored closes, we've missed a trading session; it can't be that
# many corporate actions.
MISSED_SESSION_SHARE = 0.25
MISSED_SESSION_MIN_STOCKS = 20


@dataclass
class UpdateSummary:
    first_day: date
    last_day: date
    days_added: list[date] = field(default_factory=list)
    days_without_file: list[date] = field(default_factory=list)
    bars_added: int = 0
    corporate_actions: list[dict] = field(default_factory=list)
    new_symbols: list[str] = field(default_factory=list)
    index_bars_added: int = 0
    errors: list[str] = field(default_factory=list)


def run_update(
    settings: Settings,
    start: date | None = None,
    refresh_universe: bool = True,
    today: date | None = None,
    nse: NseClient | None = None,
    fetch_history: yahoo.HistoryFetcher = yahoo.fetch_daily_history,
) -> UpdateSummary:
    """Bring data/bars/daily.parquet up to date.

    `start` re-processes everything from that date up to today. Bars for the
    same (symbol, day) are overwritten, never duplicated. There's deliberately
    no "stop at" date: corporate-action repairs must replay up to the latest
    day, or a stock's history could be left on a mix of old and new price
    scales. `today` exists for tests.
    """
    nse = nse or NseClient(settings.nse, settings.raw_dir)
    tracked = load_tracked_universe(settings, refresh=refresh_universe)
    universe = dict(zip(tracked["symbol"], tracked["isin"]))  # {symbol: ISIN}

    store = BarStore(settings.bars_file(Timeframe.DAILY))
    bars = store.load()
    if bars.empty:
        raise RuntimeError("No stored bars yet. Run `apex backfill` first.")

    first_day = start or bars["ts"].max().date() + timedelta(days=1)
    last_day = today or today_ist()
    summary = UpdateSummary(first_day, last_day)
    if first_day > last_day:
        log.info("Already up to date (last bar: %s)", bars["ts"].max().date())
        return summary

    day_frames, mismatches = collect_days(nse, settings, universe, bars, first_day, last_day, summary)

    if day_frames:
        new_bars = pd.concat(day_frames, ignore_index=True)
        known_symbols = set(bars["symbol"])
        bars = merge_bars(bars, new_bars)
        summary.bars_added = len(new_bars)

        for mismatch in mismatches:
            bars, record = repair_corporate_action(bars, mismatch, settings, fetch_history)
            summary.corporate_actions.append(record)

        summary.new_symbols = sorted(set(new_bars["symbol"]) - known_symbols)
        for symbol in summary.new_symbols:
            first_bar = new_bars.loc[new_bars["symbol"] == symbol, "ts"].min()
            bars = add_history_for_new_symbol(bars, symbol, first_bar, settings, fetch_history)

        store.save(bars)
        append_log(settings.logs_dir / "corporate_actions.csv", summary.corporate_actions)

    summary.index_bars_added = update_benchmark(settings, nse, bars, summary)
    return summary


def collect_days(nse, settings, universe, bars, first_day, last_day, summary):
    """Read each day's bhavcopy. Returns (list of daily bar tables, mismatches)."""
    # Last close of every symbol *before* the first day we process.
    last_close = last_close_by_symbol(bars, before=ist_midnight(first_day))
    tolerance = settings.corporate_actions.tolerance_pct
    day_frames: list[pd.DataFrame] = []
    mismatches: list[PriceMismatch] = []

    for day in days_between(first_day, last_day):
        try:
            content = nse.bhavcopy(day)
        except NseDownloadError as exc:
            summary.errors.append(str(exc))
            log.error("%s. Stopping here so no day is skipped; the next run resumes from %s.", exc, day)
            break
        if content is None:
            summary.days_without_file.append(day)
            log.info("%s: no bhavcopy (weekend/holiday, or not published yet)", day)
            continue

        day_bars = parse_bhavcopy(content, settings.nse.series, universe)
        found = find_price_mismatches(day_bars, last_close, tolerance)
        if len(found) >= MISSED_SESSION_MIN_STOCKS and len(found) > MISSED_SESSION_SHARE * len(day_bars):
            message = (
                f"{day}: {len(found)}/{len(day_bars)} stocks' previous close differs from our last close, "
                "so a trading session is probably missing from the data"
            )
            summary.errors.append(message)
            log.error("%s. Stopping here; nothing from %s on is stored.", message, day)
            break
        mismatches.extend(found)
        last_close.update(zip(day_bars["symbol"], day_bars["close"]))
        day_frames.append(day_bars[BAR_COLUMNS])
        summary.days_added.append(day)

        missing = sorted(set(universe) - set(day_bars["symbol"]))
        log.info(
            "%s: %d/%d universe symbols, %d price mismatch(es)%s",
            day, len(day_bars), len(universe), len(found),
            f"; not traded in {list(settings.nse.series)}: {missing}" if missing else "",
        )
        renamed = day_bars[day_bars["nse_symbol"] != day_bars["symbol"]]
        for row in renamed.itertuples(index=False):
            log.info("%s: %s traded under its old symbol %s (matched by ISIN)", day, row.symbol, row.nse_symbol)
    return day_frames, mismatches


def repair_corporate_action(bars: pd.DataFrame, mismatch: PriceMismatch, settings: Settings, fetch_history):
    """Fix one symbol's history after a price mismatch. Returns (bars, log record)."""
    symbol = mismatch.symbol
    cutoff = ist_midnight(mismatch.trade_date)
    log.warning(
        "%s %s: NSE previous close %.2f vs stored %.2f (ratio %.4f): price scales differ "
        "(corporate action, or Yahoo adjusted for something NSE didn't)",
        symbol, mismatch.trade_date, mismatch.nse_prev_close, mismatch.stored_close, mismatch.ratio,
    )

    # Preferred fix: Yahoo's re-adjusted history, if it agrees with NSE.
    history, _ = fetch_history(
        {symbol: yahoo.yahoo_ticker(symbol)}, settings.backfill.start_date, mismatch.trade_date, settings.backfill
    )
    if not history.empty:
        yahoo_close = history.sort_values("ts")["close"].iloc[-1]
        if pct_difference(yahoo_close, mismatch.nse_prev_close) <= settings.corporate_actions.tolerance_pct:
            log.info("%s: replaced history with %d re-adjusted Yahoo bars", symbol, len(history))
            return replace_history(bars, symbol, history, before=cutoff), log_record(
                mismatch, "refetched_yahoo", f"{len(history)} bars"
            )
        note = f"Yahoo last close {yahoo_close:.2f} doesn't match NSE yet"
    else:
        note = "Yahoo returned no data"

    # If the symbol simply has missing days (no bar on the previous trading
    # day), the mismatch is normal price movement, not a corporate action.
    # Scaling would corrupt the history, so leave it and log it.
    before_cutoff = bars[bars["ts"] < cutoff]
    symbol_last = before_cutoff.loc[before_cutoff["symbol"] == symbol, "ts"].max()
    if symbol_last < before_cutoff["ts"].max():
        log.warning("%s: has a gap before %s and Yahoo couldn't fill it (%s)", symbol, mismatch.trade_date, note)
        return bars, log_record(mismatch, "gap_unresolved", note)

    # Fallback: put our stored history on NSE's new price scale ourselves.
    log.warning("%s: %s; scaling stored history by %.6f", symbol, note, mismatch.ratio)
    return scale_history(bars, symbol, cutoff, mismatch.ratio), log_record(
        mismatch, "self_adjusted", f"{note}; scaled by {mismatch.ratio:.6f}"
    )


def add_history_for_new_symbol(bars, symbol, first_bar: pd.Timestamp, settings: Settings, fetch_history):
    """A symbol just joined the index: fetch its history up to its first bhavcopy bar."""
    history, _ = fetch_history(
        {symbol: yahoo.yahoo_ticker(symbol)}, settings.backfill.start_date, first_bar.date(), settings.backfill
    )
    if history.empty:
        log.warning("New symbol %s: Yahoo returned no history", symbol)
        return bars
    log.info("New symbol %s: added %d bars of history", symbol, len(history))
    return replace_history(bars, symbol, history, before=first_bar)


def update_benchmark(settings: Settings, nse: NseClient, stock_bars: pd.DataFrame, summary: UpdateSummary) -> int:
    """Extend the benchmark index to every trading day that the stock data has.

    The stock data's own dates serve as the trading calendar, so a day missed
    earlier (e.g. a failed download) is picked up again on the next run.
    """
    store = BarStore(settings.index_bars_file(Timeframe.DAILY))
    index_bars = store.load()
    symbol = settings.universe.benchmark_symbol
    have = index_bars[index_bars["symbol"] == symbol]
    if have.empty:
        log.warning("No benchmark history yet. Run `apex backfill` to download it.")
        return 0

    trading_days = sorted({ts.date() for ts in stock_bars["ts"].unique() if ts > have["ts"].max()})
    frames = []
    for day in trading_days:
        try:
            content = nse.index_close(day)
        except NseDownloadError as exc:
            summary.errors.append(str(exc))
            log.error("%s. The benchmark resumes from %s next run.", exc, day)
            break
        if content is None:
            log.warning("%s: no index close file from NSE", day)
            continue
        day_bar = parse_index_close(content, settings.universe.benchmark_nse_name, symbol)
        if day_bar.empty:
            log.warning("%s: '%s' not in NSE's index close file", day, settings.universe.benchmark_nse_name)
            continue
        frames.append(day_bar)

    if frames:
        store.save(merge_bars(index_bars, *frames))
        log.info("Benchmark %s: added %d bars", symbol, len(frames))
    return len(frames)
