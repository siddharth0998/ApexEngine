"""`apex scan` on synthetic data: tables, ranking, market filter, reports,
and no look-ahead from the Python side."""

import copy
import dataclasses
import json

import pandas as pd

from apex.engine import build_market, to_epoch_ms
from apex.rules import Rules
from apex.scan import format_scan, rank_top_picks, run_scan, save_scan
from conftest import DOUBLE_BOTTOM, LOOSE_STRATEGY, index_bars, path, pattern_bars


def make_rules(*strategies) -> Rules:
    return Rules(patterns={}, strategies=list(strategies), backtest={})


def market(index_closes=None, n=79):
    bars = pd.concat(
        [
            pattern_bars("DB", path(DOUBLE_BOTTOM), spike=(68, 76)),
            pattern_bars("FLAT", [100.0] * n),
        ]
    )
    return build_market(bars, index_bars(index_closes or [1000.0 + i for i in range(n)]))


def test_scan_tables_and_report(settings):
    data = market()
    result = run_scan(settings, make_rules(LOOSE_STRATEGY), days=10, data=data)
    assert result.as_of == data.last_ts
    assert "DB" in set(result.signals["symbol"])
    assert result.top_picks.iloc[0]["symbol"] == "DB"
    assert result.market is None  # this strategy has no market filter

    text = format_scan(result, top_k=5)
    assert "TOP PICKS" in text and "DB" in text

    files = save_scan(result, settings, data)
    html = files["html"].read_text()
    assert "<svg" in html and "DB" in html and "double bottom" in html
    assert (settings.reports_dir / "scan_latest.html").exists()
    assert "double_bottom" in files["csv"].read_text()


def test_top_picks_prefer_the_main_strategy_and_reward_agreement():
    day = pd.Timestamp("2026-10-30").date()
    rows = [
        {"strategy": "main", "symbol": "A", "score": 60.0, "date": day},
        {"strategy": "other", "symbol": "A", "score": 70.0, "date": day},
        {"strategy": "third", "symbol": "A", "score": 50.0, "date": day},
        {"strategy": "other", "symbol": "B", "score": 95.0, "date": day},
    ]
    picks = rank_top_picks(pd.DataFrame(rows), "main", ["main", "other", "third"])
    assert list(picks["symbol"]) == ["A", "B"]  # A has a main-strategy signal
    a = picks.iloc[0]
    assert a["strategy"] == "main" and a["agree"] == 3
    assert a["pick_score"] == 60.0 + 2 * 3.0
    assert a["strategies"] == "main, other, third"


def test_weak_market_blocks_buys_but_shows_what_would_qualify(settings):
    falling = [1100.0 - 2 * i for i in range(79)]  # index below its moving average
    strategy = copy.deepcopy(LOOSE_STRATEGY)
    strategy["trend"]["index_above_sma"] = 20
    settings = dataclasses.replace(settings, scan=dataclasses.replace(settings.scan, strategies=("loose",), main_strategy="loose"))

    result = run_scan(settings, make_rules(strategy), days=10, data=market(falling))
    assert result.market_blocks_buys
    assert result.signals.empty and result.top_picks.empty
    assert "DB" in set(result.unfiltered_signals["symbol"])
    text = format_scan(result, top_k=5)
    assert "BLOCKS new buys" in text and "IGNORING THE MARKET FILTER" in text


def test_scan_on_truncated_data_matches_the_full_history():
    """No look-ahead: what the scan reports at day D must not change when
    later bars exist. Run the full history once, then cut the data at every
    day D and scan only D."""
    full = market()
    rules = make_rules(LOOSE_STRATEGY)
    everything = json.loads(full.market.scan("{}", rules.strategies_json(), 0))["strategies"][0]["signals"]
    days = full.trading_days()
    for day in days[40:]:
        cut = build_market(full.bars[full.bars["ts"] <= day], full.index_bars[full.index_bars["ts"] <= day])
        day_ms = int(to_epoch_ms(pd.Series([day]))[0])
        at_day = json.loads(cut.market.scan("{}", rules.strategies_json(), day_ms))["strategies"][0]["signals"]
        expected = [s for s in everything if s["ts"] == day_ms]
        key = lambda s: (s["symbol"], s["label"], round(s["plan"]["stop"], 6))  # noqa: E731
        assert sorted(map(key, at_day)) == sorted(map(key, expected)), day
