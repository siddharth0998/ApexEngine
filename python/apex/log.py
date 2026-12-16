"""Logging setup: readable console output plus a rotating log file."""

from __future__ import annotations

import logging
import logging.handlers
from pathlib import Path

LOG_FORMAT = "%(asctime)s %(levelname)-7s %(name)s: %(message)s"


def setup_logging(logs_dir: Path, verbose: bool = False) -> None:
    """Log INFO (or DEBUG with verbose) to the console and to data/logs/apex.log."""
    logs_dir.mkdir(parents=True, exist_ok=True)
    root = logging.getLogger()
    root.setLevel(logging.DEBUG if verbose else logging.INFO)
    root.handlers.clear()

    console = logging.StreamHandler()
    console.setFormatter(logging.Formatter("%(asctime)s %(levelname)-7s %(message)s", "%H:%M:%S"))
    root.addHandler(console)

    # Keeps apex.log plus 5 older files of up to 5 MB each.
    file_handler = logging.handlers.RotatingFileHandler(
        logs_dir / "apex.log", maxBytes=5_000_000, backupCount=5, encoding="utf-8"
    )
    file_handler.setFormatter(logging.Formatter(LOG_FORMAT))
    root.addHandler(file_handler)

    # Third-party libraries are chatty at INFO level.
    for noisy in ("urllib3", "peewee"):
        logging.getLogger(noisy).setLevel(logging.WARNING)
    # yfinance logs an ERROR for every ticker it can't fetch, and retries make
    # that very noisy. apex.yahoo logs failures itself, one line per symbol.
    logging.getLogger("yfinance").setLevel(logging.CRITICAL)
