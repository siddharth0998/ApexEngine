"""Everything the chart page shows for one stock, as JSON-ready dicts.

Patterns are always found on DAILY bars, the only rules the backtest has
tested, and then drawn on whichever timeframe is being viewed. A breakout on
Wednesday 5 Nov shows on the weekly bar that starts Monday 3 Nov.

Chart times are 'YYYY-MM-DD' strings: the trading date of a daily bar, or
the first trading day of a weekly/monthly bar.
"""

from __future__ import annotations

import json
import logging
import threading
from dataclasses import dataclass
from datetime import date

import numpy as np
import pandas as pd

from apex import _engine
from apex.config import Settings
from apex.engine import MarketData, from_epoch_ms, load_market, to_epoch_ms
from apex.models import Timeframe
from apex.rules import Rules, load_rules
from apex.universe import latest_snapshot, parse_constituents

log = logging.getLogger(__name__)

# Chart timeframes, all built from daily bars: name -> pandas period code.
TIMEFRAMES = {"1D": None, "1W": "W", "1M": "M"}

CRORE = 1e7


class UnknownSymbol(KeyError):
    pass


# --- Timeframes ---------------------------------------------------------------


def bar_times(ts: pd.Series, timeframe: str) -> np.ndarray:
    """For each daily bar, the time of the chart bar it belongs to: the day
    itself on 1D, else the first trading day of its week or month."""
    days = ts.dt.tz_localize(None).dt.normalize()  # 00:00 IST -> plain date
    code = TIMEFRAMES[timeframe]
    if code is not None:
        days = days.groupby(days.dt.to_period(code)).transform("min")
    return days.dt.strftime("%Y-%m-%d").to_numpy()


def group_bounds(times: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
    """First and last row of each run of equal `times` (rows sorted by time)."""
    starts = np.flatnonzero(np.r_[True, times[1:] != times[:-1]])
    ends = np.r_[starts[1:] - 1, len(times) - 1]
    return starts, ends


def resample(bars: pd.DataFrame, times: np.ndarray) -> list[dict]:
    """Daily bars -> one OHLCV bar per distinct time.

    `np.maximum.reduceat(high, starts)` takes the max of each slice
    high[starts[k]:starts[k+1]], i.e. the week's/month's high, in one call.
    """
    if len(bars) == 0:
        return []
    starts, ends = group_bounds(times)
    high = np.maximum.reduceat(bars["high"].to_numpy(float), starts)
    low = np.minimum.reduceat(bars["low"].to_numpy(float), starts)
    volume = np.add.reduceat(bars["volume"].to_numpy(np.int64), starts)
    opens, closes = bars["open"].to_numpy(float)[starts], bars["close"].to_numpy(float)[ends]
    return [
        {"time": times[s], "open": round(o, 2), "high": round(h, 2), "low": round(lo, 2), "close": round(c, 2), "volume": int(v)}
        for s, o, h, lo, c, v in zip(starts, opens.tolist(), high.tolist(), low.tolist(), closes.tolist(), volume)
    ]


# --- Strategy filters, recomputed per stock -------------------------------------


def effective_strategy(raw: dict) -> dict:
    """A strategy YAML dict with every missing key filled from the engine defaults."""

    def merge(base: dict, extra: dict) -> dict:
        out = dict(base)
        for key, value in extra.items():
            nested = isinstance(value, dict) and isinstance(base.get(key), dict)
            out[key] = merge(base[key], value) if nested else value
        return out

    return merge(json.loads(_engine.default_config("strategy")), raw)


def _sma(values: np.ndarray, period: int) -> np.ndarray:
    return _engine.sma(np.ascontiguousarray(values, dtype=np.float64), period)


def _pct_change(values: np.ndarray, period: int) -> np.ndarray:
    previous = pd.Series(values).shift(period).to_numpy()
    return (values / previous - 1) * 100


def daily_columns(bars: pd.DataFrame, index_bars: pd.DataFrame, cfg: dict) -> pd.DataFrame:
    """The numbers behind the strategy's filters, for every daily bar.

    Mirrors crates/apex-core/src/strategy.rs (Columns): same averages, same
    "52-week high" (all bars so far for a stock with less than a year), and
    the index aligned to the stock's dates before its average is taken.
    """
    trend, ranking = cfg["trend"], cfg["ranking"]
    close, high = bars["close"].to_numpy(float), bars["high"].to_numpy(float)
    if len(index_bars):
        index_close = pd.merge_asof(bars[["ts"]], index_bars[["ts", "close"]], on="ts")["close"].to_numpy(float)
    else:
        index_close = np.full(len(bars), np.nan)

    cols = pd.DataFrame(index=bars.index)
    if trend["close_above_sma"]:
        cols["trend_sma"] = _sma(close, trend["close_above_sma"])
    cols["fast_sma"] = _sma(close, trend["fast_sma"])
    cols["slow_sma"] = _sma(close, trend["slow_sma"])
    cols["recent_high"] = pd.Series(high).rolling(trend["high_lookback_bars"], min_periods=1).max().to_numpy()
    cols["recent_low"] = bars["low"].rolling(trend["high_lookback_bars"], min_periods=1).min().to_numpy()
    cols["avg_value"] = _sma(close * bars["volume"].to_numpy(float), cfg["tradability"]["avg_value_bars"])
    cols["index"] = index_close
    if trend["index_above_sma"]:
        cols["index_sma"] = _sma(index_close, trend["index_above_sma"])
    cols["atr"] = _engine.atr(high, bars["low"].to_numpy(float), close, cfg["plan"]["atr_bars"])
    for name, period in [("rs_short", ranking["rs_short_bars"]), ("rs_long", ranking["rs_long_bars"])]:
        cols[name] = _pct_change(close, period) - _pct_change(index_close, period)
    return cols


def _num(value, digits: int = 2):
    """Round for JSON; NaN/inf -> None (JSON has no NaN)."""
    if value is None or not np.isfinite(value):
        return None
    return round(float(value), digits)


def _pct(a, b):
    return (a / b - 1) * 100 if b else np.nan


def _target(m: dict):
    """Measured move: breakout level + pattern height. Line patterns
    (e.g. a trendline) have no height, so no target."""
    return _num(m["breakout_level"] + m["height"]) if m["height"] > 0 else None


def filter_checks(bars: pd.DataFrame, cols: pd.DataFrame, t: int, cfg: dict) -> list[dict]:
    """Each rule of the strategy's layers 1-2 at daily bar t: pass/fail and why.
    A comparison with a missing value (not enough history) fails, as in Rust."""
    trend, tradable = cfg["trend"], cfg["tradability"]
    row, close = cols.iloc[t], float(bars["close"].iloc[t])
    checks = []

    def add(group: str, name: str, ok: bool, detail: str) -> None:
        checks.append({"group": group, "name": name, "ok": bool(ok), "detail": detail})

    need = tradable["min_avg_traded_value"]
    add(
        "tradable",
        "Enough trading",
        row["avg_value"] >= need,
        f"₹{row['avg_value'] / CRORE:,.1f} cr/day (need ₹{need / CRORE:,.0f} cr)",
    )
    add("tradable", "Price", close >= tradable["min_price"], f"₹{close:,.2f} (need ≥ ₹{tradable['min_price']:,.0f})")
    if tradable["skip_circuit_locked"]:
        locked = bars["high"].iloc[t] == bars["low"].iloc[t]
        add("tradable", "Not circuit-locked", not locked, "stuck at the circuit limit" if locked else "normal trading")

    if trend["close_above_sma"]:
        n = trend["close_above_sma"]
        add("trend", f"Above {n}-day average", close > row["trend_sma"], f"{_pct(close, row['trend_sma']):+.1f}% vs SMA{n}")
    if trend["require_fast_above_slow"]:
        fast, slow = trend["fast_sma"], trend["slow_sma"]
        add(
            "trend",
            f"SMA{fast} above SMA{slow}",
            row["fast_sma"] > row["slow_sma"],
            f"{_pct(row['fast_sma'], row['slow_sma']):+.1f}%",
        )
    if trend["max_pct_below_high"] is not None:
        limit = trend["max_pct_below_high"]
        below = -_pct(close, row["recent_high"])
        add(
            "trend",
            "Near 52-week high",
            close >= row["recent_high"] * (1 - limit / 100),
            f"{below:.1f}% below the high (max {limit:.0f}%)",
        )
    if trend["index_above_sma"]:
        n = trend["index_above_sma"]
        add(
            "market",
            f"Nifty 500 above its {n}-day average",
            row["index"] > row["index_sma"],
            f"{_pct(row['index'], row['index_sma']):+.1f}%",
        )
    return checks


# --- The service ----------------------------------------------------------------


def account(rules: Rules) -> dict:
    """Capital, risk per trade and Indian charges from config/backtest.yaml
    (engine defaults for keys left out), for the chart's position tool."""
    defaults = json.loads(_engine.default_config("backtest"))
    portfolio = defaults["portfolio"] | rules.backtest.get("portfolio", {})
    return {
        "capital": portfolio["initial_capital"],
        "risk_pct": portfolio["risk_per_trade_pct"],
        "max_position_pct": portfolio["max_position_pct"],
        "costs": defaults["costs"] | rules.backtest.get("costs", {}),
    }



@dataclass
class Loaded:
    """Everything computed once per data load (a few hundred ms)."""

    data: MarketData
    rules: Rules
    main: str  # main strategy name
    cfg: dict  # main strategy, defaults filled in
    signals: dict  # (symbol, ts_ms) -> {strategy name: signal}
    trades: dict  # (symbol, signal_ts) -> main strategy's simulated trade
    names: dict  # symbol -> (company, industry)


class ChartService:
    """Loads the market once and answers chart requests. It reloads by itself
    when `apex update` rewrites the bar files or a YAML config changes."""

    def __init__(self, settings: Settings, loader=load_market):
        self.settings = settings
        self.loader = loader
        self._lock = threading.Lock()
        self._stamp: float | None = None
        self._loaded: Loaded | None = None
        self._patterns: dict[str, dict] = {}

    # Loading

    def _files_stamp(self) -> float:
        paths = [self.settings.bars_file(Timeframe.DAILY), self.settings.index_bars_file(Timeframe.DAILY)]
        paths += list(self.settings.config_dir.rglob("*.yaml"))
        return max((p.stat().st_mtime for p in paths if p.exists()), default=0.0)

    def loaded(self) -> Loaded:
        with self._lock:
            stamp = self._files_stamp()
            if self._loaded is None or stamp != self._stamp:
                self._loaded = self._load()
                self._patterns = {}
                self._stamp = stamp
            return self._loaded

    def _load(self) -> Loaded:
        data = self.loader(self.settings)
        rules = load_rules(self.settings)
        main = self.settings.scan.main_strategy
        main_rules = load_rules(self.settings, [main])

        # Every signal of every strategy over the whole history, so each
        # breakout can say which strategies took it.
        scan = json.loads(data.market.scan(rules.patterns_json(), rules.strategies_json(), 0))
        signals: dict = {}
        for strategy in scan["strategies"]:
            for s in strategy["signals"]:
                signals.setdefault((s["symbol"], s["ts"]), {})[strategy["name"]] = s

        # What actually happened after each main-strategy signal.
        result = json.loads(
            data.market.backtest(main_rules.patterns_json(), main_rules.strategies_json(), main_rules.backtest_json())
        )[0]
        trades = {(t["symbol"], t["signal_ts"]): t for t in result["trades"]}

        names = {}
        snapshot = latest_snapshot(self.settings.universe_dir)
        if snapshot is not None:
            table = parse_constituents(snapshot.read_bytes())
            names = dict(zip(table["symbol"], zip(table["company"], table["industry"])))

        log.info("Chart data loaded: %d stocks to %s", len(data.market), data.last_ts.date())
        return Loaded(data, rules, main, effective_strategy(main_rules.strategies[0]), signals, trades, names)

    def _patterns_of(self, loaded: Loaded, symbol: str) -> dict:
        if symbol not in self._patterns:
            self._patterns[symbol] = json.loads(loaded.data.market.patterns(symbol, loaded.rules.patterns_json(), 0))
        return self._patterns[symbol]

    # Requests

    def symbols(self) -> dict:
        loaded = self.loaded()
        rows = []
        for symbol in sorted(loaded.data.starts):
            company, industry = loaded.names.get(symbol, ("", ""))
            rows.append({"symbol": symbol, "name": company, "industry": industry})
        return {
            "symbols": rows,
            "data_until": loaded.data.last_ts.date().isoformat(),
            "main_strategy": loaded.main,
            "account": account(loaded.rules),
        }

    def has_symbol(self, symbol: str) -> bool:
        return symbol.upper() in self.loaded().data.starts

    def chart(self, symbol: str, timeframe: str = "1D", start: date | None = None, end: date | None = None) -> dict:
        loaded = self.loaded()
        symbol = symbol.upper()
        if symbol not in loaded.data.starts:
            raise UnknownSymbol(symbol)
        bars = loaded.data.symbol_bars(symbol)
        cols = daily_columns(bars, loaded.data.index_bars, loaded.cfg)
        times = bar_times(bars["ts"], timeframe)
        days = bars["ts"].dt.strftime("%Y-%m-%d").to_numpy()
        ts_ms = to_epoch_ms(bars["ts"])

        in_range = np.ones(len(bars), dtype=bool)
        if start is not None:
            in_range &= days >= start.isoformat()
        if end is not None:
            in_range &= days <= end.isoformat()
        rows = np.flatnonzero(in_range)

        chart_bars, averages = [], {"fast": [], "slow": []}
        if len(rows):
            chart_bars = resample(bars.iloc[rows], times[rows])
            # A weekly/monthly bar shows the daily average as of its last day.
            _, ends = group_bounds(times[rows])
            for key, column in [("fast", "fast_sma"), ("slow", "slow_sma")]:
                values = cols[column].to_numpy()[rows[ends]]
                averages[key] = [
                    {"time": times[rows[e]], "value": round(float(v), 2)} for e, v in zip(ends, values) if np.isfinite(v)
                ]

        found = self._patterns_of(loaded, symbol)
        context = _Context(loaded, symbol, bars, cols, times, days, ts_ms)
        breakouts = [context.breakout(m) for m in found["breakouts"] if in_range[m["bar"]]]
        last = len(bars) - 1
        forming = [context.forming(m) for m in found["forming"]] if end is None or days[last] <= end.isoformat() else []

        return {
            "symbol": symbol,
            "name": loaded.names.get(symbol, ("", ""))[0],
            "industry": loaded.names.get(symbol, ("", ""))[1],
            "timeframe": timeframe,
            "main_strategy": loaded.main,
            "bars": chart_bars,
            "sma": {
                "fast": {"period": loaded.cfg["trend"]["fast_sma"], "points": averages["fast"]},
                "slow": {"period": loaded.cfg["trend"]["slow_sma"], "points": averages["slow"]},
            },
            "breakouts": breakouts,
            "forming": forming,
            "now": context.now(),
            "market": market_status(loaded),
        }


def market_status(loaded: Loaded) -> dict | None:
    index = loaded.data.index_bars
    period = loaded.cfg["trend"]["index_above_sma"] or 50
    if len(index) < period:
        return None
    close = index["close"].to_numpy(float)
    average = _sma(close, period)[-1]
    return {
        "date": index["ts"].iloc[-1].date().isoformat(),
        "close": _num(close[-1]),
        "sma_period": period,
        "sma": _num(average),
        "pct_vs_sma": _num(_pct(close[-1], average)),
        "healthy": bool(close[-1] > average),
        "filter_on": bool(loaded.cfg["trend"]["index_above_sma"]),
    }


@dataclass
class _Context:
    """One stock's data, shared by the per-pattern helpers below."""

    loaded: Loaded
    symbol: str
    bars: pd.DataFrame
    cols: pd.DataFrame
    times: np.ndarray  # chart time of each daily bar
    days: np.ndarray  # 'YYYY-MM-DD' of each daily bar
    ts_ms: np.ndarray

    def geometry(self, points) -> list[dict]:
        """Engine (bar, price) pairs -> chart points. On weekly/monthly charts
        several swing points can fall in one bar: keep the last of them."""
        out: list[dict] = []
        for bar, price in points:
            point = {"time": self.times[int(bar)], "value": round(price, 2)}
            if out and out[-1]["time"] == point["time"]:
                out[-1] = point
            else:
                out.append(point)
        return out if len(out) >= 2 else []

    def _day_time(self, ms: int) -> tuple[str, str]:
        day = from_epoch_ms(ms).strftime("%Y-%m-%d")
        i = int(np.searchsorted(self.days, day))
        return day, (self.times[i] if i < len(self.days) and self.days[i] == day else day)

    def breakout(self, m: dict) -> dict:
        t = m["bar"]
        found_by = self.loaded.signals.get((self.symbol, int(self.ts_ms[t])), {})
        strategies = [
            name for name, s in found_by.items() if any(trigger["label"] == m["kind"] for trigger in s["triggers"])
        ]
        main = found_by.get(self.loaded.main) if self.loaded.main in strategies else None

        signal, outcome = None, None
        if main is not None:
            plan = main["plan"]
            signal = {
                "score": _num(main["score"], 0),
                "scores": {k: _num(v, 0) for k, v in main["scores"].items()},
                "stop": _num(plan["stop"]),
                "stop_method": plan["stop_method"],
                "risk_pct": _num(plan["risk_pct"], 1),
                "measured_target": _num(plan["measured_target"]),
                "rs_short": _num(main["rs_short"], 1),
                "rs_long": _num(main["rs_long"], 1),
            }
            trade = self.loaded.trades.get((self.symbol, int(self.ts_ms[t])))
            if trade is not None:
                entry_day, entry_time = self._day_time(trade["entry_ts"])
                exit_day, exit_time = self._day_time(trade["exit_ts"])
                outcome = {
                    "entry_date": entry_day,
                    "entry_time": entry_time,
                    "entry_price": _num(trade["entry_price"]),
                    "exit_date": exit_day,
                    "exit_time": exit_time,
                    "exit_price": _num(trade["exit_price"]),
                    "exit_reason": trade["exit_reason"],
                    "bars_held": trade["bars_held"],
                    "return_pct": _num(trade["net_return_pct"], 1),
                    "r_multiple": _num(trade["r_multiple"], 2),
                }

        return {
            "id": f"b{t}-{m['kind']}",
            "status": "breakout",
            "kind": m["kind"],
            "date": self.days[t],
            "time": self.times[t],
            "start_time": self.times[m["start"]],
            "close": _num(self.bars["close"].iloc[t]),
            "level": _num(m["breakout_level"]),
            "protective_low": _num(m["protective_low"]),
            "target": _target(m),
            "quality": _num(m["quality"], 0),
            "volume_ratio": _num(m["volume_ratio"], 1),
            "strategies": strategies,
            "signal": signal,
            "outcome": outcome,
            "checks": filter_checks(self.bars, self.cols, t, self.loaded.cfg),
            "points": self.geometry(m["points"]),
            "line": self.geometry(m["line"]),
        }

    def forming(self, m: dict) -> dict:
        t = m["bar"]
        return {
            "id": f"f{t}-{m['kind']}",
            "status": "forming",
            "kind": m["kind"],
            "date": self.days[t],
            "time": self.times[t],
            "start_time": self.times[m["start"]],
            "close": _num(self.bars["close"].iloc[t]),
            "level": _num(m["breakout_level"]),
            "protective_low": _num(m["protective_low"]),
            "target": _target(m),
            "quality": _num(m["quality"], 0),
            "distance_pct": _num(m["distance_pct"], 1),
            "points": self.geometry(m["points"]),
            "line": self.geometry(m["line"]),
        }

    def now(self) -> dict:
        """The stock as of the latest stored day."""
        t = len(self.bars) - 1
        close = self.bars["close"].to_numpy(float)
        row = self.cols.iloc[t]
        checks = filter_checks(self.bars, self.cols, t, self.loaded.cfg)
        today = self.loaded.signals.get((self.symbol, int(self.ts_ms[t])), {})

        def ret(n: int):
            return _num(_pct(close[t], close[t - n]), 1) if t >= n else None

        return {
            "date": self.days[t],
            "close": _num(close[t]),
            "change_pct": _num(_pct(close[t], close[t - 1]), 2) if t else None,
            "high_52w": _num(row["recent_high"]),
            "low_52w": _num(row["recent_low"]),
            "from_high_pct": _num(_pct(close[t], row["recent_high"]), 1),
            "fast_sma": _num(row["fast_sma"]),
            "slow_sma": _num(row["slow_sma"]),
            "atr": _num(row["atr"]),
            "atr_pct": _num(row["atr"] / close[t] * 100, 1),
            "avg_value_cr": _num(row["avg_value"] / CRORE, 1),
            "rs_short": _num(row["rs_short"], 1),
            "rs_long": _num(row["rs_long"], 1),
            "returns": {"1M": ret(21), "3M": ret(63), "6M": ret(126), "1Y": ret(252)},
            "checks": checks,
            "passes_filters": all(c["ok"] for c in checks),
            "signals_today": [
                {"strategy": name, "label": s["label"], "score": _num(s["score"], 0), "stop": _num(s["plan"]["stop"])}
                for name, s in today.items()
            ],
        }
