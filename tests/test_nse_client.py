"""NseClient: caching, 404 handling, retries. Uses a fake HTTP session."""

from datetime import date

import pytest
import requests

from apex.nse import NseClient, NseDownloadError

DAY = date(2026, 10, 30)
ZIP_BYTES = b"PK\x03\x04 pretend zip"


class FakeResponse:
    def __init__(self, status_code, content=b""):
        self.status_code = status_code
        self.content = content


class FakeSession:
    def __init__(self, responses):
        self.responses = list(responses)
        self.urls = []

    def get(self, url, timeout):
        self.urls.append(url)
        result = self.responses.pop(0)
        if isinstance(result, Exception):
            raise result
        return result


def client(settings, responses):
    session = FakeSession(responses)
    sleeps = []
    return NseClient(settings.nse, settings.raw_dir, session=session, sleep=sleeps.append), session, sleeps


def test_downloads_once_then_uses_cache(settings):
    nse, session, _ = client(settings, [FakeResponse(200, ZIP_BYTES)])
    assert nse.bhavcopy(DAY) == ZIP_BYTES
    assert nse.bhavcopy(DAY) == ZIP_BYTES  # second call: no request left in the fake, so must be cached
    assert session.urls == ["https://nsearchives.nseindia.com/content/cm/BhavCopy_NSE_CM_0_0_0_20261030_F_0000.csv.zip"]
    assert (settings.raw_dir / "bhavcopy" / "2026" / "BhavCopy_NSE_CM_0_0_0_20261030_F_0000.csv.zip").exists()


def test_404_means_no_file_and_is_not_cached(settings):
    nse, session, _ = client(settings, [FakeResponse(404), FakeResponse(404)])
    assert nse.bhavcopy(DAY) is None
    assert nse.bhavcopy(DAY) is None  # asked again: today's file may appear later
    assert len(session.urls) == 2


def test_retries_then_succeeds(settings):
    nse, session, sleeps = client(settings, [requests.ConnectionError("boom"), FakeResponse(503), FakeResponse(200, ZIP_BYTES)])
    assert nse.bhavcopy(DAY) == ZIP_BYTES
    assert len(session.urls) == 3
    assert len(sleeps) >= 2  # backed off between attempts


def test_html_instead_of_zip_is_an_error_not_cached(settings):
    page = FakeResponse(200, b"<!DOCTYPE html><html>Access denied</html>")
    nse, _, _ = client(settings, [page, page, page])
    with pytest.raises(NseDownloadError, match="web page"):
        nse.bhavcopy(DAY)
    assert not list(settings.raw_dir.rglob("*.zip"))


def test_polite_pause_between_requests(settings):
    nse, _, sleeps = client(settings, [FakeResponse(200, ZIP_BYTES), FakeResponse(200, ZIP_BYTES)])
    nse.bhavcopy(DAY)
    assert sleeps == []  # no wait before the very first request
    nse.bhavcopy(date(2026, 10, 29))
    assert len(sleeps) == 1 and settings.nse.min_delay_seconds <= sleeps[0] <= settings.nse.max_delay_seconds
