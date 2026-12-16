"""`apex daily`: runs once per trading day, waits for data, sends the alert."""

import dataclasses
from datetime import date

import pandas as pd

from apex.daily import read_state, run_daily
from apex.models import Timeframe
from apex.store import BarStore
from apex.update import UpdateSummary
from conftest import DOUBLE_BOTTOM, LOOSE_STRATEGY, index_bars, path, pattern_bars


def setup_project(settings, tmp_path):
    """Settings pointing at a temp project with one loose strategy and stored bars."""
    root = tmp_path / "project"
    (root / "config" / "strategies").mkdir(parents=True)
    for name in ["patterns.yaml", "backtest.yaml"]:
        (root / "config" / name).write_text((settings.config_dir / name).read_text())
    import yaml

    (root / "config" / "strategies" / "loose.yaml").write_text(yaml.safe_dump(LOOSE_STRATEGY))
    scan = dataclasses.replace(settings.scan, strategies=("loose",), main_strategy="loose")
    settings = dataclasses.replace(settings, root=root, scan=scan)

    closes = path(DOUBLE_BOTTOM)
    bars = pattern_bars("DB", closes, spike=(68, 76), start="2026-07-01")
    BarStore(settings.bars_file(Timeframe.DAILY)).save(bars)
    BarStore(settings.index_bars_file(Timeframe.DAILY)).save(index_bars([1000.0] * len(closes), start="2026-07-01"))
    return settings, bars["ts"].max().date()


def no_update(settings, today):
    return UpdateSummary(first_day=today, last_day=today)


class FakeSession:
    def __init__(self):
        self.messages = []

    def post(self, url, data, timeout):
        self.messages.append(data["text"])
        return type("R", (), {"status_code": 200, "text": "ok"})()


def test_runs_once_per_day_and_sends_the_alert(settings, tmp_path, monkeypatch):
    settings, last_day = setup_project(settings, tmp_path)
    monkeypatch.setenv("TELEGRAM_BOT_TOKEN", "1:x")
    monkeypatch.setenv("TELEGRAM_CHAT_ID", "5")
    session = FakeSession()

    outcome = run_daily(settings, today=last_day, update=no_update, http_session=session)
    assert (outcome.status, outcome.exit_code, outcome.alert_sent) == ("done", 0, True)
    assert "ApexEngine" in session.messages[0]
    assert read_state(settings)["last_success"] == last_day.isoformat()
    assert (settings.reports_dir / f"scan_{last_day}.html").exists()

    again = run_daily(settings, today=last_day, update=no_update, http_session=session)
    assert again.status == "already_done" and len(session.messages) == 1


def test_waits_when_todays_data_is_not_published(settings, tmp_path):
    settings, last_day = setup_project(settings, tmp_path)
    tomorrow = last_day + pd.Timedelta(days=1)
    while tomorrow.weekday() >= 5:
        tomorrow += pd.Timedelta(days=1)
    outcome = run_daily(settings, today=tomorrow, update=no_update, send_alert=False)
    assert (outcome.status, outcome.exit_code) == ("no_data_yet", 3)
    assert read_state(settings) == {}


def test_weekends_are_skipped(settings, tmp_path):
    settings, _ = setup_project(settings, tmp_path)
    outcome = run_daily(settings, today=date(2026, 10, 31), update=no_update)  # a Saturday
    assert (outcome.status, outcome.exit_code) == ("weekend", 0)


def test_missing_telegram_setup_is_reported_not_fatal(settings, tmp_path, monkeypatch):
    settings, last_day = setup_project(settings, tmp_path)
    monkeypatch.delenv("TELEGRAM_BOT_TOKEN", raising=False)
    monkeypatch.delenv("TELEGRAM_CHAT_ID", raising=False)
    outcome = run_daily(settings, today=last_day, update=no_update)
    assert outcome.exit_code == 0 and not outcome.alert_sent
    assert any("Telegram not set up" in m for m in outcome.messages)
