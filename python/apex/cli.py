"""Command-line interface: `apex <command>`.

    apex info        engine version and what data is stored
    apex universe    refresh the Nifty 500 constituents list
    apex backfill    download years of daily history from Yahoo
    apex update      add the latest days from NSE's bhavcopy
    apex scan        today's ranked picks from every strategy (+ HTML report)
    apex backtest    simulate every historical signal (+ HTML report)
    apex patterns    every pattern the engine sees in one stock (+ chart)
    apex web         interactive charts in the browser (search, timeframe, breakouts)
    apex daily       update -> scan -> report -> Telegram, once per day
    apex telegram-test   send a test message to check the bot setup
    apex config      show every available setting with its default
    apex bench       time each stage of the pipeline

Every run is logged to data/logs/apex.log with its duration.
"""

from __future__ import annotations

import argparse
import logging
import sys
import time
from datetime import date
from pathlib import Path

from apex import yahoo
from apex.config import Settings, load_settings
from apex.log import setup_logging
from apex.models import Timeframe

log = logging.getLogger("apex")


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    settings = load_settings(args.config)
    setup_logging(settings.logs_dir, verbose=args.verbose)
    yahoo.configure_yfinance(settings.cache_dir)

    started = time.perf_counter()
    log.info("=== apex %s started ===", args.command)
    try:
        exit_code = args.handler(settings, args)
    except Exception:
        log.exception("apex %s failed", args.command)
        exit_code = 1
    log.info("=== apex %s finished in %.1fs (exit code %d) ===", args.command, time.perf_counter() - started, exit_code)
    return exit_code


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="apex", description="Nifty 500 screener and backtester")
    parser.add_argument("--config", type=Path, help="path to settings.yaml (default: config/settings.yaml)")
    parser.add_argument("-v", "--verbose", action="store_true", help="debug logging")
    commands = parser.add_subparsers(dest="command", required=True)

    info = commands.add_parser("info", help="show engine version and stored data")
    info.set_defaults(handler=cmd_info)

    universe = commands.add_parser("universe", help="refresh the Nifty 500 constituents list")
    universe.set_defaults(handler=cmd_universe)

    backfill = commands.add_parser("backfill", help="download daily history from Yahoo Finance")
    backfill.add_argument("--start", type=date.fromisoformat, help="first date, YYYY-MM-DD (default from settings)")
    backfill.add_argument("--end", type=date.fromisoformat, help="stop BEFORE this date (default: today)")
    backfill.add_argument("--symbols", nargs="+", help="only these NSE symbols (default: whole universe)")
    backfill.add_argument("--no-index", action="store_true", help="skip the benchmark index")
    backfill.set_defaults(handler=cmd_backfill)

    update = commands.add_parser("update", help="add the latest days from NSE's bhavcopy")
    update.add_argument("--from", dest="start", type=date.fromisoformat, help="re-process from this date up to today")
    update.add_argument("--no-universe-refresh", action="store_true", help="use the saved constituents list")
    update.set_defaults(handler=cmd_update)

    scan = commands.add_parser("scan", help="today's ranked picks from every strategy")
    scan.add_argument("--strategy", nargs="+", help="only these strategies (default: scan.strategies in settings)")
    scan.add_argument("--days", type=int, default=1, help="include signals from the last N trading days (default 1)")
    scan.add_argument("--top", type=int, help="rows per list (default: scan.top_k)")
    scan.add_argument("--no-report", action="store_true", help="skip writing the CSV/HTML report")
    scan.set_defaults(handler=cmd_scan)

    backtest = commands.add_parser("backtest", help="simulate every historical signal")
    backtest.add_argument("--strategy", nargs="+", help="only these strategies (default: scan.strategies)")
    backtest.add_argument("--start", type=date.fromisoformat, help="first signal date (default: backtest.yaml)")
    backtest.add_argument("--split", type=date.fromisoformat, help="train/test split date (default: backtest.yaml)")
    backtest.add_argument("--no-report", action="store_true", help="skip writing the HTML report and trades CSV")
    backtest.set_defaults(handler=cmd_backtest)

    patterns = commands.add_parser("patterns", help="every pattern the engine sees in one stock")
    patterns.add_argument("symbol")
    patterns.add_argument("--days", type=int, default=250, help="breakouts in the last N trading days (default 250)")
    patterns.set_defaults(handler=cmd_patterns)

    web = commands.add_parser("web", help="interactive charts in the browser")
    web.add_argument("--port", type=int, default=8765, help="port on 127.0.0.1 (default 8765)")
    web.add_argument("--no-browser", action="store_true", help="don't open a browser tab")
    web.set_defaults(handler=cmd_web)

    daily = commands.add_parser("daily", help="update -> scan -> report -> Telegram, once per day")
    daily.add_argument("--force", action="store_true", help="run even if already done today / no new data")
    daily.add_argument("--no-alert", action="store_true", help="don't send the Telegram message")
    daily.set_defaults(handler=cmd_daily)

    telegram = commands.add_parser("telegram-test", help="send a test Telegram message")
    telegram.set_defaults(handler=cmd_telegram_test)

    config = commands.add_parser("config", help="show every available setting with its default")
    config.add_argument("section", choices=["patterns", "strategy", "backtest"])
    config.set_defaults(handler=cmd_config)

    bench = commands.add_parser("bench", help="time each stage of the pipeline")
    bench.set_defaults(handler=cmd_bench)
    return parser


# --- Command handlers. Each returns a process exit code (0 = success). ---


def cmd_info(settings: Settings, args) -> int:
    from apex import _engine
    from apex.store import BarStore, data_problems
    from apex.universe import latest_snapshot, parse_constituents

    print(f"Rust engine     v{_engine.engine_version()}  timeframes: {', '.join(_engine.timeframes())}")
    print(f"Data folder     {settings.data_dir}")

    snapshot = latest_snapshot(settings.universe_dir)
    if snapshot:
        print(f"Universe        {len(parse_constituents(snapshot.read_bytes()))} stocks ({snapshot.name})")
    else:
        print("Universe        none saved yet (run `apex universe`)")

    for label, path in [
        ("Stock bars", settings.bars_file(Timeframe.DAILY)),
        ("Benchmark", settings.index_bars_file(Timeframe.DAILY)),
    ]:
        bars = BarStore(path).load()
        if bars.empty:
            print(f"{label:<15} none yet ({path.name})")
            continue
        last_per_symbol = bars.groupby("symbol")["ts"].max()
        stale = sorted(last_per_symbol[last_per_symbol < bars["ts"].max()].index)
        print(
            f"{label:<15} {len(bars):,} daily bars, {bars['symbol'].nunique()} symbols, "
            f"{bars['ts'].min().date()} -> {bars['ts'].max().date()} ({path.stat().st_size / 1e6:.1f} MB)"
        )
        print(f"{'':<15} sources: {bars['source'].value_counts().to_dict()}")
        if stale:
            print(f"{'':<15} {len(stale)} symbols end before the latest date: {stale[:15]}{' ...' if len(stale) > 15 else ''}")
        problems = {k: v for k, v in data_problems(bars).items() if v}
        if problems:
            print(f"{'':<15} data warnings: {problems}")
    return 0


def cmd_universe(settings: Settings, args) -> int:
    from apex.universe import refresh_universe

    result = refresh_universe(settings)
    print(f"{len(result.table)} constituents ({result.snapshot.name})")
    if result.saved_new_snapshot and (result.added or result.removed):
        print(f"  added:   {result.added}\n  removed: {result.removed}")
    elif not result.saved_new_snapshot:
        print("  unchanged since the last snapshot")
    return 0


def cmd_backfill(settings: Settings, args) -> int:
    from apex.backfill import run_backfill

    symbols = [s.upper() for s in args.symbols] if args.symbols else None
    summary = run_backfill(settings, symbols=symbols, start=args.start, end=args.end, include_index=not args.no_index)
    print(
        f"Backfill {summary.start} -> {summary.end} (exclusive): "
        f"{summary.saved}/{summary.requested} symbols, {summary.rows:,} bars; benchmark {summary.index_rows:,} bars"
    )
    if summary.failed:
        print(f"  no data for: {summary.failed}")
    return 0 if not summary.failed else 2


def cmd_update(settings: Settings, args) -> int:
    from apex.update import run_update

    summary = run_update(settings, start=args.start, refresh_universe=not args.no_universe_refresh)
    days = ", ".join(str(d) for d in summary.days_added) or "none"
    print(f"Update {summary.first_day} -> {summary.last_day}: stored {summary.bars_added:,} bars for days: {days}")
    if summary.days_without_file:
        print(f"  no file (weekend/holiday/not yet published): {', '.join(str(d) for d in summary.days_without_file)}")
    for record in summary.corporate_actions:
        print(
            f"  corporate action? {record['symbol']} {record['trade_date']}: "
            f"ratio {record['ratio']:.4f} -> {record['action']} ({record['note']})"
        )
    if summary.new_symbols:
        print(f"  new symbols: {summary.new_symbols}")
    print(f"  benchmark: +{summary.index_bars_added} bars")
    for error in summary.errors:
        print(f"  ERROR: {error}")
    return 0 if not summary.errors else 2


def cmd_scan(settings: Settings, args) -> int:
    from apex.engine import load_market
    from apex.rules import load_rules
    from apex.scan import format_scan, run_scan, save_scan

    data = load_market(settings)
    result = run_scan(settings, load_rules(settings, args.strategy), days=args.days, data=data)
    print(format_scan(result, args.top or settings.scan.top_k))
    if not args.no_report:
        files = save_scan(result, settings, data)
        print(f"\nReport: {files['html']}\nCSV:    {files['csv']}")
    return 0


def cmd_backtest(settings: Settings, args) -> int:
    from apex.backtest import format_backtest, run_backtest, save_backtest

    run = run_backtest(settings, args.strategy, start=args.start, split=args.split)
    print(format_backtest(run))
    if not args.no_report:
        files = save_backtest(run, settings)
        print(f"\nReport: {files['html']}\nTrades: {files['trades']}")
    return 0


def cmd_patterns(settings: Settings, args) -> int:
    import json

    from apex.engine import load_market, to_epoch_ms
    from apex.report import Overlay, candle_chart, page
    from apex.rules import load_rules

    data = load_market(settings)
    symbol = args.symbol.upper()
    if symbol not in data.starts:
        print(f"Unknown symbol {symbol}")
        return 1
    bars = data.symbol_bars(symbol)
    first_bar = len(bars) - min(args.days, len(bars))
    since_ms = int(to_epoch_ms(bars["ts"].iloc[[first_bar]])[0])
    found = json.loads(data.market.patterns(symbol, load_rules(settings).patterns_json(), since_ms))

    print(f"{symbol}: {len(bars)} bars to {bars['ts'].iloc[-1].date()}. Raw pattern detection, no strategy filters.")
    print(f"\nBreakouts in the last {args.days} bars: {len(found['breakouts'])}")
    for m in found["breakouts"]:
        day = bars["ts"].iloc[m["bar"]].date()
        print(f"  {day}  {m['kind']:24} level {m['breakout_level']:10.2f}  quality {m['quality']:4.0f}  vol {m['volume_ratio']:4.1f}x")
    print(f"\nForming at the last bar: {len(found['forming'])}")
    for m in found["forming"]:
        print(f"  {m['kind']:24} breakout level {m['breakout_level']:10.2f}  ({m['distance_pct']:+.1f}%)  quality {m['quality']:.0f}")

    cards = []
    for m in found["breakouts"][-6:] + found["forming"]:
        first = max(0, min(m["start"] - 15, m["bar"] - 150))
        last = min(len(bars) - 1, m["bar"] + 20)
        overlay = Overlay(
            points=[tuple(p) for p in m["points"]],
            line=tuple(tuple(p) for p in m["line"]),
            levels=[("protective low", m["protective_low"], "stop")],
            marker_bar=m["bar"],
        )
        title = f"{m['kind'].replace('_', ' ')} · {m['status']} at {bars['ts'].iloc[m['bar']].date()} · quality {m['quality']:.0f}"
        cards.append(f"<div class='card'><h3>{title}</h3>{candle_chart(bars, first, last, overlay)}</div>")
    settings.reports_dir.mkdir(parents=True, exist_ok=True)
    path = settings.reports_dir / f"patterns_{symbol}.html"
    body = f"<h1>{symbol} patterns</h1><p class='muted'>Raw detection, no strategy filters. Latest last.</p><div class='cards'>{''.join(cards) or 'none'}</div>"
    path.write_text(page(f"{symbol} patterns", body))
    print(f"\nCharts: {path}")
    return 0


def cmd_daily(settings: Settings, args) -> int:
    from apex.daily import run_daily
    from apex.scan import format_scan

    outcome = run_daily(settings, force=args.force, send_alert=not args.no_alert)
    if outcome.scan is not None:
        print(format_scan(outcome.scan, settings.alerts.top_k))
    print(f"\ndaily: {outcome.status}" + (" (Telegram alert sent)" if outcome.alert_sent else ""))
    for message in outcome.messages:
        print(f"  {message}")
        log.info("daily: %s", message)
    return outcome.exit_code


def cmd_telegram_test(settings: Settings, args) -> int:
    from apex.alerts import AlertError, send_telegram, telegram_credentials

    credentials = telegram_credentials(settings.root)
    if credentials is None:
        print("Telegram is not set up: add TELEGRAM_BOT_TOKEN and TELEGRAM_CHAT_ID to .env (see python/apex/alerts.py)")
        return 1
    try:
        send_telegram("ApexEngine test message: alerts are working.", credentials)
    except AlertError as error:
        print(error)
        return 1
    print("Sent. Check Telegram.")
    return 0


def cmd_web(settings: Settings, args) -> int:
    from apex.web.server import serve

    try:
        serve(settings, port=args.port, open_browser=not args.no_browser)
    except KeyboardInterrupt:
        pass
    return 0


def cmd_config(settings: Settings, args) -> int:
    import json

    import yaml

    from apex import _engine

    defaults = json.loads(_engine.default_config(args.section))
    print(f"# Engine defaults for `{args.section}`. Any key you leave out of the YAML uses these.")
    print(yaml.safe_dump(defaults, sort_keys=False))
    return 0


def cmd_bench(settings: Settings, args) -> int:
    import json

    from apex.engine import load_market
    from apex.rules import load_rules
    from apex.store import BarStore

    timings = []

    def timed(label, fn):
        started = time.perf_counter()
        value = fn()
        timings.append((label, time.perf_counter() - started))
        return value

    timed("read parquet", lambda: BarStore(settings.bars_file(Timeframe.DAILY)).load())
    data = timed("load + copy into Rust", lambda: load_market(settings))
    rules = load_rules(settings)
    since = int(data.bars["ts"].max().value // 1_000_000)
    timed(f"scan ({len(rules.strategies)} strategies)", lambda: data.market.scan(rules.patterns_json(), rules.strategies_json(), since))
    timed(f"backtest ({len(rules.strategies)} strategies)", lambda: json.loads(data.market.backtest(rules.patterns_json(), rules.strategies_json(), rules.backtest_json())))
    print(f"{len(data.market)} stocks, {data.market.bars:,} bars")
    for label, seconds in timings:
        print(f"  {label:<28} {seconds * 1000:9.0f} ms")
    return 0


if __name__ == "__main__":
    sys.exit(main())
