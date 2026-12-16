"""`apex backtest`: simulate every historical signal of each strategy.

All the work happens in Rust (`Market.backtest`): per-trade simulation with
Indian charges, stats per strategy and per pattern, and a model portfolio.
This module adds the console summary, the trades CSV and the HTML report.
"""

from __future__ import annotations

import json
import logging
from dataclasses import dataclass, field
from datetime import date
from pathlib import Path

import pandas as pd

from apex import _engine
from apex.config import Settings
from apex.engine import MarketData, from_epoch_ms, load_market, to_epoch_ms
from apex.rules import Rules, load_rules

log = logging.getLogger(__name__)


@dataclass
class BacktestRun:
    results: list[dict]
    rules: Rules
    data: MarketData
    files: dict[str, Path] = field(default_factory=dict)

    def index_curve(self) -> list[tuple[int, float]]:
        """The benchmark's closes over the same period, for comparison."""
        index = self.data.index_bars
        start_ts = self.rules.backtest.get("start_ts")
        if start_ts is not None:
            index = index[to_epoch_ms(index["ts"]) >= start_ts]
        return list(zip(to_epoch_ms(index["ts"]).tolist(), index["close"].tolist()))


def run_backtest(
    settings: Settings,
    strategies: list[str] | None = None,
    start: date | None = None,
    split: date | None = None,
    data: MarketData | None = None,
) -> BacktestRun:
    rules = load_rules(settings, strategies, start=start, split=split)
    data = data or load_market(settings)
    results = json.loads(data.market.backtest(rules.patterns_json(), rules.strategies_json(), rules.backtest_json()))
    return BacktestRun(results=results, rules=rules, data=data)


def trades_table(run: BacktestRun) -> pd.DataFrame:
    rows = []
    for r in run.results:
        for t in r["trades"]:
            rows.append(
                {
                    "strategy": r["strategy"],
                    **t,
                    "signal_date": from_epoch_ms(t["signal_ts"]).date(),
                    "entry_date": from_epoch_ms(t["entry_ts"]).date(),
                    "exit_date": from_epoch_ms(t["exit_ts"]).date(),
                }
            )
    table = pd.DataFrame(rows)
    if table.empty:
        return table
    return table.drop(columns=["signal_ts", "entry_ts", "exit_ts"])


def format_backtest(run: BacktestRun) -> str:
    split_ts = run.rules.backtest.get("split_ts")
    split = from_epoch_ms(split_ts).date() if split_ts else None
    lines = [f"Backtest of {len(run.data.market)} stocks, {run.data.bars['ts'].min().date()} -> {run.data.last_ts.date()}"]
    if split:
        lines.append(f"train = trades entered before {split}, test = from {split} on (rules were tuned on train only)")
    lines.append("")
    header = f"{'strategy':24} {'part':5} {'trades':>6} {'win%':>5} {'avg%':>6} {'PF':>5} {'expR':>5}"
    lines.append(header + f"   {'CAGR%':>6} {'maxDD%':>6} {'taken':>5}")
    for r in run.results:
        p = r["portfolio"]
        for i, part in enumerate(["all", "train", "test"]):
            s = r["summary"].get(part)
            if not s:
                continue
            pf = f"{s['profit_factor']:.2f}" if s["profit_factor"] is not None else "inf"
            line = f"{r['strategy'] if i == 0 else '':24} {part:5} {s['trades']:6} {s['win_rate_pct']:5.1f} {s['avg_return_pct']:6.2f} {pf:>5} {s['expectancy_r']:5.2f}"
            if i == 0:
                line += f"   {p['cagr_pct']:6.1f} {p['max_drawdown_pct']:6.1f} {p['trades_taken']:5}"
            lines.append(line)
    curve = run.index_curve()
    if len(curve) > 1:
        years = (curve[-1][0] - curve[0][0]) / (365.25 * 86_400_000)
        cagr = ((curve[-1][1] / curve[0][1]) ** (1 / years) - 1) * 100
        lines.append(f"{'Nifty 500 buy & hold':24} {'':5} {'':6} {'':5} {'':6} {'':>5} {'':5}   {cagr:6.1f}")
    lines.append("")
    lines.append("PF = profit factor, expR = average profit per trade in units of risk, CAGR/maxDD = model portfolio.")
    for warning in dict.fromkeys(w for r in run.results for w in r["warnings"]):
        lines.append(f"Note: {warning}")
    return "\n".join(lines)


def save_backtest(run: BacktestRun, settings: Settings) -> dict[str, Path]:
    from apex.report import backtest_report_html

    settings.reports_dir.mkdir(parents=True, exist_ok=True)
    stamp = run.data.last_ts.date().isoformat()
    trades_path = settings.reports_dir / f"backtest_{stamp}_trades.csv"
    trades_table(run).to_csv(trades_path, index=False, float_format="%.4f")
    # Any key missing from backtest.yaml took the engine's default.
    portfolio = json.loads(_engine.default_config("backtest"))["portfolio"] | run.rules.backtest.get("portfolio", {})
    split_ts = run.rules.backtest.get("split_ts")
    meta = {
        "stocks": len(run.data.market),
        "first_day": run.data.bars["ts"].min().date(),
        "last_day": run.data.last_ts.date(),
        "split": from_epoch_ms(split_ts).date() if split_ts else None,
        "capital": portfolio["initial_capital"],
        "risk_pct": portfolio["risk_per_trade_pct"],
        "max_positions": portfolio["max_positions"],
    }
    html_path = settings.reports_dir / f"backtest_{stamp}.html"
    html_path.write_text(backtest_report_html(run.results, run.index_curve(), meta))
    run.files = {"html": html_path, "trades": trades_path}
    return run.files
