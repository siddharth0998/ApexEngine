"""Parse NSE's daily all-indices closing values file (ind_close_all_DDMMYYYY.csv).

We use it to extend the benchmark (Nifty 500 index) every day. The bhavcopy
only covers individual securities, not indices.

Index volume is stored as 0: NSE and Yahoo report it in different units
(~2.7 billion vs ~25 million on the same day), and nothing uses it.
"""

from __future__ import annotations

import io

import pandas as pd

from apex.models import empty_bars, normalize_bars, to_daily_ts

REQUIRED_COLUMNS = [
    "Index Name",
    "Index Date",           # DD-MM-YYYY
    "Open Index Value",
    "High Index Value",
    "Low Index Value",
    "Closing Index Value",
    "Volume",
]

SOURCE = "nse_index_close"


class IndexFileFormatError(ValueError):
    """The file doesn't look like the index close CSV we expect."""


def parse_index_close(content: bytes, index_name: str, symbol: str) -> pd.DataFrame:
    """Return a one-row bar table for `index_name` (empty if it isn't listed)."""
    table = pd.read_csv(io.BytesIO(content), dtype=str)
    table.columns = [column.strip() for column in table.columns]
    missing = [column for column in REQUIRED_COLUMNS if column not in table.columns]
    if missing:
        raise IndexFileFormatError(f"Index close file is missing columns {missing}")

    rows = table[table["Index Name"].str.strip().str.lower() == index_name.strip().lower()]
    if rows.empty:
        return empty_bars()
    row = rows.iloc[0]

    close = _to_number(row["Closing Index Value"])
    if close is None:
        return empty_bars()
    # Some indices print "-" for open/high/low. Fall back to the close then.
    open_ = _to_number(row["Open Index Value"]) or close
    high = _to_number(row["High Index Value"]) or close
    low = _to_number(row["Low Index Value"]) or close

    return normalize_bars(
        pd.DataFrame(
            {
                "symbol": [symbol],
                "ts": to_daily_ts([pd.to_datetime(row["Index Date"].strip(), format="%d-%m-%Y")]),
                "open": [open_],
                "high": [max(high, open_, close)],
                "low": [min(low, open_, close)],
                "close": [close],
                "volume": [0],
                "source": [SOURCE],
            }
        )
    )


def _to_number(text) -> float | None:
    """'21895.9' -> 21895.9; '-', '' or NaN -> None."""
    try:
        value = float(str(text).replace(",", "").strip())
    except ValueError:
        return None
    return None if pd.isna(value) else value
