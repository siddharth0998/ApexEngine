"""Small date helpers. NSE runs on Indian Standard Time (UTC+5:30, no DST)."""

from __future__ import annotations

from datetime import date, datetime, timedelta
from zoneinfo import ZoneInfo

import pandas as pd

from apex.models import IST

IST_ZONE = ZoneInfo(IST)


def today_ist() -> date:
    return datetime.now(IST_ZONE).date()


def weekdays_between(start: date, end: date) -> list[date]:
    """Every Monday-Friday from start to end, both included.

    NSE holidays aren't removed here. A holiday simply has no bhavcopy file,
    and the update step skips it.
    """
    days = []
    day = start
    while day <= end:
        if day.weekday() < 5:  # 0 = Monday ... 4 = Friday
            days.append(day)
        day += timedelta(days=1)
    return days


def days_between(start: date, end: date) -> list[date]:
    """Every calendar day from start to end, both included.

    Weekends are kept because NSE sometimes trades on them (Diwali Muhurat
    sessions, e.g. Sunday 2026-11-08). A day with no session simply has no
    bhavcopy file, and the update step skips it.
    """
    return [start + timedelta(days=i) for i in range((end - start).days + 1)]


def ist_midnight(day: date) -> pd.Timestamp:
    """The timestamp of a daily bar for `day`: 00:00 IST."""
    return pd.Timestamp(day).tz_localize(IST)
