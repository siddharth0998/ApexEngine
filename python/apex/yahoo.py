"""Historical daily bars from Yahoo Finance (via the yfinance library).

Used for the one-off backfill and to re-fetch a symbol's history after a
corporate action. NSE stocks are `SYMBOL.NS` on Yahoo.

We request `auto_adjust=False`, so Open/High/Low/Close are adjusted for
splits and bonuses but NOT for dividends. That matches NSE's own previous
close in the bhavcopy, which is what the corporate-action check compares
against.
"""

from __future__ import annotations

import logging
import time
import warnings
from collections.abc import Callable
from datetime import date
from pathlib import Path

import pandas as pd
import yfinance as yf

from apex.config import BackfillSettings
from apex.models import PRICE_COLUMNS, empty_bars, normalize_bars, to_daily_ts

log = logging.getLogger(__name__)

SOURCE = "yahoo"

# The signature every history fetcher follows (tests pass in a fake one):
#   fetch(symbols={our_symbol: yahoo_ticker}, start, end, settings) -> (bars, failed_symbols)
HistoryFetcher = Callable[[dict[str, str], date, date, BackfillSettings], tuple[pd.DataFrame, list[str]]]


def yahoo_ticker(symbol: str) -> str:
    """NSE symbol -> Yahoo ticker, e.g. "RELIANCE" -> "RELIANCE.NS"."""
    return symbol if symbol.startswith("^") else f"{symbol}.NS"


def configure_yfinance(cache_dir: Path) -> None:
    """Keep yfinance's small timezone cache inside our data folder, and hide
    its internal pandas deprecation warnings."""
    cache_dir.mkdir(parents=True, exist_ok=True)
    yf.set_tz_cache_location(str(cache_dir / "yfinance"))
    warnings.filterwarnings("ignore", module=r"yfinance(\..*)?")


def fetch_daily_history(
    symbols: dict[str, str],
    start: date,
    end: date,
    settings: BackfillSettings,
    sleep=time.sleep,
) -> tuple[pd.DataFrame, list[str]]:
    """Daily bars from `start` up to (not including) `end`.

    `symbols` maps our symbol name to its Yahoo ticker, e.g.
    {"RELIANCE": "RELIANCE.NS", "NIFTY500": "^CRSLDX"}.

    Downloads in batches. Each symbol that comes back empty is then retried
    on its own, with a growing pause between attempts. Returns
    (bars for every symbol that worked, list of symbols that still failed).
    """
    frames: list[pd.DataFrame] = []
    failed: list[str] = []
    items = list(symbols.items())
    batches = [dict(items[i : i + settings.batch_size]) for i in range(0, len(items), settings.batch_size)]

    for number, batch in enumerate(batches, start=1):
        if number > 1:
            sleep(settings.pause_between_batches_seconds)
        got = _download(batch, start, end)
        frames.extend(got.values())
        failed.extend(symbol for symbol in batch if symbol not in got)
        log.info("Yahoo batch %d/%d: %d/%d symbols OK", number, len(batches), len(got), len(batch))

    still_failed = []
    for symbol in failed:
        bars = _retry_one(symbol, symbols[symbol], start, end, settings, sleep)
        if bars is None:
            still_failed.append(symbol)
        else:
            frames.append(bars)

    if still_failed:
        log.warning("Yahoo returned no data for %d symbols: %s", len(still_failed), still_failed)
    history = pd.concat(frames, ignore_index=True) if frames else empty_bars()
    return history, still_failed


def _retry_one(symbol, ticker, start, end, settings: BackfillSettings, sleep) -> pd.DataFrame | None:
    wait = settings.retry_backoff_seconds
    for attempt in range(1, settings.max_retries + 1):
        sleep(wait)
        got = _download({symbol: ticker}, start, end)
        if symbol in got:
            log.info("Retry %d worked for %s", attempt, symbol)
            return got[symbol]
        log.debug("Retry %d/%d failed for %s", attempt, settings.max_retries, symbol)
        wait *= 2
    return None


def _download(batch: dict[str, str], start: date, end: date) -> dict[str, pd.DataFrame]:
    """One yfinance call for a batch. Returns {symbol: bars} for symbols with data."""
    try:
        raw = yf.download(
            list(batch.values()),
            start=start.isoformat(),
            end=end.isoformat(),
            auto_adjust=False,      # split-adjusted, not dividend-adjusted (see module docstring)
            actions=False,
            group_by="ticker",      # columns: (ticker, field)
            multi_level_index=True,
            threads=False,          # threaded mode trips over yfinance's own sqlite cache
            progress=False,
        )
    except Exception as exc:  # yfinance raises many kinds of errors; treat all as "batch failed"
        log.warning("Yahoo request failed: %s", exc)
        return {}

    result = {}
    for symbol, ticker in batch.items():
        bars = _to_bars(raw, symbol, ticker)
        if bars is not None:
            result[symbol] = bars
    return result


def _to_bars(raw: pd.DataFrame, symbol: str, ticker: str) -> pd.DataFrame | None:
    """Pull one ticker's columns out of a yfinance result and convert to bars."""
    if raw is None or raw.empty or ticker not in raw.columns.get_level_values(0):
        return None
    one = raw[ticker].dropna(subset=["Open", "High", "Low", "Close"])
    if one.empty:
        return None

    bars = pd.DataFrame(
        {
            "symbol": symbol,
            "ts": to_daily_ts(one.index),
            "open": one["Open"].to_numpy(),
            "high": one["High"].to_numpy(),
            "low": one["Low"].to_numpy(),
            "close": one["Close"].to_numpy(),
            "volume": one["Volume"].fillna(0).to_numpy(),
            "source": SOURCE,
        }
    )
    # Yahoo returns float32-ish noise like 1335.0000488; 4 decimals is plenty
    # (split-adjusted prices can legitimately need more than 2).
    bars[PRICE_COLUMNS] = bars[PRICE_COLUMNS].round(4)
    return normalize_bars(bars)
