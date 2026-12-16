"""Telegram alerts, with a fake HTTP session (nothing leaves the machine)."""

import pandas as pd
import pytest

from apex.alerts import AlertError, TelegramCredentials, format_alert, read_env_file, send_telegram, telegram_credentials
from apex.engine import build_market
from apex.rules import Rules
from apex.scan import run_scan
from conftest import DOUBLE_BOTTOM, LOOSE_STRATEGY, index_bars, path, pattern_bars


class FakeResponse:
    def __init__(self, status_code, text="ok"):
        self.status_code, self.text = status_code, text


class FakeSession:
    def __init__(self, status_code=200, text="ok"):
        self.calls = []
        self.response = FakeResponse(status_code, text)

    def post(self, url, data, timeout):
        self.calls.append((url, data))
        return self.response


CREDENTIALS = TelegramCredentials(token="123:SECRET", chat_id="42")


def test_env_file_and_environment(tmp_path, monkeypatch):
    (tmp_path / ".env").write_text("# comment\nTELEGRAM_BOT_TOKEN='abc:def'\nTELEGRAM_CHAT_ID=99\n")
    assert read_env_file(tmp_path / ".env")["TELEGRAM_BOT_TOKEN"] == "abc:def"
    monkeypatch.delenv("TELEGRAM_BOT_TOKEN", raising=False)
    monkeypatch.delenv("TELEGRAM_CHAT_ID", raising=False)
    assert telegram_credentials(tmp_path) == TelegramCredentials("abc:def", "99")
    monkeypatch.setenv("TELEGRAM_CHAT_ID", "7")  # the environment wins
    assert telegram_credentials(tmp_path).chat_id == "7"
    assert telegram_credentials(tmp_path / "missing") is None  # token only in the .env we skipped


def test_alert_text_lists_the_picks(settings):
    bars = pd.concat([pattern_bars("DB", path(DOUBLE_BOTTOM), spike=(68, 76)), pattern_bars("FLAT", [100.0] * 79)])
    data = build_market(bars, index_bars([1000.0] * 79))
    result = run_scan(settings, Rules({}, [LOOSE_STRATEGY], {}), days=10, data=data)
    text = format_alert(result, top_k=3)
    assert "<b>DB</b>" in text and "stop" in text and len(text) <= 4096


def test_send_posts_html_message():
    session = FakeSession()
    send_telegram("hello", CREDENTIALS, session=session)
    url, data = session.calls[0]
    assert url.endswith("/bot123:SECRET/sendMessage")
    assert data["chat_id"] == "42" and data["parse_mode"] == "HTML"


def test_send_errors_do_not_leak_the_token():
    with pytest.raises(AlertError) as error:
        send_telegram("hello", CREDENTIALS, session=FakeSession(401, "Unauthorized"))
    assert "401" in str(error.value) and "SECRET" not in str(error.value)
