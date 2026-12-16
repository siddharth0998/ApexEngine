"""Parquet storage and bar-table helpers."""

from datetime import date

import pandas as pd

from apex.corporate_actions import find_price_mismatches, scale_history
from apex.dates import ist_midnight, weekdays_between
from apex.models import to_daily_ts
from apex.store import BarStore, last_close_by_symbol, merge_bars, replace_history
from conftest import make_bars

D1, D2, D3 = date(2026, 10, 28), date(2026, 10, 29), date(2026, 10, 30)


def test_save_and_load_round_trip_keeps_types(tmp_path):
    store = BarStore(tmp_path / "bars" / "daily.parquet")
    assert store.load().empty  # no file yet

    bars = merge_bars(make_bars("TCS", [D1, D2], [100.0, 101.0]), make_bars("INFY", [D1], [50.0]))
    store.save(bars)
    loaded = store.load()

    pd.testing.assert_frame_equal(loaded, bars)
    assert str(loaded["ts"].dt.tz) == "Asia/Kolkata"
    assert loaded["volume"].dtype == "int64"
    assert list(loaded["symbol"]) == ["INFY", "TCS", "TCS"]  # sorted by symbol, then time
    assert not (tmp_path / "bars" / "daily.parquet.tmp").exists()


def test_merge_later_table_wins_on_same_symbol_and_day():
    old = make_bars("TCS", [D1, D2], [100.0, 101.0], source="yahoo")
    new = make_bars("TCS", [D2, D3], [999.0, 102.0], source="nse_bhavcopy")
    merged = merge_bars(old, new)
    assert list(merged["close"]) == [100.0, 999.0, 102.0]
    assert list(merged["source"]) == ["yahoo", "nse_bhavcopy", "nse_bhavcopy"]


def test_replace_history_only_before_cutoff():
    bars = merge_bars(make_bars("TCS", [D1, D2, D3], [100.0, 101.0, 50.0]), make_bars("INFY", [D1], [10.0]))
    refetched = make_bars("TCS", [D1, D2, D3], [50.0, 50.5, 7777.0])
    result = replace_history(bars, "TCS", refetched, before=ist_midnight(D3))
    tcs = result[result["symbol"] == "TCS"]
    assert list(tcs["close"]) == [50.0, 50.5, 50.0]  # D3 kept from the original
    assert list(result[result["symbol"] == "INFY"]["close"]) == [10.0]  # other symbols untouched


def test_last_close_by_symbol_respects_cutoff():
    bars = merge_bars(make_bars("TCS", [D1, D2, D3], [1.0, 2.0, 3.0]), make_bars("INFY", [D1], [9.0]))
    assert last_close_by_symbol(bars) == {"TCS": 3.0, "INFY": 9.0}
    assert last_close_by_symbol(bars, before=ist_midnight(D3)) == {"TCS": 2.0, "INFY": 9.0}


def test_price_mismatch_detection_uses_tolerance():
    day = make_bars("TCS", [D3], [100.0]).assign(prev_close=[100.4])
    assert find_price_mismatches(day, {"TCS": 100.0}, tolerance_pct=0.5) == []
    day = day.assign(prev_close=[50.0])  # 1:1 bonus: NSE halves the previous close
    [mismatch] = find_price_mismatches(day, {"TCS": 100.0}, tolerance_pct=0.5)
    assert mismatch.ratio == 0.5 and mismatch.trade_date == D3
    # Symbols we've never seen are not "mismatches" (they're new).
    assert find_price_mismatches(day, {}, tolerance_pct=0.5) == []


def test_scale_history_adjusts_prices_and_volume_before_cutoff():
    bars = make_bars("TCS", [D1, D2, D3], [100.0, 100.0, 50.0])
    scaled = scale_history(bars, "TCS", ist_midnight(D3), factor=0.5)
    assert list(scaled["close"]) == [50.0, 50.0, 50.0]
    assert list(scaled["volume"]) == [2000, 2000, 1000]


def test_weekdays_and_daily_timestamps():
    assert weekdays_between(date(2026, 10, 30), date(2026, 11, 2)) == [date(2026, 10, 30), date(2026, 11, 2)]
    # A UTC timestamp late in the evening is already the next day in IST.
    ts = to_daily_ts(pd.DatetimeIndex(["2026-10-29 20:00"], tz="UTC"))
    assert ts[0] == pd.Timestamp("2026-10-30", tz="Asia/Kolkata")
