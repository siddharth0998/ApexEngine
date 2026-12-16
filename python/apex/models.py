"""The bar data model on the Python side.

A table of bars always has the columns in BAR_COLUMNS:

    symbol  str        NSE symbol, e.g. "RELIANCE"
    ts      timestamp  bar START time, timezone Asia/Kolkata, millisecond precision.
                       Daily bars are stamped 00:00 IST on their trading date.
    open/high/low/close  float64
    volume  int64      shares traded
    source  str        where the bar came from: "yahoo", "nse_bhavcopy", ...

The timeframe isn't a column: each timeframe has its own file
(data/bars/daily.parquet, later data/bars/5m.parquet, ...).
"""

from __future__ import annotations

from enum import StrEnum

import pandas as pd

IST = "Asia/Kolkata"

BAR_COLUMNS = ["symbol", "ts", "open", "high", "low", "close", "volume", "source"]
PRICE_COLUMNS = ["open", "high", "low", "close"]


class Timeframe(StrEnum):
    """Mirror of the Rust `Timeframe` enum in crates/apex-core/src/bar.rs.

    The values must match `Timeframe::as_str()` on the Rust side.
    """

    MIN1 = "1m"
    MIN5 = "5m"
    MIN15 = "15m"
    DAILY = "daily"


def normalize_bars(df: pd.DataFrame) -> pd.DataFrame:
    """Return a copy holding exactly BAR_COLUMNS, in order, with standard dtypes.

    Row order is preserved. Naive timestamps are taken to be IST.
    """
    out = df[BAR_COLUMNS].copy()
    out["symbol"] = out["symbol"].astype(str)

    ts = pd.to_datetime(out["ts"])
    if ts.dt.tz is None:
        ts = ts.dt.tz_localize(IST)
    out["ts"] = ts.dt.tz_convert(IST).dt.as_unit("ms")

    for column in PRICE_COLUMNS:
        out[column] = out[column].astype("float64")
    out["volume"] = out["volume"].fillna(0).round().astype("int64")
    out["source"] = out["source"].astype(str)
    return out.reset_index(drop=True)


def empty_bars() -> pd.DataFrame:
    """A bar table with zero rows but the right columns and dtypes."""
    return normalize_bars(pd.DataFrame({column: [] for column in BAR_COLUMNS}))


def to_daily_ts(dates) -> pd.DatetimeIndex:
    """Turn trading dates into daily-bar timestamps (00:00 IST of that date).

    Accepts anything pandas can read as dates: strings, `date`s, a naive or
    timezone-aware DatetimeIndex.
    """
    index = pd.DatetimeIndex(pd.to_datetime(dates))
    if index.tz is not None:
        # Convert to IST wall-clock time first, then drop the timezone so
        # normalize() below snaps to IST midnight (not UTC midnight).
        index = index.tz_convert(IST).tz_localize(None)
    return index.normalize().tz_localize(IST).as_unit("ms")
