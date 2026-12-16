"""Shared test helpers. No test touches the network: NSE and Yahoo are faked."""

from __future__ import annotations

import dataclasses
import io
import zipfile
from datetime import date

import pandas as pd
import pytest

from apex.config import load_settings
from apex.models import normalize_bars, to_daily_ts

# The real UDiFF CM bhavcopy header (checked against NSE's file for 2026-10-30).
BHAVCOPY_HEADER = (
    "TradDt,BizDt,Sgmt,Src,FinInstrmTp,FinInstrmId,ISIN,TckrSymb,SctySrs,XpryDt,FininstrmActlXpryDt,"
    "StrkPric,OptnTp,FinInstrmNm,OpnPric,HghPric,LwPric,ClsPric,LastPric,PrvsClsgPric,UndrlygPric,"
    "SttlmPric,OpnIntrst,ChngInOpnIntrst,TtlTradgVol,TtlTrfVal,TtlNbOfTxsExctd,SsnId,NewBrdLotQty,"
    "Rmks,Rsvd1,Rsvd2,Rsvd3,Rsvd4"
)

INDEX_CLOSE_HEADER = (
    "Index Name,Index Date,Open Index Value,High Index Value,Low Index Value,Closing Index Value,"
    "Points Change,Change(%),Volume,Turnover (Rs. Cr.),P/E,P/B,Div Yield"
)


@pytest.fixture
def settings(tmp_path):
    """Real settings from config/settings.yaml, but with data in a temp folder."""
    return dataclasses.replace(load_settings(), data_dir=tmp_path / "data")


def bhavcopy_zip(day: date, rows: list[tuple]) -> bytes:
    """Build a bhavcopy zip. Each row: (symbol, series, open, high, low, close, prev_close, volume)
    with an optional 9th item, the ISIN (default "INE" + symbol)."""
    lines = [BHAVCOPY_HEADER]
    for row in rows:
        symbol, series, o, h, l, c, prev, vol = row[:8]
        fields = [""] * 34
        fields[6] = row[8] if len(row) > 8 else f"INE{symbol}"
        fields[0] = fields[1] = day.isoformat()
        fields[2], fields[3], fields[4] = "CM", "NSE", "STK"
        fields[7], fields[8] = symbol, series
        fields[14], fields[15], fields[16], fields[17], fields[18] = map(str, (o, h, l, c, c))
        fields[19] = str(prev)
        fields[24] = str(vol)
        lines.append(",".join(fields))
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        archive.writestr(f"BhavCopy_NSE_CM_0_0_0_{day:%Y%m%d}_F_0000.csv", "\n".join(lines) + "\n")
    return buffer.getvalue()


def index_close_csv(day: date, close: float, name: str = "Nifty 500") -> bytes:
    rows = [
        INDEX_CLOSE_HEADER,
        f"Nifty 50,{day:%d-%m-%Y},100,110,90,105,1,1,1000,1,20,3,1",
        f"{name},{day:%d-%m-%Y},{close - 5},{close + 10},{close - 10},{close},1,1,5000,1,20,3,1",
    ]
    return ("\n".join(rows) + "\n").encode()


def make_bars(symbol: str, days: list[date], closes: list[float], source: str = "yahoo") -> pd.DataFrame:
    return normalize_bars(
        pd.DataFrame(
            {
                "symbol": symbol,
                "ts": to_daily_ts(days),
                "open": closes,
                "high": [c * 1.01 for c in closes],
                "low": [c * 0.99 for c in closes],
                "close": closes,
                "volume": 1000,
                "source": source,
            }
        )
    )


class FakeNse:
    """Stands in for NseClient. Days missing from a dict behave like a 404."""

    def __init__(self, bhavcopies: dict[date, bytes], index_files: dict[date, bytes] | None = None, failing=()):
        self.bhavcopies = bhavcopies
        self.index_files = index_files or {}
        self.failing = set(failing)
        self.requested: list[date] = []

    def bhavcopy(self, day):
        from apex.nse import NseDownloadError

        self.requested.append(day)
        if day in self.failing:
            raise NseDownloadError(f"simulated failure for {day}")
        return self.bhavcopies.get(day)

    def index_close(self, day):
        return self.index_files.get(day)


class FakeYahoo:
    """Stands in for yahoo.fetch_daily_history; serves bars from a dict."""

    def __init__(self, history: dict[str, pd.DataFrame]):
        self.history = history
        self.calls: list[tuple] = []

    def __call__(self, symbols, start, end, settings):
        self.calls.append((dict(symbols), start, end))
        frames, failed = [], []
        for symbol in symbols:
            bars = self.history.get(symbol)
            if bars is None:
                failed.append(symbol)
                continue
            frames.append(bars[(bars["ts"].dt.date >= start) & (bars["ts"].dt.date < end)])
        return (pd.concat(frames, ignore_index=True) if frames else make_bars("X", [], [])), failed


# --- Synthetic chart patterns (mirrors crates/apex-core/src/patterns/testkit.rs) ---

# A textbook double bottom: lows at bars 30 and 60, peak at 45; the price
# breaks above the peak around bar 70-74 on a 4x volume spike (bars 68-76).
DOUBLE_BOTTOM = [(0, 130.0), (30, 100.0), (45, 115.0), (60, 100.5), (78, 124.0)]


def path(points: list[tuple[int, float]]) -> list[float]:
    """Closing prices along straight lines between (bar, price) waypoints."""
    out = []
    for (x1, y1), (x2, y2) in zip(points, points[1:]):
        out += [y1 + (y2 - y1) * (x - x1) / (x2 - x1) for x in range(x1, x2)]
    return out + [points[-1][1]]


def pattern_bars(
    symbol: str,
    closes: list[float],
    spike: tuple[int, int] | None = None,
    start: str = "2024-01-01",
    volume: float = 1_000_000,
) -> pd.DataFrame:
    """OHLCV weekday bars from closes: a tiny wiggle, open = previous close,
    high/low 0.4% beyond the body, and 4x volume on the `spike` bars."""
    import math

    days = pd.bdate_range(start, periods=len(closes))
    rows, previous = [], closes[0]
    for i, c in enumerate(closes):
        close = c * (1 + 0.0015 * math.sin(1.7 * i))
        spiking = spike is not None and spike[0] <= i <= spike[1]
        rows.append(
            {
                "symbol": symbol,
                "ts": days[i],
                "open": previous,
                "high": max(previous, close) * 1.004,
                "low": min(previous, close) * 0.996,
                "close": close,
                "volume": volume * (4 if spiking else 1),
                "source": "test",
            }
        )
        previous = close
    return normalize_bars(pd.DataFrame(rows))


def index_bars(closes: list[float], start: str = "2024-01-01") -> pd.DataFrame:
    return pattern_bars("NIFTY500", closes, start=start, volume=0)


# A strategy with every filter switched off, so tests exercise the plumbing
# rather than the thresholds (those are tested in Rust).
LOOSE_STRATEGY = {
    "name": "loose",
    "description": "test",
    "tradability": {"min_avg_traded_value": 0, "min_price": 1},
    "trend": {"close_above_sma": None, "require_fast_above_slow": False, "max_pct_below_high": None},
}
