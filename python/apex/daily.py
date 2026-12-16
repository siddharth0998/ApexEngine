"""`apex daily`: the once-a-day job: update -> scan -> report -> Telegram.

Meant for a scheduler that fires twice every weekday evening (19:15 and
21:15 IST). NSE usually publishes the bhavcopy between 18:00 and 20:00, so
the first run that finds today's data does the work; a later run that day
sees it's done and exits straight away.

Exit codes (useful in scheduler logs):
  0  done, or already done today, or a weekend
  2  done, but something needs a look (update error, Telegram failed)
  3  today's data isn't published yet (or it's a market holiday)
"""

from __future__ import annotations

import json
import logging
from dataclasses import dataclass, field
from datetime import date

from apex.alerts import AlertError, format_alert, send_telegram, telegram_credentials
from apex.config import Settings
from apex.dates import today_ist
from apex.engine import load_market
from apex.rules import load_rules
from apex.scan import ScanResult, run_scan, save_scan
from apex.update import run_update

log = logging.getLogger(__name__)

STATE_FILE = "daily.json"


@dataclass
class DailyOutcome:
    status: str  # done / already_done / weekend / no_data_yet
    exit_code: int
    messages: list[str] = field(default_factory=list)
    scan: ScanResult | None = None
    alert_sent: bool = False


def read_state(settings: Settings) -> dict:
    path = settings.state_dir / STATE_FILE
    return json.loads(path.read_text()) if path.exists() else {}


def write_state(settings: Settings, state: dict) -> None:
    settings.state_dir.mkdir(parents=True, exist_ok=True)
    path = settings.state_dir / STATE_FILE
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(state, indent=2, default=str))
    tmp.replace(path)


def run_daily(
    settings: Settings,
    today: date | None = None,
    force: bool = False,
    send_alert: bool = True,
    update=run_update,
    http_session=None,
) -> DailyOutcome:
    """`update` and `http_session` are injectable so tests stay offline."""
    today = today or today_ist()
    state = read_state(settings)
    if not force and state.get("last_success") == today.isoformat():
        return DailyOutcome("already_done", 0, [f"Already done for {today}"])
    if not force and today.weekday() >= 5:
        return DailyOutcome("weekend", 0, [f"{today:%A}: no trading"])

    outcome = DailyOutcome("done", 0)
    summary = update(settings, today=today)
    for error in summary.errors:
        outcome.messages.append(f"update error: {error}")
        outcome.exit_code = 2

    data = load_market(settings)
    if data.last_ts.date() < today and not force:
        return DailyOutcome(
            "no_data_yet", 3, outcome.messages + [f"No bars for {today} yet (latest {data.last_ts.date()}); try later"]
        )

    result = run_scan(settings, load_rules(settings), data=data)
    files = save_scan(result, settings, data)
    outcome.scan = result
    outcome.messages.append(f"{len(result.top_picks)} picks, report {files['html']}")

    if send_alert and settings.alerts.telegram:
        credentials = telegram_credentials(settings.root)
        if credentials is None:
            outcome.messages.append("Telegram not set up (TELEGRAM_BOT_TOKEN / TELEGRAM_CHAT_ID in .env): no alert sent")
        else:
            try:
                send_telegram(format_alert(result, settings.alerts.top_k, files["html"]), credentials, session=http_session)
                outcome.alert_sent = True
            except AlertError as error:
                outcome.messages.append(str(error))
                outcome.exit_code = 2

    write_state(
        settings,
        {
            "last_success": today.isoformat(),
            "as_of": result.as_of.date().isoformat(),
            "picks": result.top_picks["symbol"].head(settings.alerts.top_k).tolist(),
            "report": str(files["html"]),
            "alert_sent": outcome.alert_sent,
        },
    )
    return outcome
