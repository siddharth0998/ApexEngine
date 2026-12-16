"""Parquet storage for bar tables.

Each timeframe has one Parquet file holding every symbol. A daily file for
the Nifty 500 is ~1.5M rows (~30 MB), small enough to load whole and to
rewrite whole on every update. Writes go to a temporary file first and are
then renamed into place, so a crash mid-write never leaves a broken file.
"""

from __future__ import annotations

import os
from pathlib import Path

import pandas as pd

from apex.models import BAR_COLUMNS, empty_bars, normalize_bars


class BarStore:
    """One Parquet file of bars, e.g. data/bars/daily.parquet."""

    def __init__(self, path: Path):
        self.path = path

    def load(self) -> pd.DataFrame:
        """All stored bars sorted by (symbol, ts). Empty table if no file yet."""
        if not self.path.exists():
            return empty_bars()
        return normalize_bars(pd.read_parquet(self.path))

    def save(self, bars: pd.DataFrame) -> None:
        bars = sort_and_dedupe(normalize_bars(bars))
        self.path.parent.mkdir(parents=True, exist_ok=True)
        temporary = self.path.with_name(self.path.name + ".tmp")
        bars[BAR_COLUMNS].to_parquet(temporary, index=False, compression="zstd")
        os.replace(temporary, self.path)  # atomic rename on the same disk


def sort_and_dedupe(bars: pd.DataFrame) -> pd.DataFrame:
    """Sort by (symbol, ts). If a (symbol, ts) pair repeats, keep the LAST row."""
    bars = bars.drop_duplicates(subset=["symbol", "ts"], keep="last")
    return bars.sort_values(["symbol", "ts"], kind="stable").reset_index(drop=True)


def merge_bars(*tables: pd.DataFrame) -> pd.DataFrame:
    """Combine bar tables. Later tables win when the same (symbol, ts) appears twice."""
    non_empty = [normalize_bars(t) for t in tables if not t.empty]
    if not non_empty:
        return empty_bars()
    return sort_and_dedupe(pd.concat(non_empty, ignore_index=True))


def replace_history(
    bars: pd.DataFrame,
    symbol: str,
    history: pd.DataFrame,
    before: pd.Timestamp | None = None,
) -> pd.DataFrame:
    """Swap the stored bars of `symbol` for `history`.

    With `before`, only bars earlier than that time are swapped; stored bars
    from `before` onwards are kept as they are.
    """
    is_symbol = bars["symbol"] == symbol
    if before is None:
        to_drop = is_symbol
    else:
        to_drop = is_symbol & (bars["ts"] < before)
        history = history[history["ts"] < before]
    history = history[history["symbol"] == symbol]
    return merge_bars(bars[~to_drop], history)


def last_close_by_symbol(bars: pd.DataFrame, before: pd.Timestamp | None = None) -> dict[str, float]:
    """{symbol: close of its most recent bar}, only looking at bars earlier than `before`."""
    if before is not None:
        bars = bars[bars["ts"] < before]
    latest = bars.sort_values("ts", kind="stable").groupby("symbol").tail(1)
    return dict(zip(latest["symbol"], latest["close"]))


def data_problems(bars: pd.DataFrame) -> dict[str, int]:
    """Count suspicious rows. Yahoo data sometimes has small glitches, so this
    reports rather than rejects."""
    prices = bars[["open", "high", "low", "close"]]
    return {
        "missing_prices": int(prices.isna().any(axis=1).sum()),
        "non_positive_prices": int((prices <= 0).any(axis=1).sum()),
        "high_below_open_or_close": int((bars["high"] < bars[["open", "close"]].max(axis=1) - 1e-6).sum()),
        "low_above_open_or_close": int((bars["low"] > bars[["open", "close"]].min(axis=1) + 1e-6).sum()),
        "duplicate_bars": int(bars.duplicated(subset=["symbol", "ts"]).sum()),
    }
