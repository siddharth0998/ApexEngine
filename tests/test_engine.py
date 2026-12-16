"""The compiled Rust module: importable, consistent with Python, and the
Market / indicator bindings behave."""

import json

import numpy as np
import pandas as pd
import pytest

from apex import _engine
from apex.engine import build_market, to_epoch_ms
from apex.models import Timeframe
from conftest import DOUBLE_BOTTOM, LOOSE_STRATEGY, index_bars, path, pattern_bars


def test_engine_reports_version():
    assert _engine.engine_version() == "0.1.0"


def test_rust_and_python_timeframes_match():
    assert _engine.timeframes() == [tf.value for tf in Timeframe]


def test_rust_errors_become_python_exceptions():
    assert _engine.parse_timeframe("MIN15") == "15m"
    with pytest.raises(ValueError, match="unknown timeframe"):
        _engine.parse_timeframe("2h")


def test_indicators_round_trip_numpy():
    values = np.array([1.0, 2.0, 3.0, 4.0, 5.0])
    np.testing.assert_allclose(_engine.sma(values, 3), [np.nan, np.nan, 2.0, 3.0, 4.0])
    middle, upper, lower, width = _engine.bollinger(values, 3, 2.0)
    assert len(middle) == len(upper) == len(lower) == len(width) == 5
    assert upper[-1] > middle[-1] > lower[-1]
    assert np.isnan(_engine.rsi(values, 14)).all()  # not enough data yet
    with pytest.raises(ValueError, match="same length"):
        _engine.atr(values, values[:3], values, 2)


def test_configs_are_checked_for_typos():
    _engine.validate_config("patterns", json.dumps({"double_bottom": {"min_rise_pct": 12}}))
    with pytest.raises(ValueError, match="unknown field `min_rise`"):
        _engine.validate_config("patterns", json.dumps({"double_bottom": {"min_rise": 12}}))
    defaults = json.loads(_engine.default_config("strategy"))
    assert defaults["plan"]["stop"] == "structure"


def test_market_rejects_bad_input():
    ts = np.array([1, 2], dtype=np.int64)
    prices = np.array([10.0, 10.0])
    empty_i, empty_f = np.empty(0, dtype=np.int64), np.empty(0)
    with pytest.raises(ValueError, match="offsets"):
        _engine.Market(["A"], np.array([0, 1], dtype=np.int64), ts, prices, prices, prices, prices, prices, empty_i, empty_f)
    unsorted = np.array([2, 1], dtype=np.int64)
    with pytest.raises(ValueError, match="A: timestamps not strictly increasing"):
        _engine.Market(["A"], np.array([0, 2], dtype=np.int64), unsorted, prices, prices, prices, prices, prices, empty_i, empty_f)


def test_market_scan_finds_a_double_bottom():
    bars = pd.concat(
        [
            pattern_bars("DB", path(DOUBLE_BOTTOM), spike=(68, 76)),
            pattern_bars("FLAT", [100.0] * 79),
        ]
    )
    data = build_market(bars, index_bars([1000.0] * 79))
    assert len(data.market) == 2 and data.market.symbols == ["DB", "FLAT"]

    report = json.loads(data.market.scan("{}", json.dumps([LOOSE_STRATEGY]), 0))
    signals = report["strategies"][0]["signals"]
    double_bottoms = [s for s in signals if s["label"] == "double_bottom"]
    assert [s["symbol"] for s in double_bottoms] == ["DB"]
    assert 70 <= double_bottoms[0]["bar"] <= 74
    # Bar numbers index into MarketData.symbol_bars().
    db = data.symbol_bars("DB")
    assert to_epoch_ms(db["ts"].iloc[[double_bottoms[0]["bar"]]])[0] == double_bottoms[0]["ts"]


def test_market_skips_invalid_rows_instead_of_failing():
    bars = pattern_bars("DB", path(DOUBLE_BOTTOM), spike=(68, 76))
    bars.loc[5, "high"] = bars.loc[5, "low"] - 1  # impossible bar
    data = build_market(bars, index_bars([1000.0] * 79))
    assert data.market.bars == len(bars) - 1
