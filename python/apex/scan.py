"""`apex scan`: today's ranked picks from every strategy.

The Rust engine evaluates every stock with every strategy in one call
(`Market.scan`). This module turns its JSON into tables:

  * signals  – one row per (strategy, stock) that triggered on the scanned day(s)
  * forming  – patterns within a few % of breaking out (a watchlist)
  * top picks – one row per stock, best signal first, preferring the main
    strategy (chart-pattern breakouts) and rewarding agreement between
    strategies.
"""

from __future__ import annotations

import copy
import json
import logging
from dataclasses import dataclass, field
from pathlib import Path

import pandas as pd

from apex.config import Settings
from apex.engine import MarketData, from_epoch_ms, load_market, to_epoch_ms
from apex.rules import Rules, load_rules

log = logging.getLogger(__name__)

# Each other strategy that also flags a stock adds this to its top-pick score.
AGREEMENT_BONUS = 3.0


@dataclass
class MarketStatus:
    """The benchmark vs its moving average: the strategies' market filter."""

    close: float
    sma: float
    sma_bars: int

    @property
    def healthy(self) -> bool:
        return self.close > self.sma

    @property
    def pct_from_sma(self) -> float:
        return (self.close / self.sma - 1) * 100

    def describe(self) -> str:
        side = "above" if self.healthy else "below"
        return f"Nifty 500 {self.close:,.0f} is {abs(self.pct_from_sma):.1f}% {side} its {self.sma_bars}-day average ({self.sma:,.0f})"


@dataclass
class ScanResult:
    as_of: pd.Timestamp  # last bar scanned
    since: pd.Timestamp  # first bar whose signals are included
    main_strategy: str
    strategies: list[dict]  # engine output, one entry per strategy
    signals: pd.DataFrame
    forming: pd.DataFrame
    top_picks: pd.DataFrame
    stocks: int = 0
    market: MarketStatus | None = None
    # When the market filter blocks the main strategy: the same rules with
    # that filter switched off (shown separately, clearly labelled).
    unfiltered: dict | None = None
    unfiltered_signals: pd.DataFrame | None = None
    unfiltered_forming: pd.DataFrame | None = None
    files: dict[str, Path] = field(default_factory=dict)

    def strategy(self, name: str) -> dict:
        return next(s for s in self.strategies if s["name"] == name)

    @property
    def market_blocks_buys(self) -> bool:
        return self.market is not None and not self.market.healthy


def market_status(data: MarketData, sma_bars: int) -> MarketStatus | None:
    closes = data.index_bars["close"]
    if len(closes) < sma_bars:
        return None
    return MarketStatus(close=float(closes.iloc[-1]), sma=float(closes.tail(sma_bars).mean()), sma_bars=sma_bars)


def signal_row(strategy: str, signal: dict) -> dict:
    """Flatten one engine signal into a table row."""
    best = signal["triggers"][0]
    pattern = best.get("pattern") or {}
    plan = signal["plan"]
    return {
        "strategy": strategy,
        "symbol": signal["symbol"],
        "date": from_epoch_ms(signal["ts"]).date(),
        "status": signal["status"],
        "setup": signal["label"],
        "all_setups": ", ".join(t["label"] for t in signal["triggers"]),
        "score": signal["score"],
        "close": signal["close"],
        "entry": plan["entry"],
        "stop": plan["stop"],
        "risk_pct": plan["risk_pct"],
        "target": plan["target"],
        "measured_target": plan["measured_target"],
        "stop_method": plan["stop_method"],
        "exit": plan["exit"],
        "breakout_level": pattern.get("breakout_level"),
        "distance_pct": pattern.get("distance_pct"),
        "quality": signal["scores"]["pattern_quality"],
        "volume_ratio": signal["volume_ratio"],
        "rs_3m": signal["rs_short"],
        "rs_6m": signal["rs_long"],
        "candles": ", ".join(signal["candles"]),
        "bar": signal["bar"],
    }


# The keys of `signal_row`, in order (so an empty scan still has columns).
SIGNAL_FIELDS = [
    "strategy", "symbol", "date", "status", "setup", "all_setups", "score", "close", "entry", "stop",
    "risk_pct", "target", "measured_target", "stop_method", "exit", "breakout_level", "distance_pct",
    "quality", "volume_ratio", "rs_3m", "rs_6m", "candles", "bar",
]  # fmt: skip


def to_table(report: dict, key: str) -> pd.DataFrame:
    rows = [signal_row(s["name"], sig) for s in report["strategies"] for sig in s[key]]
    return pd.DataFrame(rows, columns=SIGNAL_FIELDS)


def rank_top_picks(signals: pd.DataFrame, main_strategy: str, order: list[str]) -> pd.DataFrame:
    """One row per stock: its best signal, main strategy first.

    `pick_score` = the signal's score + AGREEMENT_BONUS for each other
    strategy that also flagged the stock (capped at 100). Stocks with a
    main-strategy signal always rank above those without one.
    """
    if signals.empty:
        return signals.assign(pick_score=[], strategies=[], agree=[])
    latest = signals[signals["date"] == signals["date"].max()]
    rank = {name: i for i, name in enumerate(order)}
    rows = []
    for symbol, group in latest.groupby("symbol"):
        group = group.assign(is_main=group["strategy"] == main_strategy, order=group["strategy"].map(rank))
        best = group.sort_values(["is_main", "score", "order"], ascending=[False, False, True]).iloc[0]
        agree = group["strategy"].nunique()
        row = best.drop(["is_main", "order"]).to_dict()
        row["agree"] = agree
        row["strategies"] = ", ".join(group.sort_values("order")["strategy"].unique())
        row["pick_score"] = min(100.0, best["score"] + AGREEMENT_BONUS * (agree - 1))
        row["main"] = bool(best["is_main"])
        rows.append(row)
    picks = pd.DataFrame(rows)
    return picks.sort_values(["main", "pick_score"], ascending=[False, False]).reset_index(drop=True)


def run_scan(
    settings: Settings,
    rules: Rules | None = None,
    days: int = 1,
    data: MarketData | None = None,
) -> ScanResult:
    """Scan the latest `days` trading days (1 = only the newest bar)."""
    rules = rules or load_rules(settings)
    data = data or load_market(settings)
    trading_days = data.trading_days()
    since = trading_days[-min(max(days, 1), len(trading_days))]
    since_ms = int(to_epoch_ms(pd.Series([since]))[0])

    report = json.loads(data.market.scan(rules.patterns_json(), rules.strategies_json(), since_ms))
    signals = to_table(report, "signals")
    forming = to_table(report, "forming")
    main = settings.scan.main_strategy if settings.scan.main_strategy in rules.names else rules.names[0]
    log.info(
        "Scan %s..%s: %d signals, %d forming, %d stocks",
        since.date(),
        data.last_ts.date(),
        len(signals),
        len(forming),
        report["symbols"],
    )
    result = ScanResult(
        as_of=data.last_ts,
        since=since,
        main_strategy=main,
        strategies=report["strategies"],
        signals=signals,
        forming=forming,
        top_picks=rank_top_picks(signals, main, rules.names),
        stocks=report["symbols"],
    )

    # The market filter: if it is what's blocking the main strategy today,
    # also run the main strategy without it, so you can see what's setting up.
    main_rules = next(s for s in rules.strategies if s["name"] == main)
    index_sma = (main_rules.get("trend") or {}).get("index_above_sma")
    if index_sma:
        result.market = market_status(data, index_sma)
    if result.market_blocks_buys:
        variant = copy.deepcopy(main_rules)
        variant["name"] = f"{main}_ignoring_market"
        variant["description"] = "Same rules with the market filter off (weak market: higher risk)"
        variant["trend"]["index_above_sma"] = None
        extra = json.loads(data.market.scan(rules.patterns_json(), json.dumps([variant]), since_ms))
        result.unfiltered = extra["strategies"][0]
        result.unfiltered_signals = to_table(extra, "signals")
        result.unfiltered_forming = to_table(extra, "forming")
        log.info("Market filter blocks buys (%s); %d signals without it", result.market.describe(), len(result.unfiltered_signals))
    return result


# --- Console output ---------------------------------------------------------


def _fmt_table(df: pd.DataFrame, columns: dict[str, str]) -> str:
    """Pick and rename columns, round numbers, return aligned text."""
    view = df[list(columns)].rename(columns=columns).copy()
    for col in view.columns:
        if pd.api.types.is_float_dtype(view[col]):
            digits = 0 if col in ("Score", "Pick") else 1 if col.endswith("%") or col in ("Vol x", "RS 3m") else 2
            view[col] = view[col].round(digits)
    view.index = range(1, len(view) + 1)
    return view.to_string(na_rep="-")


PICK_COLUMNS = {
    "symbol": "Symbol",
    "pick_score": "Pick",
    "setup": "Setup",
    "close": "Close",
    "stop": "Stop",
    "risk_pct": "Risk %",
    "volume_ratio": "Vol x",
    "rs_3m": "RS 3m",
    "strategies": "Strategies",
}
SIGNAL_COLUMNS = {
    "symbol": "Symbol",
    "score": "Score",
    "all_setups": "Setups",
    "close": "Close",
    "stop": "Stop",
    "risk_pct": "Risk %",
    "target": "Target",
    "volume_ratio": "Vol x",
    "rs_3m": "RS 3m",
    "candles": "Candles",
}
FORMING_COLUMNS = {
    "symbol": "Symbol",
    "score": "Score",
    "setup": "Pattern",
    "close": "Close",
    "breakout_level": "Buy above",
    "distance_pct": "Away %",
    "stop": "Stop",
    "risk_pct": "Risk %",
}


def format_scan(result: ScanResult, top_k: int) -> str:
    lines = []
    span = f"{result.since.date()}" if result.since == result.as_of else f"{result.since.date()} to {result.as_of.date()}"
    lines.append(f"Scan of {result.stocks} stocks, signals on {span}")
    if result.market is not None:
        verdict = "market filter OK" if result.market.healthy else "market filter BLOCKS new buys"
        lines.append(f"Market: {result.market.describe()} -> {verdict}")
    lines.append("")
    picks = result.top_picks
    lines.append(f"TOP PICKS  (main strategy: {result.main_strategy}; ranked by score, +{AGREEMENT_BONUS:.0f} per agreeing strategy)")
    lines.append(_fmt_table(picks.head(top_k), PICK_COLUMNS) if not picks.empty else "  none today")
    if result.market_blocks_buys and result.unfiltered_signals is not None:
        lines.append("")
        lines.append(
            f"IGNORING THE MARKET FILTER  ({result.main_strategy} rules otherwise unchanged). The tested strategy would NOT buy\n"
            "these today: in weak markets breakouts earned less per trade and drawdowns were deeper (README: Calibration)."
        )
        extra = result.unfiltered_signals
        lines.append(_fmt_table(extra.head(top_k), SIGNAL_COLUMNS) if not extra.empty else "  none")
        extra_forming = result.unfiltered_forming
        lines.append(f"  ...and forming (just below their breakout level): {len(extra_forming)}")
        if not extra_forming.empty:
            lines.append(_fmt_table(extra_forming.head(top_k), FORMING_COLUMNS))
    for strategy in result.strategies:
        rows = result.signals[result.signals["strategy"] == strategy["name"]]
        lines.append("")
        lines.append(f"{strategy['name']}  ({strategy['description']}): {len(rows)} signals")
        if not rows.empty:
            lines.append(_fmt_table(rows.head(top_k), SIGNAL_COLUMNS))
    main_forming = result.forming[result.forming["strategy"] == result.main_strategy]
    lines.append("")
    lines.append(f"FORMING  (watchlist: {result.main_strategy} patterns just below their breakout level): {len(main_forming)}")
    if not main_forming.empty:
        lines.append(_fmt_table(main_forming.head(top_k), FORMING_COLUMNS))
    lines.append("")
    lines.append("Entries are for the NEXT session's open. Not investment advice: check the chart first.")
    return "\n".join(lines)


def save_scan(result: ScanResult, settings: Settings, data: MarketData) -> dict[str, Path]:
    """CSV of every signal + forming pattern, and an HTML report with charts."""
    from apex.report import scan_report_html

    settings.reports_dir.mkdir(parents=True, exist_ok=True)
    day = result.as_of.date().isoformat()
    csv_path = settings.reports_dir / f"scan_{day}.csv"
    pd.concat([result.signals, result.forming], ignore_index=True).to_csv(csv_path, index=False, float_format="%.4f")
    html = scan_report_html(result, data, settings)
    html_path = settings.reports_dir / f"scan_{day}.html"
    html_path.write_text(html)
    (settings.reports_dir / "scan_latest.html").write_text(html)
    result.files = {"csv": csv_path, "html": html_path}
    return result.files
