"""Detect and repair splits, bonuses and other price-changing corporate actions.

Why this is needed: Yahoo history is split-adjusted, but bhavcopy prices are
raw. When a stock goes ex-split or ex-bonus, NSE prints an *adjusted*
previous close (PrvsClsgPric) in that day's bhavcopy. If that number no
longer matches our stored last close, our stored history is on the old price
scale and must be re-adjusted.

Repair, in order of preference:
  1. Re-fetch the symbol's history from Yahoo (it applies the adjustment for
     us) and check its last close now matches NSE's previous close.
  2. If Yahoo hasn't caught up yet (it can lag a day or two), scale our own
     stored history by ratio = NSE previous close / our stored close.
Every event goes into data/logs/corporate_actions.csv.
"""

from __future__ import annotations

from dataclasses import dataclass
from datetime import date, datetime
from pathlib import Path

import pandas as pd

from apex.models import PRICE_COLUMNS


@dataclass(frozen=True)
class PriceMismatch:
    """NSE's previous close for `trade_date` disagrees with our stored last close."""

    symbol: str
    trade_date: date
    stored_close: float
    nse_prev_close: float

    @property
    def ratio(self) -> float:
        """Factor that converts our old prices to the new scale.
        A 1:1 bonus gives 0.5; a 1:10 split gives 0.1."""
        return self.nse_prev_close / self.stored_close


def pct_difference(a: float, b: float) -> float:
    """How far a is from b, in percent of b."""
    return abs(a / b - 1.0) * 100.0


def find_price_mismatches(day_bars: pd.DataFrame, last_close: dict[str, float], tolerance_pct: float) -> list[PriceMismatch]:
    """Compare each bar's `prev_close` (from NSE) with our stored last close.

    `day_bars` is one day of bhavcopy bars (it must have a `prev_close`
    column). Symbols we have no history for are skipped; they're new and
    handled separately.
    """
    mismatches = []
    for row in day_bars.itertuples(index=False):
        stored = last_close.get(row.symbol)
        if stored is None or pd.isna(row.prev_close) or row.prev_close <= 0 or stored <= 0:
            continue
        if pct_difference(row.prev_close, stored) > tolerance_pct:
            mismatches.append(
                PriceMismatch(
                    symbol=row.symbol,
                    trade_date=row.ts.date(),
                    stored_close=float(stored),
                    nse_prev_close=float(row.prev_close),
                )
            )
    return mismatches


def scale_history(bars: pd.DataFrame, symbol: str, before: pd.Timestamp, factor: float) -> pd.DataFrame:
    """Multiply prices (and divide volume) of `symbol`'s bars earlier than `before`.

    Example: a 1:1 bonus doubles the share count, so old prices x 0.5 and
    old volumes x 2 put the history on the new scale.
    """
    out = bars.copy()
    rows = (out["symbol"] == symbol) & (out["ts"] < before)
    out.loc[rows, PRICE_COLUMNS] = (out.loc[rows, PRICE_COLUMNS] * factor).round(4)
    out.loc[rows, "volume"] = (out.loc[rows, "volume"] / factor).round().astype("int64")
    return out


LOG_COLUMNS = ["logged_at", "symbol", "trade_date", "stored_close", "nse_prev_close", "ratio", "action", "note"]


def log_record(mismatch: PriceMismatch, action: str, note: str = "") -> dict:
    return {
        "logged_at": datetime.now().isoformat(timespec="seconds"),
        "symbol": mismatch.symbol,
        "trade_date": mismatch.trade_date.isoformat(),
        "stored_close": mismatch.stored_close,
        "nse_prev_close": mismatch.nse_prev_close,
        "ratio": round(mismatch.ratio, 6),
        "action": action,
        "note": note,
    }


def append_log(path: Path, records: list[dict]) -> None:
    """Append records to the corporate-actions CSV (creating it with a header)."""
    if not records:
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    pd.DataFrame(records, columns=LOG_COLUMNS).to_csv(path, mode="a", header=not path.exists(), index=False)
