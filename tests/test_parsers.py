"""Bhavcopy, index-close and constituents parsing."""

from datetime import date

import pandas as pd
import pytest

from apex.bhavcopy import BhavcopyFormatError, parse_bhavcopy
from apex.indices import parse_index_close
from apex.universe import parse_constituents
from conftest import bhavcopy_zip, index_close_csv

DAY = date(2026, 10, 30)


def test_bhavcopy_keeps_wanted_series_and_symbols():
    content = bhavcopy_zip(
        DAY,
        [
            ("INFY", "EQ", 1149.1, 1185.0, 1147.9, 1185.0, 1146.5, 13030713),
            ("HFCL", "BE", 70.0, 72.0, 69.0, 71.5, 70.2, 500000),
            ("SMALLCO", "SM", 10, 11, 9, 10.5, 10, 100),       # SME series: dropped
            ("NOTINDEX", "EQ", 50, 51, 49, 50.5, 50, 1000),    # not in universe: dropped
            ("INFY", "GB", 1, 1, 1, 1, 1, 1),                  # other series of same name: dropped
        ],
    )
    bars = parse_bhavcopy(content, series=["EQ", "BE"], universe={"INFY": "INEINFY", "HFCL": "INEHFCL", "TCS": "INETCS"})

    assert sorted(bars["symbol"]) == ["HFCL", "INFY"]
    infy = bars[bars["symbol"] == "INFY"].iloc[0]
    assert (infy["open"], infy["high"], infy["low"], infy["close"]) == (1149.1, 1185.0, 1147.9, 1185.0)
    assert infy["volume"] == 13030713
    assert infy["prev_close"] == 1146.5
    assert infy["source"] == "nse_bhavcopy"
    # Daily bars are stamped at 00:00 IST of the trading date.
    assert infy["ts"] == pd.Timestamp("2026-10-30", tz="Asia/Kolkata")
    assert bars[bars["symbol"] == "HFCL"].iloc[0]["series"] == "BE"


def test_bhavcopy_prefers_first_series_if_a_symbol_appears_twice():
    content = bhavcopy_zip(DAY, [("ABC", "BE", 1, 2, 1, 1.5, 1, 10), ("ABC", "EQ", 5, 6, 4, 5.5, 5, 20)])
    bars = parse_bhavcopy(content, series=["EQ", "BE"], universe={"ABC": "INEABC"})
    assert len(bars) == 1 and bars.iloc[0]["close"] == 5.5


def test_bhavcopy_matches_renamed_symbols_by_isin():
    content = bhavcopy_zip(
        DAY,
        [
            ("ICICIPRULI", "EQ", 448, 450, 442, 443.8, 444, 100, "INE726G01019"),  # old symbol, same ISIN
            ("SPLITCO", "EQ", 50, 51, 49, 50, 100, 100, "INENEWISIN"),          # split: new ISIN, same symbol
        ],
    )
    universe = {"ICICILIFE": "INE726G01019", "SPLITCO": "INEOLDISIN"}
    bars = parse_bhavcopy(content, series=["EQ"], universe=universe)
    assert dict(zip(bars["symbol"], bars["nse_symbol"])) == {"ICICILIFE": "ICICIPRULI", "SPLITCO": "SPLITCO"}


def test_bhavcopy_with_changed_format_raises_clear_error():
    import io
    import zipfile

    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        archive.writestr("x.csv", "SYMBOL,SERIES,CLOSE\nINFY,EQ,100\n")
    with pytest.raises(BhavcopyFormatError, match="missing columns"):
        parse_bhavcopy(buffer.getvalue(), ["EQ"], {"INFY": "INEINFY"})


def test_index_close_finds_the_benchmark_row():
    bars = parse_index_close(index_close_csv(DAY, 21895.9), "Nifty 500", "NIFTY500")
    assert len(bars) == 1
    row = bars.iloc[0]
    assert row["symbol"] == "NIFTY500" and row["close"] == 21895.9
    assert row["volume"] == 0  # index volume units differ between sources, so it isn't stored
    assert row["ts"] == pd.Timestamp("2026-10-30", tz="Asia/Kolkata")


def test_index_close_missing_index_gives_empty_table():
    assert parse_index_close(index_close_csv(DAY, 100.0, name="Nifty 50 Only"), "Nifty 500", "NIFTY500").empty


def test_constituents_drop_dummy_placeholders():
    csv = (
        "Company Name,Industry,Symbol,Series,ISIN Code\n"
        "ABB India Ltd.,Capital Goods,ABB,EQ,INE117A01022\n"
        "Dummy Hexaware,Dummy,DUMMYHEG,EQ,INE000000000\n"
        " Infosys Ltd. ,IT, INFY ,EQ,INE009A01021\n"
    ).encode()
    table = parse_constituents(csv)
    assert list(table["symbol"]) == ["ABB", "INFY"]  # whitespace stripped too
    assert list(table.columns) == ["company", "industry", "symbol", "series", "isin"]


def test_tracked_universe_skips_untracked_series(settings):
    from apex.universe import load_tracked_universe

    settings.universe_dir.mkdir(parents=True)
    (settings.universe_dir / "nifty500_2026-10-01.csv").write_text(
        "Company Name,Industry,Symbol,Series,ISIN Code\n"
        "Tata Consultancy,IT,TCS,EQ,INE467B01029\n"
        "HFCL Ltd.,Telecom,HFCL,BE,INE548A01028\n"
        "Embassy REIT,Realty,EMBASSY,RR,INE041025011\n"
    )
    assert list(load_tracked_universe(settings, refresh=False)["symbol"]) == ["HFCL", "TCS"]
