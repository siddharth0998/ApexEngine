"""The stock universe: current Nifty 500 constituents.

NSE rebalances the index twice a year. Each time the membership changes we
save a dated snapshot (data/universe/nifty500_YYYY-MM-DD.csv), so history
shows who was in the index when. These snapshots can later feed
survivorship-bias-aware backtests.
"""

from __future__ import annotations

import io
import logging
from dataclasses import dataclass, field
from datetime import date
from pathlib import Path

import pandas as pd
import requests

from apex.config import Settings
from apex.dates import today_ist

log = logging.getLogger(__name__)

SNAPSHOT_PREFIX = "nifty500_"

# CSV header -> our column name
COLUMN_NAMES = {
    "Company Name": "company",
    "Industry": "industry",
    "Symbol": "symbol",
    "Series": "series",
    "ISIN Code": "isin",
}


@dataclass
class UniverseRefresh:
    table: pd.DataFrame
    snapshot: Path
    added: list[str] = field(default_factory=list)
    removed: list[str] = field(default_factory=list)
    saved_new_snapshot: bool = False


def parse_constituents(content: bytes) -> pd.DataFrame:
    """Read the constituents CSV into columns company, industry, symbol, series, isin."""
    table = pd.read_csv(io.BytesIO(content), dtype=str)
    table.columns = [column.strip() for column in table.columns]
    missing = [column for column in COLUMN_NAMES if column not in table.columns]
    if missing:
        raise ValueError(f"Constituents file is missing columns {missing}")

    table = table.rename(columns=COLUMN_NAMES)[list(COLUMN_NAMES.values())]
    table = table.apply(lambda column: column.str.strip())
    # NSE uses placeholder symbols such as "DUMMYHEG" while a demerger is
    # processed. They aren't tradable stocks.
    is_real = ~table["symbol"].str.upper().str.startswith("DUMMY")
    return table[is_real].reset_index(drop=True)


def download_constituents(url: str, user_agent: str, timeout: float = 30) -> bytes:
    response = requests.get(url, headers={"User-Agent": user_agent}, timeout=timeout)
    response.raise_for_status()
    if response.content.lstrip()[:1] == b"<":
        raise ValueError("Got a web page instead of the constituents CSV")
    return response.content


def snapshot_path(universe_dir: Path, day: date) -> Path:
    return universe_dir / f"{SNAPSHOT_PREFIX}{day.isoformat()}.csv"


def latest_snapshot(universe_dir: Path) -> Path | None:
    # ISO dates (YYYY-MM-DD) sort correctly as plain text.
    snapshots = sorted(universe_dir.glob(f"{SNAPSHOT_PREFIX}*.csv"))
    return snapshots[-1] if snapshots else None


def refresh_universe(settings: Settings, day: date | None = None, download=download_constituents) -> UniverseRefresh:
    """Download the current list. Save a new snapshot only if membership changed."""
    day = day or today_ist()
    content = download(settings.universe.url, settings.nse.user_agent)
    table = parse_constituents(content)  # validate before saving anything

    previous = latest_snapshot(settings.universe_dir)
    old_symbols = set(parse_constituents(previous.read_bytes())["symbol"]) if previous else set()
    new_symbols = set(table["symbol"])

    result = UniverseRefresh(table=table, snapshot=previous)
    if previous is not None:
        result.added = sorted(new_symbols - old_symbols)
        result.removed = sorted(old_symbols - new_symbols)
    if previous is None or result.added or result.removed:
        path = snapshot_path(settings.universe_dir, day)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)
        result.snapshot = path
        result.saved_new_snapshot = True
        if previous is not None:
            log.info("Universe changed: +%s  -%s", result.added, result.removed)
        log.info("Saved universe snapshot %s (%d stocks)", path.name, len(table))
    return result


def load_universe(settings: Settings, refresh: bool = True) -> pd.DataFrame:
    """Current constituents. Tries a fresh download first; falls back to the
    latest saved snapshot if the download fails."""
    if refresh:
        try:
            return refresh_universe(settings).table
        except (requests.RequestException, ValueError) as exc:
            log.warning("Could not refresh the universe (%s); using the latest snapshot", exc)

    latest = latest_snapshot(settings.universe_dir)
    if latest is None:
        raise RuntimeError("No universe snapshot saved yet, and downloading one failed.")
    return parse_constituents(latest.read_bytes())


def load_tracked_universe(settings: Settings, refresh: bool = True) -> pd.DataFrame:
    """Constituents we track: those whose series is in `nse.series`.

    The constituents file has a Series column matching the bhavcopy's. With
    the default [EQ, BE] this leaves out REITs (series RR).
    """
    table = load_universe(settings, refresh=refresh)
    keep = table["series"].isin(settings.nse.series)
    if not keep.all():
        skipped = table.loc[~keep, ["symbol", "series"]].itertuples(index=False)
        log.info("Not tracking (series not in %s): %s", list(settings.nse.series), [f"{s} ({r})" for s, r in skipped])
    return table[keep].sort_values("symbol").reset_index(drop=True)
