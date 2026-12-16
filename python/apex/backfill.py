"""`apex backfill`: download years of split-adjusted daily history from Yahoo.

Run once to set up, and again whenever you want a clean re-download.
For each symbol fetched, its stored history is replaced completely.
"""

from __future__ import annotations

import logging
from dataclasses import dataclass, field
from datetime import date

from apex import yahoo
from apex.config import Settings
from apex.dates import today_ist
from apex.models import Timeframe
from apex.store import BarStore, merge_bars
from apex.universe import load_tracked_universe

log = logging.getLogger(__name__)


@dataclass
class BackfillSummary:
    start: date
    end: date
    requested: int
    saved: int
    rows: int
    failed: list[str] = field(default_factory=list)
    index_rows: int = 0


def run_backfill(
    settings: Settings,
    symbols: list[str] | None = None,
    start: date | None = None,
    end: date | None = None,
    include_index: bool = True,
    refresh_universe: bool = True,
    fetch_history: yahoo.HistoryFetcher = yahoo.fetch_daily_history,
) -> BackfillSummary:
    start = start or settings.backfill.start_date
    # Yahoo's `end` is exclusive, so by default we stop at yesterday. Today's
    # bar (possibly still forming) comes from the bhavcopy via `apex update`.
    end = end or today_ist()
    if symbols is None:
        symbols = list(load_tracked_universe(settings, refresh=refresh_universe)["symbol"])

    log.info("Backfilling %d symbols from %s to %s (exclusive)", len(symbols), start, end)
    history, failed = fetch_history({s: yahoo.yahoo_ticker(s) for s in symbols}, start, end, settings.backfill)

    store = BarStore(settings.bars_file(Timeframe.DAILY))
    bars = store.load()
    fetched = set(history["symbol"])
    bars = merge_bars(bars[~bars["symbol"].isin(fetched)], history)
    store.save(bars)
    log.info("Saved %d bars for %d symbols to %s", len(history), len(fetched), store.path)

    summary = BackfillSummary(start, end, len(symbols), len(fetched), len(history), failed)

    if include_index:
        summary.index_rows = backfill_benchmark(settings, start, end, fetch_history)
    return summary


def backfill_benchmark(settings: Settings, start: date, end: date, fetch_history: yahoo.HistoryFetcher) -> int:
    """Benchmark index history (Nifty 500) for relative strength."""
    name, ticker = settings.universe.benchmark_symbol, settings.universe.benchmark_yahoo
    history, failed = fetch_history({name: ticker}, start, end, settings.backfill)
    if failed:
        log.error("Could not download benchmark %s (%s)", name, ticker)
        return 0
    history = history.assign(volume=0)  # see apex/indices.py: index volume isn't comparable across sources
    store = BarStore(settings.index_bars_file(Timeframe.DAILY))
    bars = store.load()
    store.save(merge_bars(bars[bars["symbol"] != name], history))
    log.info("Saved %d benchmark bars for %s", len(history), name)
    return len(history)
