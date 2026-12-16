"""Bridge between the pandas bar tables and the Rust engine.

The engine wants plain numpy columns: every symbol's bars back to back,
sorted by (symbol, time), plus `offsets` saying where each symbol starts.
`MarketData` keeps that sorted table next to the Rust `Market` object, so
reports can look up the exact bars a signal's bar numbers refer to.
"""

from __future__ import annotations

import logging
from dataclasses import dataclass

import numpy as np
import pandas as pd

from apex import _engine
from apex.config import Settings
from apex.models import IST, Timeframe
from apex.store import BarStore

log = logging.getLogger(__name__)

PRICE_COLUMNS = ["open", "high", "low", "close"]


def to_epoch_ms(ts: pd.Series) -> np.ndarray:
    """Timezone-aware timestamps -> int64 milliseconds since 1970 (UTC)."""
    return ts.astype("datetime64[ms, Asia/Kolkata]").astype("int64").to_numpy()


def from_epoch_ms(ms: int) -> pd.Timestamp:
    return pd.Timestamp(ms, unit="ms", tz="UTC").tz_convert(IST)


def valid_rows(bars: pd.DataFrame) -> pd.Series:
    """Rows the engine accepts: positive finite prices, high/low bracketing open/close."""
    prices = bars[PRICE_COLUMNS]
    return (
        np.isfinite(prices).all(axis=1)
        & (prices > 0).all(axis=1)
        & (bars["high"] >= prices[["open", "close"]].max(axis=1))
        & (bars["low"] <= prices[["open", "close"]].min(axis=1))
        & (bars["volume"] >= 0)
    )


@dataclass
class MarketData:
    market: _engine.Market
    bars: pd.DataFrame  # sorted by (symbol, ts), index 0..n-1
    starts: dict[str, int]  # first row of each symbol in `bars`
    lengths: dict[str, int]  # number of bars of each symbol
    index_bars: pd.DataFrame
    timeframe: Timeframe

    @property
    def last_ts(self) -> pd.Timestamp:
        return self.bars["ts"].max()

    def symbol_bars(self, symbol: str) -> pd.DataFrame:
        """One symbol's bars; row i is the engine's bar number i."""
        start = self.starts[symbol]
        return self.bars.iloc[start : start + self.lengths[symbol]].reset_index(drop=True)

    def trading_days(self) -> pd.DatetimeIndex:
        return pd.DatetimeIndex(np.sort(self.bars["ts"].unique()))


def build_market(bars: pd.DataFrame, index_bars: pd.DataFrame, timeframe: Timeframe = Timeframe.DAILY) -> MarketData:
    """Copy bar tables into a Rust `Market` (drops rows the engine would reject)."""
    ok = valid_rows(bars)
    if not ok.all():
        bad = bars.loc[~ok, "symbol"].value_counts()
        log.warning("Skipping %d invalid bars (e.g. %s)", (~ok).sum(), dict(bad.head(5)))
    bars = bars[ok].sort_values(["symbol", "ts"], kind="stable").reset_index(drop=True)
    index_bars = index_bars.sort_values("ts").reset_index(drop=True)

    counts = bars.groupby("symbol", sort=False).size()
    offsets = np.concatenate([[0], np.cumsum(counts.to_numpy())]).astype(np.int64)
    market = _engine.Market(
        list(counts.index),
        offsets,
        to_epoch_ms(bars["ts"]),
        *(bars[c].to_numpy(dtype=np.float64) for c in [*PRICE_COLUMNS, "volume"]),
        to_epoch_ms(index_bars["ts"]) if len(index_bars) else np.empty(0, dtype=np.int64),
        index_bars["close"].to_numpy(dtype=np.float64),
        timeframe=timeframe.value,
    )
    return MarketData(
        market=market,
        bars=bars,
        starts=dict(zip(counts.index, offsets[:-1].tolist())),
        lengths=dict(zip(counts.index, counts.tolist())),
        index_bars=index_bars,
        timeframe=timeframe,
    )


def load_market(settings: Settings, timeframe: Timeframe = Timeframe.DAILY, until: pd.Timestamp | None = None) -> MarketData:
    """Stored bars -> MarketData. `until` drops bars after that time (for replays/tests)."""
    bars = BarStore(settings.bars_file(timeframe)).load()
    index_bars = BarStore(settings.index_bars_file(timeframe)).load()
    if bars.empty:
        raise RuntimeError(f"No bars in {settings.bars_file(timeframe)}: run `apex backfill` first")
    if until is not None:
        bars = bars[bars["ts"] <= until]
        index_bars = index_bars[index_bars["ts"] <= until]
    if index_bars.empty:
        log.warning("No benchmark bars: relative strength is neutral and index filters will block every signal")
    return build_market(bars, index_bars, timeframe)
