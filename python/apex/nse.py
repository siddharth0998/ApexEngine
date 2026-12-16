"""Polite downloader for NSE's public archive (nsearchives.nseindia.com).

* Sends browser-like headers (NSE rejects obvious bots).
* Pauses a random 2-4 s (configurable) between real requests.
* Caches every downloaded file under data/raw/, so each file is fetched once.
* Returns None for HTTP 404: NSE publishes no file on weekends and holidays,
  and today's file only appears in the evening. That's not an error.
"""

from __future__ import annotations

import logging
import random
import time
from datetime import date
from pathlib import Path

import requests

from apex.config import NseSettings

log = logging.getLogger(__name__)


class NseDownloadError(RuntimeError):
    """A file could not be downloaded even after retries (not a plain 404)."""


class NseClient:
    def __init__(self, settings: NseSettings, raw_dir: Path, session=None, sleep=time.sleep):
        # `session` and `sleep` can be swapped out in tests, so no real
        # network calls or real waiting happen there.
        self.settings = settings
        self.raw_dir = raw_dir
        self.session = session or self._browser_like_session()
        self._sleep = sleep
        self._has_made_request = False

    # --- Public: one method per kind of file ---

    def bhavcopy(self, day: date) -> bytes | None:
        """The UDiFF CM bhavcopy zip for `day`, or None if NSE has no file."""
        url = self.settings.bhavcopy_url.format(yyyymmdd=day.strftime("%Y%m%d"))
        return self._get(url, self._cache_path("bhavcopy", day, url), expect_zip=True)

    def index_close(self, day: date) -> bytes | None:
        """The all-indices closing values CSV for `day`, or None if NSE has no file."""
        url = self.settings.index_close_url.format(ddmmyyyy=day.strftime("%d%m%Y"))
        return self._get(url, self._cache_path("indices", day, url), expect_zip=False)

    # --- Internals ---

    def _browser_like_session(self) -> requests.Session:
        session = requests.Session()
        session.headers.update(
            {
                "User-Agent": self.settings.user_agent,
                "Accept": "*/*",
                "Accept-Language": "en-US,en;q=0.9",
                "Referer": "https://www.nseindia.com/",
            }
        )
        return session

    def _cache_path(self, kind: str, day: date, url: str) -> Path:
        file_name = url.rsplit("/", 1)[-1]
        return self.raw_dir / kind / f"{day:%Y}" / file_name

    def _get(self, url: str, cache_path: Path, expect_zip: bool) -> bytes | None:
        if cache_path.exists():
            return cache_path.read_bytes()

        problem = "no attempts made"
        for attempt in range(1, self.settings.max_retries + 1):
            self._polite_pause()
            try:
                response = self.session.get(url, timeout=self.settings.timeout_seconds)
            except requests.RequestException as exc:
                problem = f"{type(exc).__name__}: {exc}"
            else:
                if response.status_code == 404:
                    return None
                if response.status_code == 200 and _looks_like_expected_file(response.content, expect_zip):
                    _write_file_atomically(cache_path, response.content)
                    log.debug("Downloaded %s (%d bytes)", url, len(response.content))
                    return response.content
                if response.status_code == 200:
                    problem = "got a web page instead of the file (blocked?)"
                else:
                    problem = f"HTTP {response.status_code}"

            log.warning("NSE download attempt %d/%d failed (%s): %s", attempt, self.settings.max_retries, problem, url)
            self._sleep(5 * attempt)  # back off a little more after each failure

        raise NseDownloadError(f"Could not download {url}: {problem}")

    def _polite_pause(self) -> None:
        if self._has_made_request:
            self._sleep(random.uniform(self.settings.min_delay_seconds, self.settings.max_delay_seconds))
        self._has_made_request = True


def _looks_like_expected_file(content: bytes, expect_zip: bool) -> bool:
    if expect_zip:
        return content[:2] == b"PK"  # every zip file starts with these two bytes
    return len(content) > 0 and not content.lstrip()[:1] == b"<"  # "<" = an HTML page


def _write_file_atomically(path: Path, content: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(path.name + ".part")
    temporary.write_bytes(content)
    temporary.replace(path)
