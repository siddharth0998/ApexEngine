"""`apex backtest` wrapper: runs the engine, writes the report and trades CSV."""

import pandas as pd

from apex.backtest import BacktestRun, format_backtest, save_backtest, trades_table
from apex.engine import build_market
from apex.rules import Rules, date_to_ts
from conftest import DOUBLE_BOTTOM, LOOSE_STRATEGY, index_bars, path, pattern_bars


def run(settings):
    # The double bottom, then 60 more bars drifting up so the trade closes.
    closes = path(DOUBLE_BOTTOM + [(140, 150.0)])
    bars = pd.concat([pattern_bars("DB", closes, spike=(68, 76)), pattern_bars("FLAT", [100.0] * len(closes))])
    data = build_market(bars, index_bars([1000.0 + i for i in range(len(closes))]))
    strategy = {**LOOSE_STRATEGY, "plan": {"exit": "target", "target_r": 1.0, "max_risk_pct": 30}}
    rules = Rules(patterns={}, strategies=[strategy], backtest={"split_ts": date_to_ts("2024-04-01")})
    import json

    results = json.loads(data.market.backtest("{}", rules.strategies_json(), rules.backtest_json()))
    return BacktestRun(results=results, rules=rules, data=data)


def test_backtest_results_and_files(settings):
    bt = run(settings)
    result = bt.results[0]
    assert result["strategy"] == "loose"
    assert result["summary"]["all"]["trades"] >= 1
    assert {"train", "test"} <= set(result["summary"])
    assert any(g["label"] == "double_bottom" for g in result["by_label"])
    assert result["portfolio"]["equity_curve"][0][1] == 1_000_000

    trades = trades_table(bt)
    first = trades[trades["label"] == "double_bottom"].iloc[0]
    assert first["exit_reason"] in ("target", "gap_target")
    assert first["entry_date"] > first["signal_date"]  # always the next bar

    text = format_backtest(bt)
    assert "loose" in text and "Survivorship" in text

    files = save_backtest(bt, settings)
    assert "<svg" in files["html"].read_text()
    assert "double_bottom" in files["trades"].read_text()
