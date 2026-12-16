"""End-to-end `update` and `backfill` runs with fake NSE and Yahoo sources.

Story (October 2026):
  * Stored history ends Wed 21st.
  * Thu 22nd: normal day. NEWCO (just joined the index) appears.
  * Fri 23rd: holiday, NSE has no file.
  * Mon 26th: BONUSCO goes ex-bonus 1:1 and Yahoo already has adjusted
    history. LAGCO splits 1:2 but Yahoo hasn't adjusted yet.
"""

from datetime import date, timedelta

import pandas as pd
import pytest

from apex.backfill import run_backfill
from apex.models import Timeframe
from apex.store import BarStore, merge_bars
from apex.update import run_update
from conftest import FakeNse, FakeYahoo, bhavcopy_zip, index_close_csv, make_bars

HISTORY_DAYS = [date(2026, 10, 19), date(2026, 10, 20), date(2026, 10, 21)]
THU, FRI, MON = date(2026, 10, 22), date(2026, 10, 23), date(2026, 10, 26)
SAT, SUN = date(2026, 10, 24), date(2026, 10, 25)
UNIVERSE = ["BONUSCO", "LAGCO", "NEWCO", "STALECO", "TCS"]


def write_universe(settings, symbols):
    settings.universe_dir.mkdir(parents=True, exist_ok=True)
    lines = ["Company Name,Industry,Symbol,Series,ISIN Code"] + [f"{s} Ltd,X,{s},EQ,INE{s}" for s in symbols]
    (settings.universe_dir / "nifty500_2026-10-01.csv").write_text("\n".join(lines) + "\n")


@pytest.fixture
def world(settings):
    write_universe(settings, UNIVERSE)
    stored = merge_bars(
        make_bars("TCS", HISTORY_DAYS, [98.0, 99.0, 100.0]),
        make_bars("BONUSCO", HISTORY_DAYS, [100.0, 100.0, 100.0]),
        make_bars("LAGCO", HISTORY_DAYS, [40.0, 40.0, 40.0]),
        make_bars("STALECO", HISTORY_DAYS[:2], [10.0, 10.0]),  # missing the 21st
    )
    BarStore(settings.bars_file(Timeframe.DAILY)).save(stored)
    BarStore(settings.index_bars_file(Timeframe.DAILY)).save(make_bars("NIFTY500", HISTORY_DAYS, [21000.0] * 3))

    nse = FakeNse(
        bhavcopies={
            THU: bhavcopy_zip(THU, [
                ("TCS", "EQ", 100, 102, 99, 101, 100.0, 5000),
                ("BONUSCO", "EQ", 100, 101, 99, 100, 100.0, 3000),
                ("LAGCO", "EQ", 40, 41, 39, 40, 40.0, 2000),
                ("STALECO", "EQ", 10, 11, 10, 10.6, 10.3, 100),   # 3% move since its last stored bar
                ("NEWCO", "EQ", 30, 31, 29, 30, 29.5, 700),
            ]),
            MON: bhavcopy_zip(MON, [
                ("TCS", "EQ", 101, 103, 100, 102, 101.0, 5000),
                ("BONUSCO", "EQ", 50, 52, 49, 51, 50.0, 6000),   # ex-bonus: NSE halves prev close
                ("LAGCO", "EQ", 20, 21, 19, 20, 20.0, 4000),     # ex-split
                ("STALECO", "EQ", 10.6, 11, 10, 10.7, 10.6, 100),
                ("NEWCO", "EQ", 30, 31, 29, 31, 30.0, 700),
            ]),
        },
        index_files={THU: index_close_csv(THU, 21100.0), MON: index_close_csv(MON, 21200.0)},
    )
    yahoo = FakeYahoo({
        "BONUSCO": make_bars("BONUSCO", HISTORY_DAYS + [THU], [50.0] * 4),  # already bonus-adjusted
        "LAGCO": make_bars("LAGCO", HISTORY_DAYS + [THU], [40.0] * 4),      # not adjusted yet
        "NEWCO": make_bars("NEWCO", HISTORY_DAYS, [28.0, 29.0, 29.5]),
        # STALECO: Yahoo has nothing
    })
    return settings, nse, yahoo


def closes(settings, symbol):
    bars = BarStore(settings.bars_file(Timeframe.DAILY)).load()
    one = bars[bars["symbol"] == symbol]
    return dict(zip(one["ts"].dt.date, one["close"]))


def test_update_end_to_end(world):
    settings, nse, yahoo = world
    summary = run_update(settings, refresh_universe=False, nse=nse, fetch_history=yahoo, today=MON)

    assert summary.days_added == [THU, MON]
    assert summary.days_without_file == [FRI, SAT, SUN]  # holiday and weekend skipped, not an error
    assert summary.errors == []
    assert summary.new_symbols == ["NEWCO"]

    actions = {(r["symbol"], r["trade_date"]): r["action"] for r in summary.corporate_actions}
    assert actions == {
        ("BONUSCO", "2026-10-26"): "refetched_yahoo",
        ("LAGCO", "2026-10-26"): "self_adjusted",
        ("STALECO", "2026-10-22"): "gap_unresolved",
    }

    # BONUSCO: everything before the ex-date is now on the new (halved) scale.
    assert closes(settings, "BONUSCO") == {d: 50.0 for d in HISTORY_DAYS + [THU]} | {MON: 51.0}
    # LAGCO: we scaled it ourselves by NSE's ratio (20/40).
    assert closes(settings, "LAGCO") == {d: 20.0 for d in HISTORY_DAYS + [THU]} | {MON: 20.0}
    # STALECO: a gap is NOT a corporate action, so its prices are left alone.
    assert closes(settings, "STALECO")[HISTORY_DAYS[0]] == 10.0
    # NEWCO got its Yahoo history plus the two bhavcopy days.
    assert sorted(closes(settings, "NEWCO")) == HISTORY_DAYS + [THU, MON]
    # TCS: plain append.
    assert closes(settings, "TCS")[MON] == 102.0

    index = BarStore(settings.index_bars_file(Timeframe.DAILY)).load()
    assert list(index["ts"].dt.date) == HISTORY_DAYS + [THU, MON]

    log = pd.read_csv(settings.logs_dir / "corporate_actions.csv")
    assert len(log) == 3

    # Running again changes nothing.
    again = run_update(settings, refresh_universe=False, nse=nse, fetch_history=yahoo, today=MON)
    assert again.days_added == [] and again.bars_added == 0


def test_reprocessing_a_range_is_idempotent_and_keeps_prices_consistent(world):
    settings, nse, yahoo = world
    run_update(settings, refresh_universe=False, nse=nse, fetch_history=yahoo, today=MON)
    before = BarStore(settings.bars_file(Timeframe.DAILY)).load()

    run_update(settings, start=THU, refresh_universe=False, nse=nse, fetch_history=yahoo, today=MON)
    after = BarStore(settings.bars_file(Timeframe.DAILY)).load()

    key = ["symbol", "ts", "close"]
    pd.testing.assert_frame_equal(before[key], after[key])


def test_failed_download_stops_without_leaving_a_gap(world):
    settings, nse, yahoo = world
    nse.failing = {FRI}  # a real error (not a 404) on Friday
    summary = run_update(settings, refresh_universe=False, nse=nse, fetch_history=yahoo, today=MON)

    assert summary.days_added == [THU]
    assert len(summary.errors) == 1
    assert MON not in nse.requested  # stopped at Friday
    # The next run resumes from Friday.
    nse.failing = set()
    resumed = run_update(settings, refresh_universe=False, nse=nse, fetch_history=yahoo, today=MON)
    assert resumed.first_day == FRI and resumed.days_added == [MON]


def test_update_requires_backfill_first(settings):
    write_universe(settings, ["TCS"])
    with pytest.raises(RuntimeError, match="backfill"):
        run_update(settings, refresh_universe=False, nse=FakeNse({}), fetch_history=FakeYahoo({}), today=MON)


def test_backfill_replaces_history_and_reports_failures(settings):
    write_universe(settings, ["TCS", "INFY", "GONE"])
    days = [date(2026, 1, 1) + timedelta(days=i) for i in range(5)]
    BarStore(settings.bars_file(Timeframe.DAILY)).save(make_bars("TCS", [date(2020, 1, 1)], [1.0]))
    yahoo = FakeYahoo({
        "TCS": make_bars("TCS", days, [10.0] * 5),
        "INFY": make_bars("INFY", days, [20.0] * 5),
        "NIFTY500": make_bars("NIFTY500", days, [21000.0] * 5),
    })
    summary = run_backfill(
        settings, start=date(2026, 1, 1), end=date(2026, 1, 10), refresh_universe=False, fetch_history=yahoo
    )

    assert summary.saved == 2 and summary.failed == ["GONE"]
    assert summary.index_rows == 5
    assert sorted(closes(settings, "TCS")) == days  # the old 2020 bar was replaced


def test_weekend_session_is_picked_up(world):
    """A Sunday session (Diwali Muhurat) is stored, not mistaken for corporate actions."""
    settings, nse, yahoo = world
    nse.bhavcopies[SUN] = bhavcopy_zip(SUN, [
        ("TCS", "EQ", 101, 102, 100, 101.5, 101.0, 900),
        ("BONUSCO", "EQ", 100, 101, 99, 100, 100.0, 500),
        ("LAGCO", "EQ", 40, 41, 39, 40, 40.0, 400),
        ("STALECO", "EQ", 10.6, 10.7, 10.5, 10.6, 10.6, 50),
        ("NEWCO", "EQ", 30, 31, 29, 30, 30.0, 100),
    ])
    summary = run_update(settings, refresh_universe=False, nse=nse, fetch_history=yahoo, today=SUN)

    assert summary.days_added == [THU, SUN]
    assert closes(settings, "TCS")[SUN] == 101.5


def test_many_mismatches_stop_the_update(world, monkeypatch):
    """When most stocks disagree with our last close, a session is missing: store nothing from that day."""
    monkeypatch.setattr("apex.update.MISSED_SESSION_MIN_STOCKS", 2)
    settings, nse, yahoo = world
    summary = run_update(settings, refresh_universe=False, nse=nse, fetch_history=yahoo, today=MON)

    assert summary.days_added == [THU]  # Monday has 2/5 mismatches
    assert len(summary.errors) == 1 and "session is probably missing" in summary.errors[0]
    assert summary.corporate_actions == [r for r in summary.corporate_actions if r["trade_date"] != "2026-10-26"]
    assert closes(settings, "LAGCO")[THU] == 40.0  # not rescaled
