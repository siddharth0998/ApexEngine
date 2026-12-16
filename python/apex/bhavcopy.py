"""Parse NSE's UDiFF "CM" (cash market) bhavcopy: one zip per trading day,
one CSV row per traded instrument.

Prices in the bhavcopy are the real traded prices of that day. They are NOT
adjusted for later splits or bonuses (corporate_actions.py handles that).
"""

from __future__ import annotations

import io
import zipfile
from collections.abc import Iterable, Mapping

import pandas as pd

from apex.models import normalize_bars, to_daily_ts

# Columns we rely on. Verified against a real file on 2026-10-30.
REQUIRED_COLUMNS = [
    "TradDt",        # trade date, YYYY-MM-DD
    "ISIN",          # stays the same when a company changes its symbol
    "TckrSymb",      # NSE symbol, e.g. RELIANCE
    "SctySrs",       # series: EQ, BE, SM, ...
    "OpnPric",
    "HghPric",
    "LwPric",
    "ClsPric",       # official closing price
    "PrvsClsgPric",  # previous close, ADJUSTED by NSE on corporate-action ex-dates
    "TtlTradgVol",   # total traded quantity (shares)
]

SOURCE = "nse_bhavcopy"


class BhavcopyFormatError(ValueError):
    """The file doesn't look like the bhavcopy we expect (NSE changed it?)."""


def read_bhavcopy(content: bytes) -> pd.DataFrame:
    """Unzip a bhavcopy and return its CSV as a raw table (all rows, all columns)."""
    with zipfile.ZipFile(io.BytesIO(content)) as archive:
        csv_names = [name for name in archive.namelist() if name.lower().endswith(".csv")]
        if len(csv_names) != 1:
            raise BhavcopyFormatError(f"Expected one CSV inside the zip, found {csv_names}")
        with archive.open(csv_names[0]) as csv_file:
            table = pd.read_csv(csv_file, dtype={"TckrSymb": str, "SctySrs": str, "TradDt": str})

    missing = [column for column in REQUIRED_COLUMNS if column not in table.columns]
    if missing:
        raise BhavcopyFormatError(
            f"Bhavcopy is missing columns {missing}. NSE may have changed the format. "
            f"Columns found: {list(table.columns)}"
        )
    return table


def bhavcopy_to_bars(table: pd.DataFrame, series: Iterable[str], universe: Mapping[str, str]) -> pd.DataFrame:
    """Keep only the wanted series and tracked stocks and convert rows to bars.

    `universe` maps each tracked symbol to its ISIN. Rows are matched by
    symbol first. A tracked symbol that isn't found is then looked up by ISIN,
    which catches renames: e.g. ICICIPRULI traded until 2026-10-22 and became
    ICICILIFE the next day, with the same ISIN. Such rows are stored under the
    universe's (current) symbol. Symbol comes first because a split usually
    gives the stock a new ISIN.

    Returns the standard bar columns plus extras used by the update step:
    `prev_close` (NSE's PrvsClsgPric), `series`, and `nse_symbol` (the
    symbol as printed in the bhavcopy).
    """
    series = list(series)
    in_series = table[table["SctySrs"].isin(series)]
    tracked = set(universe)

    by_symbol = in_series[in_series["TckrSymb"].isin(tracked)]
    found = set(by_symbol["TckrSymb"])
    isin_to_symbol = {isin: symbol for symbol, isin in universe.items() if symbol not in found and isinstance(isin, str)}
    by_isin = in_series[in_series["ISIN"].isin(isin_to_symbol.keys()) & ~in_series["TckrSymb"].isin(tracked)]

    wanted = pd.concat(
        [
            by_symbol.assign(symbol=by_symbol["TckrSymb"]),
            by_isin.assign(symbol=by_isin["ISIN"].map(isin_to_symbol)),
        ]
    )

    # A stock trades in one series at a time. If one ever shows up twice,
    # keep the series listed first in the config (EQ before BE).
    series_rank = {name: rank for rank, name in enumerate(series)}
    wanted["series_rank"] = wanted["SctySrs"].map(series_rank)
    wanted = wanted.sort_values(["symbol", "series_rank"]).drop_duplicates("symbol", keep="first")

    # Build from plain arrays (`.to_numpy()`) so no pandas index alignment
    # can shuffle rows between columns.
    bars = normalize_bars(
        pd.DataFrame(
            {
                "symbol": wanted["symbol"].str.strip().to_numpy(),
                "ts": to_daily_ts(wanted["TradDt"]),
                "open": wanted["OpnPric"].to_numpy(dtype=float),
                "high": wanted["HghPric"].to_numpy(dtype=float),
                "low": wanted["LwPric"].to_numpy(dtype=float),
                "close": wanted["ClsPric"].to_numpy(dtype=float),
                "volume": wanted["TtlTradgVol"].to_numpy(dtype=float),
                "source": SOURCE,
            }
        )
    )
    bars["prev_close"] = wanted["PrvsClsgPric"].to_numpy(dtype=float)
    bars["series"] = wanted["SctySrs"].to_numpy()
    bars["nse_symbol"] = wanted["TckrSymb"].to_numpy()
    return bars


def parse_bhavcopy(content: bytes, series: Iterable[str], universe: Mapping[str, str]) -> pd.DataFrame:
    """Zip bytes -> bars for the wanted series and tracked stocks ({symbol: ISIN})."""
    return bhavcopy_to_bars(read_bhavcopy(content), series, universe)
