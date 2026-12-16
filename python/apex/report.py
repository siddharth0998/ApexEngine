"""HTML reports with SVG charts.

Every report is one self-contained .html file (no JavaScript, no internet):
open it in any browser. Charts are drawn as SVG by hand, which keeps the
dependencies at zero and shows exactly what the engine saw: the candles,
the pattern's key points, its breakout line, and the entry / stop / target.
"""

from __future__ import annotations

import html
import math
from dataclasses import dataclass, field

import numpy as np
import pandas as pd

from apex.config import Settings
from apex.engine import MarketData, from_epoch_ms

CSS = """
:root {
  --bg: #ffffff; --fg: #1d2330; --muted: #5d6675; --card: #f6f7f9; --border: #dde1e7;
  --up: #1a9a5c; --down: #d64545; --line: #2f6fdb; --level: #e08a00; --stop: #d64545;
  --target: #1a9a5c; --sma: #8a6fd1; --vol: #c4cad3; --accent: #2f6fdb;
}
@media (prefers-color-scheme: dark) {
  :root:not([data-theme="light"]) {
    --bg: #12151b; --fg: #e3e7ee; --muted: #9aa3b2; --card: #1b1f27; --border: #2c323d;
    --up: #34c27c; --down: #ef6464; --line: #5b93f0; --level: #f2a63a; --stop: #ef6464;
    --target: #34c27c; --sma: #a993ea; --vol: #3a414d; --accent: #5b93f0;
  }
}
* { box-sizing: border-box; }
body { margin: 0; background: var(--bg); color: var(--fg);
  font: 14px/1.45 -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; }
main { max-width: 1100px; margin: 0 auto; padding: 24px 16px 48px; }
h1 { font-size: 22px; margin: 0 0 4px; } h2 { font-size: 17px; margin: 32px 0 8px; }
h3 { font-size: 15px; margin: 0 0 6px; }
.muted { color: var(--muted); } .small { font-size: 12px; }
.table-wrap { overflow-x: auto; border: 1px solid var(--border); border-radius: 8px; }
table { border-collapse: collapse; width: 100%; font-variant-numeric: tabular-nums; }
th, td { padding: 6px 10px; text-align: right; white-space: nowrap; border-bottom: 1px solid var(--border); }
th { background: var(--card); font-weight: 600; position: sticky; top: 0; }
td:first-child, th:first-child, td.text, th.text { text-align: left; }
tr:last-child td { border-bottom: none; }
.pos { color: var(--up); } .neg { color: var(--down); }
.cards { display: grid; gap: 16px; }
.card { background: var(--card); border: 1px solid var(--border); border-radius: 10px; padding: 14px; }
.facts { display: flex; flex-wrap: wrap; gap: 6px 18px; margin: 6px 0 10px; font-size: 13px; }
.facts b { font-weight: 600; }
.tag { display: inline-block; padding: 1px 8px; border-radius: 99px; font-size: 12px;
  background: color-mix(in srgb, var(--accent) 15%, transparent); color: var(--accent); }
.warn { border-left: 3px solid var(--level); padding: 6px 12px; background: var(--card); margin: 6px 0; }
svg { width: 100%; height: auto; display: block; }
svg text { fill: var(--muted); font-size: 10px; }
svg .up { fill: var(--up); stroke: var(--up); } svg .down { fill: var(--down); stroke: var(--down); }
svg .wick-up { stroke: var(--up); } svg .wick-down { stroke: var(--down); }
svg .vol { fill: var(--vol); } svg .sma { stroke: var(--sma); fill: none; stroke-width: 1.2; }
svg .pattern { stroke: var(--line); fill: none; stroke-width: 2; }
svg .pattern-dot { fill: var(--line); }
svg .level { stroke: var(--level); stroke-width: 1.6; stroke-dasharray: 5 3; fill: none; }
svg .entry { stroke: var(--accent); stroke-width: 1; }
svg .stop { stroke: var(--stop); stroke-width: 1; stroke-dasharray: 3 3; }
svg .target { stroke: var(--target); stroke-width: 1; stroke-dasharray: 3 3; }
svg .marker { stroke: var(--muted); stroke-width: 1; stroke-dasharray: 2 3; }
svg .grid { stroke: var(--border); stroke-width: 1; }
svg .series-0 { stroke: var(--accent); } svg .series-1 { stroke: var(--level); }
svg .series-2 { stroke: var(--sma); } svg .series-3 { stroke: var(--up); }
svg .series-4 { stroke: var(--down); } svg .series-5 { stroke: var(--muted); }
svg .curve { fill: none; stroke-width: 1.6; } svg .benchmark { stroke: var(--fg); stroke-dasharray: 4 3; }
.legend { display: flex; flex-wrap: wrap; gap: 4px 14px; font-size: 12px; margin-top: 4px; }
.legend i { display: inline-block; width: 14px; height: 3px; margin-right: 5px; vertical-align: middle; }
"""

LEGEND_COLORS = ["var(--accent)", "var(--level)", "var(--sma)", "var(--up)", "var(--down)", "var(--muted)"]


def esc(value) -> str:
    return html.escape("" if value is None else str(value))


def fmt(value, digits: int = 2, signed: bool = False) -> str:
    if value is None or (isinstance(value, float) and math.isnan(value)):
        return "–"
    return f"{value:+,.{digits}f}" if signed else f"{value:,.{digits}f}"


def page(title: str, body: str) -> str:
    return (
        "<!doctype html><html lang='en'><head><meta charset='utf-8'>"
        "<meta name='viewport' content='width=device-width, initial-scale=1'>"
        f"<title>{esc(title)}</title><style>{CSS}</style></head><body><main>{body}</main></body></html>"
    )


def table(rows: list[dict], columns: list[tuple[str, str, str]]) -> str:
    """columns: (key, header, kind) with kind in text / num0 / num1 / num2 / pct / spct."""
    head = "".join(f"<th class='{'text' if kind == 'text' else ''}'>{esc(h)}</th>" for _, h, kind in columns)
    body = []
    for row in rows:
        cells = []
        for key, _, kind in columns:
            value = row.get(key)
            if kind == "text":
                cells.append(f"<td class='text'>{esc(value)}</td>")
                continue
            digits = {"num0": 0, "num1": 1, "num2": 2, "pct": 1, "spct": 2}[kind]
            css = ""
            if kind == "spct" and isinstance(value, (int, float)) and not math.isnan(value):
                css = "pos" if value > 0 else "neg" if value < 0 else ""
            text = fmt(value, digits, signed=kind == "spct")
            cells.append(f"<td class='{css}'>{text}{'%' if kind in ('pct', 'spct') and text != '–' else ''}</td>")
        body.append("<tr>" + "".join(cells) + "</tr>")
    if not body:
        body.append(f"<tr><td class='text muted' colspan='{len(columns)}'>none</td></tr>")
    return f"<div class='table-wrap'><table><thead><tr>{head}</tr></thead><tbody>{''.join(body)}</tbody></table></div>"


# --- Candlestick chart ------------------------------------------------------


@dataclass
class Overlay:
    """What to draw on top of the candles (bar numbers are the engine's)."""

    points: list[tuple[int, float]] = field(default_factory=list)
    line: tuple[tuple[int, float], tuple[int, float]] | None = None
    levels: list[tuple[str, float, str]] = field(default_factory=list)  # (label, price, css class)
    marker_bar: int | None = None


def candle_chart(bars: pd.DataFrame, first: int, last: int, overlay: Overlay, width: int = 860, height: int = 340) -> str:
    """SVG candlestick chart of bars[first..=last] (row number = engine bar number)."""
    window = bars.iloc[first : last + 1]
    n = len(window)
    if n == 0:
        return ""
    left, right, top = 8, 64, 10
    plot_w = width - left - right
    price_h = height * 0.74
    vol_top, vol_h = top + price_h + 8, height * 0.16
    axis_y = vol_top + vol_h + 12

    prices = [window["low"].min(), window["high"].max()]
    prices += [p for _, p, _ in overlay.levels if p and math.isfinite(p)]
    prices += [p for _, p in overlay.points]
    lo, hi = min(prices), max(prices)
    pad = (hi - lo) * 0.04 or hi * 0.02
    lo, hi = lo - pad, hi + pad
    step = plot_w / n

    def x(bar: float) -> float:
        return left + (bar - first + 0.5) * step

    def y(price: float) -> float:
        return top + (hi - price) / (hi - lo) * price_h

    parts = [f"<svg viewBox='0 0 {width} {height + 14}' role='img' aria-label='price chart'>"]
    for i in range(5):  # horizontal grid + price labels
        price = lo + (hi - lo) * i / 4
        parts.append(f"<line class='grid' x1='{left}' x2='{left + plot_w}' y1='{y(price):.1f}' y2='{y(price):.1f}'/>")
        parts.append(f"<text x='{left + plot_w + 6}' y='{y(price) + 3:.1f}'>{price:,.1f}</text>")

    max_vol = window["volume"].max() or 1
    body_w = max(1.0, step * 0.68)
    for bar, row in zip(range(first, last + 1), window.itertuples()):
        up = row.close >= row.open
        cx = x(bar)
        parts.append(
            f"<line class='{'wick-up' if up else 'wick-down'}' x1='{cx:.1f}' x2='{cx:.1f}' "
            f"y1='{y(row.high):.1f}' y2='{y(row.low):.1f}'/>"
        )
        y_top, y_bottom = y(max(row.open, row.close)), y(min(row.open, row.close))
        parts.append(
            f"<rect class='{'up' if up else 'down'}' x='{cx - body_w / 2:.1f}' y='{y_top:.1f}' "
            f"width='{body_w:.1f}' height='{max(0.8, y_bottom - y_top):.1f}'/>"
        )
        vh = row.volume / max_vol * vol_h
        parts.append(f"<rect class='vol' x='{cx - body_w / 2:.1f}' y='{vol_top + vol_h - vh:.1f}' width='{body_w:.1f}' height='{vh:.1f}'/>")

    sma = bars["close"].rolling(50).mean().iloc[first : last + 1]
    sma_points = [f"{x(bar):.1f},{y(v):.1f}" for bar, v in zip(range(first, last + 1), sma) if not math.isnan(v)]
    if sma_points:
        parts.append(f"<polyline class='sma' points='{' '.join(sma_points)}'/>")

    if overlay.line:
        (x1, y1), (x2, y2) = overlay.line
        if x1 < first:  # clip the start of the line to the window
            y1 = y1 + (y2 - y1) * (first - x1) / max(1, x2 - x1)
            x1 = first
        parts.append(f"<line class='level' x1='{x(x1):.1f}' y1='{y(y1):.1f}' x2='{x(x2):.1f}' y2='{y(y2):.1f}'/>")
    visible = [(b, p) for b, p in overlay.points if first <= b <= last]
    if visible:
        parts.append(f"<polyline class='pattern' points='{' '.join(f'{x(b):.1f},{y(p):.1f}' for b, p in visible)}'/>")
        parts += [f"<circle class='pattern-dot' cx='{x(b):.1f}' cy='{y(p):.1f}' r='3'/>" for b, p in visible]
    for label, price, css in overlay.levels:
        if price and math.isfinite(price):
            parts.append(f"<line class='{css}' x1='{left}' x2='{left + plot_w}' y1='{y(price):.1f}' y2='{y(price):.1f}'/>")
            parts.append(f"<text x='{left + 4}' y='{y(price) - 3:.1f}'>{esc(label)} {price:,.1f}</text>")
    if overlay.marker_bar is not None and first <= overlay.marker_bar <= last:
        mx = x(overlay.marker_bar)
        parts.append(f"<line class='marker' x1='{mx:.1f}' x2='{mx:.1f}' y1='{top}' y2='{vol_top + vol_h}'/>")

    for i in np.linspace(0, n - 1, num=min(6, n)).astype(int):  # date labels
        day = window["ts"].iloc[i]
        parts.append(f"<text x='{x(first + i):.1f}' y='{axis_y:.1f}' text-anchor='middle'>{day:%d %b %y}</text>")
    parts.append("</svg>")
    return "".join(parts)


def signal_chart(data: MarketData, signal: dict, chart_bars: int) -> str:
    """Chart one engine signal: its pattern, breakout line and trade plan."""
    bars = data.symbol_bars(signal["symbol"])
    bar = signal["bar"]
    pattern = signal["triggers"][0].get("pattern")
    plan = signal["plan"]
    first = bar - chart_bars + 1
    if pattern:
        first = min(first, pattern["start"] - 10)
    first = max(0, first, bar - 320)
    entry_label = "buy above" if signal["status"] == "forming" else "close"
    overlay = Overlay(
        points=[tuple(p) for p in pattern["points"]] if pattern else [],
        line=tuple(tuple(p) for p in pattern["line"]) if pattern else None,
        levels=[
            (entry_label, plan["entry"], "entry"),
            ("stop", plan["stop"], "stop"),
            ("target", plan["target"], "target"),
            ("measured move", plan["measured_target"], "target"),
        ],
        marker_bar=bar,
    )
    return candle_chart(bars, first, min(bar, len(bars) - 1), overlay)


def signal_card(data: MarketData, signal: dict, row: dict, chart_bars: int) -> str:
    plan = signal["plan"]
    pattern = signal["triggers"][0].get("pattern") or {}
    facts = [
        ("Score", fmt(row.get("pick_score", signal["score"]), 0)),
        ("Close", fmt(signal["close"])),
        ("Stop", f"{fmt(plan['stop'])} ({plan['stop_method']}, {fmt(plan['risk_pct'], 1)}% risk)"),
        ("Exit", "trailing 3×ATR" if plan["exit"] == "trailing" else f"target {fmt(plan['target'])}"),
        ("Volume", f"{fmt(signal['volume_ratio'], 1)}× avg"),
        ("RS vs Nifty 500", f"{fmt(signal['rs_short'], 1, True)} pts (3m), {fmt(signal['rs_long'], 1, True)} (6m)"),
    ]
    if pattern.get("height"):
        facts.append(("Measured move", fmt(plan["measured_target"])))
    if signal["candles"]:
        facts.append(("Candles", ", ".join(signal["candles"])))
    strategies = row.get("strategies") or row.get("strategy", "")
    triggers = ", ".join(t["label"].replace("_", " ") for t in signal["triggers"])
    return (
        f"<div class='card'><h3>{esc(signal['symbol'])} <span class='tag'>{esc(triggers)}</span></h3>"
        f"<div class='muted small'>{esc(strategies)}</div>"
        "<div class='facts'>" + "".join(f"<span>{esc(k)}: <b>{esc(v)}</b></span>" for k, v in facts) + "</div>"
        f"{signal_chart(data, signal, chart_bars)}</div>"
    )


# --- Scan report ------------------------------------------------------------

SCAN_COLUMNS = [
    ("symbol", "Symbol", "text"),
    ("score", "Score", "num0"),
    ("all_setups", "Setups", "text"),
    ("close", "Close", "num2"),
    ("stop", "Stop", "num2"),
    ("risk_pct", "Risk", "pct"),
    ("target", "Target", "num2"),
    ("volume_ratio", "Vol ×", "num1"),
    ("rs_3m", "RS 3m", "num1"),
    ("candles", "Candles", "text"),
]


def scan_report_html(result, data: MarketData, settings: Settings) -> str:
    """The daily scan report: top picks with charts, then every strategy's list."""
    top_k, chart_bars = settings.scan.top_k, settings.scan.chart_bars
    raw = {}
    for strategy in result.strategies + ([result.unfiltered] if result.unfiltered else []):
        for key in ("signals", "forming"):
            for sig in strategy[key]:
                raw[(strategy["name"], sig["symbol"], sig["bar"], sig["status"])] = sig

    def raw_for(row) -> dict:
        return raw[(row["strategy"], row["symbol"], row["bar"], row["status"])]

    day = result.as_of.date()
    out = [
        f"<h1>ApexEngine scan · {day:%a %d %b %Y}</h1>",
        f"<p class='muted'>{result.stocks} stocks · {len(result.strategies)} strategies · "
        f"signals from {result.since.date()} · entries are for the next session's open</p>",
    ]
    if result.market is not None:
        verdict = "market filter OK: buys allowed" if result.market.healthy else "market filter blocks new buys"
        out.append(f"<div class='warn'>{esc(result.market.describe())} → <b>{verdict}</b></div>")
    picks = result.top_picks.head(top_k).to_dict("records")
    out.append(f"<h2>Top picks <span class='muted small'>main strategy: {esc(result.main_strategy)}</span></h2>")
    pick_columns = [("symbol", "Symbol", "text"), ("pick_score", "Score", "num0")] + SCAN_COLUMNS[2:-1] + [("strategies", "Strategies", "text")]
    out.append(table(picks, pick_columns))
    if picks:
        out.append("<div class='cards' style='margin-top:16px'>")
        out += [signal_card(data, raw_for(row), row, chart_bars) for row in picks]
        out.append("</div>")

    if result.market_blocks_buys and result.unfiltered_signals is not None:
        extra = result.unfiltered_signals.head(top_k).to_dict("records")
        extra_forming = result.unfiltered_forming.head(top_k).to_dict("records")
        out.append(
            f"<h2>Ignoring the market filter <span class='muted small'>{esc(result.main_strategy)} rules otherwise unchanged</span></h2>"
            "<p class='muted'>The tested strategy would <b>not</b> buy these today. In weak markets breakouts earned less per trade "
            "and drawdowns were deeper. Treat this as a watchlist for when the market recovers.</p>"
        )
        out.append(table(extra, SCAN_COLUMNS))
        if extra:
            out.append("<div class='cards' style='margin-top:16px'>")
            out += [signal_card(data, raw_for(row), row, chart_bars) for row in extra]
            out.append("</div>")
        out.append("<h3 style='margin-top:16px'>…and forming without the market filter</h3>")
        out.append(
            table(
                extra_forming,
                [
                    ("symbol", "Symbol", "text"),
                    ("score", "Score", "num0"),
                    ("setup", "Pattern", "text"),
                    ("close", "Close", "num2"),
                    ("breakout_level", "Buy above", "num2"),
                    ("distance_pct", "Away", "spct"),
                    ("stop", "Stop", "num2"),
                    ("risk_pct", "Risk", "pct"),
                ],
            )
        )
        if extra_forming:
            out.append("<div class='cards' style='margin-top:16px'>")
            out += [signal_card(data, raw_for(row), row, chart_bars) for row in extra_forming[:5]]
            out.append("</div>")

    forming = result.forming[result.forming["strategy"] == result.main_strategy].head(top_k).to_dict("records")
    out.append("<h2>Forming <span class='muted small'>patterns within a few % below their breakout level: a watchlist, not a buy</span></h2>")
    out.append(
        table(
            forming,
            [
                ("symbol", "Symbol", "text"),
                ("score", "Score", "num0"),
                ("setup", "Pattern", "text"),
                ("close", "Close", "num2"),
                ("breakout_level", "Buy above", "num2"),
                ("distance_pct", "Away", "spct"),
                ("stop", "Stop", "num2"),
                ("risk_pct", "Risk", "pct"),
            ],
        )
    )
    if forming:
        out.append("<div class='cards' style='margin-top:16px'>")
        out += [signal_card(data, raw_for(row), row, chart_bars) for row in forming[:5]]
        out.append("</div>")

    for strategy in result.strategies:
        rows = result.signals[result.signals["strategy"] == strategy["name"]].head(top_k).to_dict("records")
        out.append(f"<h2>{esc(strategy['name'])} <span class='muted small'>{esc(strategy['description'])}</span></h2>")
        out.append(table(rows, SCAN_COLUMNS))

    out.append(
        "<h2>How to read this</h2><p class='muted'>Score 0–100 combines relative strength vs the Nifty 500, "
        "breakout volume, pattern quality and candlestick confirmation (weights in config/strategies/). "
        "On the charts: blue = the pattern's key swing points, orange dashed = its breakout line, purple = 50-day SMA, "
        "red dashed = stop, green dashed = target. Results of past backtests do not guarantee future returns; "
        "this is a research tool, not investment advice.</p>"
    )
    return page(f"ApexEngine scan {day}", "".join(out))


# --- Backtest report --------------------------------------------------------


def line_chart(series: list[tuple[str, list[tuple[int, float]], bool]], width: int = 860, height: int = 300) -> str:
    """Equity curves on a log scale. series: (name, [(ts_ms, value)], is_benchmark)."""
    series = [(name, pts, bench) for name, pts, bench in series if len(pts) > 1]
    if not series:
        return ""
    left, right, top, bottom = 8, 70, 10, 22
    plot_w, plot_h = width - left - right, height - top - bottom
    t0 = min(p[0][0] for _, p, _ in series)
    t1 = max(p[-1][0] for _, p, _ in series)
    values = [v for _, pts, _ in series for _, v in pts if v > 0]
    lo, hi = math.log(min(values)), math.log(max(values))
    hi = hi if hi > lo else lo + 1

    def x(ts):
        return left + (ts - t0) / max(1, t1 - t0) * plot_w

    def y(v):
        return top + (hi - math.log(max(v, 1e-9))) / (hi - lo) * plot_h

    parts = [f"<svg viewBox='0 0 {width} {height}' role='img' aria-label='equity curves'>"]
    for i in range(5):
        v = math.exp(lo + (hi - lo) * i / 4)
        parts.append(f"<line class='grid' x1='{left}' x2='{left + plot_w}' y1='{y(v):.1f}' y2='{y(v):.1f}'/>")
        parts.append(f"<text x='{left + plot_w + 6}' y='{y(v) + 3:.1f}'>{v:,.2f}×</text>")
    for k, (name, pts, bench) in enumerate(series):
        step = max(1, len(pts) // 600)  # ~600 points is plenty for a curve
        coords = " ".join(f"{x(ts):.1f},{y(v):.1f}" for ts, v in pts[::step] + [pts[-1]])
        css = "benchmark" if bench else f"series-{k % 6}"
        parts.append(f"<polyline class='curve {css}' points='{coords}'/>")
    for ts in np.linspace(t0, t1, 6):
        parts.append(f"<text x='{x(ts):.1f}' y='{height - 6}' text-anchor='middle'>{from_epoch_ms(int(ts)):%b %Y}</text>")
    parts.append("</svg>")
    legend = "".join(
        f"<span><i style='background:{'var(--fg)' if bench else LEGEND_COLORS[k % 6]}'></i>{esc(name)}</span>"
        for k, (name, _, bench) in enumerate(series)
    )
    return "".join(parts) + f"<div class='legend'>{legend}</div>"


def yearly_returns(curve: list[tuple[int, float]]) -> dict[int, float]:
    if not curve:
        return {}
    s = pd.Series([v for _, v in curve], index=[from_epoch_ms(ts) for ts, _ in curve])
    year_end = s.groupby(s.index.year).last()
    previous = year_end.shift(1)
    previous.iloc[0] = s.iloc[0]
    return ((year_end / previous - 1) * 100).to_dict()


STATS_COLUMNS = [
    ("label", "Group", "text"),
    ("trades", "Trades", "num0"),
    ("win_rate_pct", "Win rate", "pct"),
    ("avg_return_pct", "Avg / trade", "spct"),
    ("median_return_pct", "Median", "spct"),
    ("avg_win_pct", "Avg win", "spct"),
    ("avg_loss_pct", "Avg loss", "spct"),
    ("profit_factor", "Profit factor", "num2"),
    ("expectancy_r", "Expectancy (R)", "num2"),
    ("avg_bars_held", "Avg bars", "num0"),
]


def _stats_rows(group: dict) -> list[dict]:
    rows = [{"label": "all", **group["all"]}]
    for part in ("train", "test"):
        if group.get(part):
            rows.append({"label": part, **group[part]})
    return rows


def backtest_report_html(results: list[dict], index_curve: list[tuple[int, float]], meta: dict) -> str:
    out = [
        "<h1>ApexEngine backtest</h1>",
        f"<p class='muted'>{esc(meta.get('stocks'))} stocks · {esc(meta.get('first_day'))} → {esc(meta.get('last_day'))} · "
        f"train/test split {esc(meta.get('split') or 'none')} · costs and slippage included · "
        f"model account ₹{meta.get('capital', 0):,.0f}, {meta.get('risk_pct')}% risk per trade, "
        f"max {meta.get('max_positions')} positions</p>",
    ]
    portfolio_rows = []
    for r in results:
        p = r["portfolio"]
        portfolio_rows.append(
            {
                "label": r["strategy"],
                "cagr": p["cagr_pct"],
                "dd": p["max_drawdown_pct"],
                "total": p["total_return_pct"],
                "taken": p["trades_taken"],
                "skipped": p["skipped_no_room"],
                "exposure": p["exposure_pct"],
                "win": p["win_rate_pct"],
                "trades": r["summary"]["all"]["trades"],
                "exp": r["summary"]["all"]["expectancy_r"],
                "test_exp": (r["summary"].get("test") or {}).get("expectancy_r"),
            }
        )
    if index_curve:
        first, last = index_curve[0][1], index_curve[-1][1]
        years = (index_curve[-1][0] - index_curve[0][0]) / (365.25 * 86_400_000)
        values = pd.Series([v for _, v in index_curve])
        portfolio_rows.append(
            {
                "label": "Nifty 500 (buy & hold, price only)",
                "cagr": ((last / first) ** (1 / years) - 1) * 100 if years > 0 else None,
                "dd": ((values.cummax() - values) / values.cummax()).max() * 100,
                "total": (last / first - 1) * 100,
            }
        )
    out.append("<h2>Model portfolio</h2>")
    out.append(
        table(
            portfolio_rows,
            [
                ("label", "Strategy", "text"),
                ("cagr", "CAGR", "spct"),
                ("dd", "Max drawdown", "pct"),
                ("total", "Total return", "spct"),
                ("exposure", "Invested (avg)", "pct"),
                ("taken", "Trades taken", "num0"),
                ("skipped", "Skipped (full)", "num0"),
                ("trades", "All signals traded", "num0"),
                ("exp", "Expectancy R", "num2"),
                ("test_exp", "Test exp. R", "num2"),
            ],
        )
    )
    curves = [(r["strategy"], [(ts, v / r["portfolio"]["initial_capital"]) for ts, v in r["portfolio"]["equity_curve"]], False) for r in results]
    if index_curve:
        curves.append(("Nifty 500", [(ts, v / index_curve[0][1]) for ts, v in index_curve], True))
    out.append(f"<div class='card' style='margin-top:12px'>{line_chart(curves)}</div>")

    years_table = {}
    for name, curve in [(r["strategy"], r["portfolio"]["equity_curve"]) for r in results] + [("Nifty 500", index_curve)]:
        for year, ret in yearly_returns(curve).items():
            years_table.setdefault(year, {"label": str(year)})[name] = ret
    names = [r["strategy"] for r in results] + (["Nifty 500"] if index_curve else [])
    out.append("<h2>Return by calendar year</h2>")
    out.append(table([years_table[y] for y in sorted(years_table)], [("label", "Year", "text")] + [(n, n, "spct") for n in names]))

    for r in results:
        out.append(f"<h2>{esc(r['strategy'])}</h2>")
        for warning in r["warnings"]:
            out.append(f"<div class='warn small'>{esc(warning)}</div>")
        out.append(
            f"<p class='muted small'>{r['signals']:,} signals · {r['no_entry']:,} not entered (opened below the stop or no next bar) · "
            f"{r['open_trades']} still open (excluded from stats). One trade per stock at a time.</p>"
        )
        out.append(table(_stats_rows(r["summary"]), STATS_COLUMNS))
        out.append("<h3 style='margin-top:14px'>By setup / pattern</h3><p class='muted small'>Every trigger counts, so one bar can appear under two patterns. Small groups are noise; compare train vs test before trusting a pattern.</p>")
        label_rows = []
        for g in sorted(r["by_label"], key=lambda g: -g["all"]["trades"]):
            row = {"label": g["label"], **g["all"]}
            test = g.get("test") or {}
            row["test_trades"], row["test_exp"] = test.get("trades"), test.get("expectancy_r")
            label_rows.append(row)
        out.append(table(label_rows, STATS_COLUMNS + [("test_trades", "Test trades", "num0"), ("test_exp", "Test exp. R", "num2")]))

    out.append(
        "<h2>Read this before trusting the numbers</h2><ul class='muted'>"
        "<li><b>Survivorship bias.</b> The universe is today's Nifty 500. Stocks that left the index (often after falling) are missing, "
        "so every number here is somewhat optimistic.</li>"
        "<li><b>Train vs test.</b> Rules were tuned on the train period only. The test period is the closer guide to the future.</li>"
        "<li><b>Fills.</b> Entries at the next open plus slippage; if a bar hits both stop and target, the stop is assumed first. "
        "Circuit limits (can't sell at a lower circuit) are not modelled.</li>"
        "<li><b>Expectancy (R)</b> = average profit per trade in units of the initial risk. +0.10R means risking ₹1,000 earned ₹100 per trade on average.</li>"
        "</ul>"
    )
    return page("ApexEngine backtest", "".join(out))
