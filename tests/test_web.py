"""`apex web`: timeframes, the chart data, and the HTTP API, on synthetic bars."""

import dataclasses
import os

import pandas as pd
import pytest
import yaml
from fastapi.testclient import TestClient

from apex.engine import build_market
from apex.web.server import create_app
from apex.web.service import ChartService, bar_times, resample
from conftest import DOUBLE_BOTTOM, LOOSE_STRATEGY, index_bars, path, pattern_bars


def market():
    bars = pd.concat([pattern_bars("DB", path(DOUBLE_BOTTOM), spike=(68, 76)), pattern_bars("FLAT", [100.0] * 79)])
    return build_market(bars, index_bars([1000.0 + i for i in range(79)]))


def loose_project(settings, tmp_path):
    """Settings for a temp project whose main strategy has every filter off."""
    root = tmp_path / "project"
    (root / "config" / "strategies").mkdir(parents=True)
    for name in ["patterns.yaml", "backtest.yaml"]:
        (root / "config" / name).write_text((settings.config_dir / name).read_text())
    (root / "config" / "strategies" / "loose.yaml").write_text(yaml.safe_dump(LOOSE_STRATEGY))
    scan = dataclasses.replace(settings.scan, strategies=("loose",), main_strategy="loose")
    return dataclasses.replace(settings, root=root, scan=scan)


def test_weekly_and_monthly_bars_aggregate_the_days():
    bars = pattern_bars("X", [100.0 + i for i in range(10)], start="2026-10-26")  # Mon 26 Oct .. Fri 6 Nov
    weekly = resample(bars, bar_times(bars["ts"], "1W"))
    assert [b["time"] for b in weekly] == ["2026-10-26", "2026-11-02"]
    first = weekly[0]
    week = bars.iloc[:5]
    assert first["open"] == round(week["open"].iloc[0], 2) and first["close"] == round(week["close"].iloc[-1], 2)
    assert first["high"] == round(week["high"].max(), 2) and first["low"] == round(week["low"].min(), 2)
    assert first["volume"] == week["volume"].sum()

    monthly = bar_times(bars["ts"], "1M")
    assert list(dict.fromkeys(monthly)) == ["2026-10-26", "2026-11-02"]  # first trading day of each month
    assert list(bar_times(bars["ts"], "1D")[:2]) == ["2026-10-26", "2026-10-27"]


def test_breakout_that_fails_the_filters_explains_why(settings):
    data = market()
    service = ChartService(settings, loader=lambda s: data)  # repo rules: chart_breakout is strict
    chart = service.chart("db")
    assert chart["symbol"] == "DB" and len(chart["bars"]) == 79
    (breakout,) = [b for b in chart["breakouts"] if b["kind"] == "double_bottom"]
    assert breakout["signal"] is None and breakout["outcome"] is None
    failed = {c["name"] for c in breakout["checks"] if not c["ok"]}
    assert "SMA50 above SMA200" in failed  # only 79 bars of history: no 200-day average yet
    assert len(breakout["points"]) >= 3 and breakout["line"][0]["value"] == breakout["level"]

    weekly = service.chart("DB", "1W")
    (wb,) = [b for b in weekly["breakouts"] if b["kind"] == "double_bottom"]
    assert pd.Timestamp(wb["time"]).weekday() == 0  # drawn on the week's first day
    assert wb["date"] == breakout["date"]


def test_breakout_taken_by_the_main_strategy_has_its_trade(settings, tmp_path):
    data = market()
    service = ChartService(loose_project(settings, tmp_path), loader=lambda s: data)
    (breakout,) = [b for b in service.chart("DB")["breakouts"] if b["kind"] == "double_bottom"]
    assert breakout["strategies"] == ["loose"]
    assert breakout["signal"]["stop"] < breakout["level"]
    outcome = breakout["outcome"]
    assert outcome["entry_date"] > breakout["date"]  # bought at the next open


def test_date_range_and_forming(settings):
    service = ChartService(settings, loader=lambda s: market())
    first = service.chart("DB")["bars"][0]["time"]
    narrowed = service.chart("DB", start=pd.Timestamp(first).date() + pd.Timedelta(days=28), end=None)
    assert narrowed["bars"][0]["time"] > first
    early = service.chart("DB", end=pd.Timestamp(first).date() + pd.Timedelta(days=20))
    assert early["breakouts"] == [] and early["forming"] == []


def test_reloads_when_a_config_file_changes(settings, tmp_path):
    settings = loose_project(settings, tmp_path)
    loads = []
    service = ChartService(settings, loader=lambda s: loads.append(1) or market())
    service.symbols()
    service.symbols()
    assert len(loads) == 1
    config = settings.strategies_dir / "loose.yaml"
    stat = config.stat()
    os.utime(config, (stat.st_atime, stat.st_mtime + 10))
    service.symbols()
    assert len(loads) == 2


@pytest.fixture
def client(settings):
    return TestClient(create_app(ChartService(settings, loader=lambda s: market())))


def test_api(client):
    assert "ApexEngine" in client.get("/").text
    assert client.get("/static/vendor/lightweight-charts.standalone.production.js").status_code == 200
    assert client.get("/static/app.js").headers["cache-control"] == "no-cache"  # page updates show on reload

    symbols = client.get("/api/symbols").json()
    assert [s["symbol"] for s in symbols["symbols"]] == ["DB", "FLAT"]
    assert symbols["main_strategy"] == "chart_breakout"

    chart = client.get("/api/chart", params={"symbol": "db", "tf": "1W"}).json()
    assert chart["timeframe"] == "1W" and chart["bars"]

    assert client.get("/api/chart", params={"symbol": "NOPE"}).status_code == 404
    assert client.get("/api/chart", params={"symbol": "DB", "tf": "1h"}).status_code == 422
    assert client.get("/api/chart", params={"symbol": "DB", "start": "not-a-date"}).status_code == 422


def test_drawings_are_saved_per_stock(client, settings):
    assert client.get("/api/drawings/db").json() == {"symbol": "DB", "drawings": []}

    fib = {"id": "f1", "type": "fib", "a": {"t": "2026-01-05", "p": 90.0}, "b": {"t": "2026-02-02", "p": 120.0}}
    assert client.put("/api/drawings/db", json={"drawings": [fib]}).json() == {"symbol": "DB", "saved": 1}
    assert client.get("/api/drawings/DB").json()["drawings"] == [fib]
    assert (settings.drawings_dir / "DB.json").exists()
    assert client.get("/api/drawings/FLAT").json()["drawings"] == []  # other stocks unaffected

    assert client.put("/api/drawings/DB", json={"drawings": []}).status_code == 200
    assert not (settings.drawings_dir / "DB.json").exists()  # nothing left: file removed


def test_drawings_reject_bad_requests(client):
    assert client.get("/api/drawings/NOPE").status_code == 404
    assert client.put("/api/drawings/NOPE", json={"drawings": []}).status_code == 404
    assert client.put("/api/drawings/DB", json={"drawings": "x"}).status_code == 422
    too_many = [{"id": str(i)} for i in range(501)]
    assert client.put("/api/drawings/DB", json={"drawings": too_many}).status_code == 422
    huge = [{"id": "x", "note": "y" * 600_000}]
    assert client.put("/api/drawings/DB", json={"drawings": huge}).status_code == 413


def test_symbols_include_the_account_for_position_sizing(client):
    account = client.get("/api/symbols").json()["account"]
    assert account["capital"] > 0 and account["risk_pct"] > 0 and account["max_position_pct"] > 0
    assert account["costs"]["stt_pct"] == 0.1
