"""Telegram alerts for the daily scan.

Setup (once):
  1. In Telegram, talk to @BotFather, send /newbot, and copy the token.
  2. Send any message to your new bot, then open
     https://api.telegram.org/bot<TOKEN>/getUpdates and copy "chat":{"id": ...}.
  3. Put both in the .env file at the project root (it is git-ignored):
         TELEGRAM_BOT_TOKEN=123456:ABC...
         TELEGRAM_CHAT_ID=123456789
"""

from __future__ import annotations

import html
import logging
import os
from dataclasses import dataclass
from pathlib import Path

import requests

log = logging.getLogger(__name__)

API_URL = "https://api.telegram.org/bot{token}/sendMessage"
MAX_MESSAGE_CHARS = 4096  # Telegram's limit


class AlertError(RuntimeError):
    pass


@dataclass(frozen=True)
class TelegramCredentials:
    token: str
    chat_id: str


def read_env_file(path: Path) -> dict[str, str]:
    """Parse simple KEY=value lines (# comments and quotes allowed)."""
    values: dict[str, str] = {}
    if not path.exists():
        return values
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, value = line.split("=", 1)
        values[key.strip()] = value.strip().strip("'\"")
    return values


def telegram_credentials(root: Path) -> TelegramCredentials | None:
    """From environment variables, else from <root>/.env. None if not set up."""
    file_values = read_env_file(root / ".env")
    token = os.environ.get("TELEGRAM_BOT_TOKEN") or file_values.get("TELEGRAM_BOT_TOKEN")
    chat_id = os.environ.get("TELEGRAM_CHAT_ID") or file_values.get("TELEGRAM_CHAT_ID")
    if not token or not chat_id:
        return None
    return TelegramCredentials(token=token, chat_id=chat_id)


def _num(value, digits=1) -> str:
    return "-" if value is None or value != value else f"{value:,.{digits}f}"


def format_alert(result, top_k: int, report_path: Path | None = None) -> str:
    """The scan as a short Telegram message (HTML formatting)."""
    e = html.escape
    lines = [f"<b>ApexEngine · {result.as_of:%a %d %b %Y}</b>"]
    if result.market is not None:
        lines.append(e(result.market.describe()) + (" ✅" if result.market.healthy else " ⚠️ no new buys"))
    picks = result.top_picks.head(top_k)
    if picks.empty:
        lines.append("No buy signals today.")
        extra = result.unfiltered_signals
        if result.market_blocks_buys and extra is not None and not extra.empty:
            names = ", ".join(e(s) for s in extra["symbol"].head(top_k))
            lines.append(f"Breaking out despite the weak market (not buys): {names}")
    else:
        lines.append(f"Top picks (buy at next open, {result.main_strategy} first):")
        for i, row in enumerate(picks.itertuples(), 1):
            setup = row.setup.replace("_", " ")
            agree = f" · {row.agree} strategies" if row.agree > 1 else ""
            lines.append(
                f"{i}. <b>{e(row.symbol)}</b> {e(setup)} · score {row.pick_score:.0f}{agree}\n"
                f"    close {_num(row.close, 2)} · stop {_num(row.stop, 2)} ({_num(row.risk_pct)}% risk) · vol {_num(row.volume_ratio)}×"
            )
    forming = result.forming[result.forming["strategy"] == result.main_strategy].head(top_k)
    if forming.empty and result.market_blocks_buys and result.unfiltered_forming is not None:
        forming = result.unfiltered_forming.head(top_k)
    if not forming.empty:
        lines.append("")
        lines.append("Watchlist (forming):")
        for row in forming.itertuples():
            lines.append(f"• {e(row.symbol)} {e(row.setup.replace('_', ' '))}: buy above {_num(row.breakout_level, 2)} ({_num(row.distance_pct)}%)")
    if report_path:
        lines.append("")
        lines.append(f"Full report with charts: {e(str(report_path))}")
    lines.append("<i>Research tool, not investment advice.</i>")
    text = "\n".join(lines)
    return text if len(text) <= MAX_MESSAGE_CHARS else text[: MAX_MESSAGE_CHARS - 20] + "\n…(truncated)"


def send_telegram(text: str, credentials: TelegramCredentials, session=None, timeout: float = 20) -> None:
    """Send one message. `session` is injectable so tests never hit the network."""
    session = session or requests.Session()
    try:
        response = session.post(
            API_URL.format(token=credentials.token),
            data={"chat_id": credentials.chat_id, "text": text, "parse_mode": "HTML", "disable_web_page_preview": "true"},
            timeout=timeout,
        )
    except requests.RequestException as error:
        raise AlertError(f"Telegram request failed: {error}") from None
    if response.status_code != 200:
        # Never log the token: it is part of the URL, not the response.
        raise AlertError(f"Telegram returned HTTP {response.status_code}: {response.text[:200]}")
    log.info("Telegram alert sent (%d chars)", len(text))
