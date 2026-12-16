"""Chart drawings from `apex web` (trend lines, Fibonacci, positions...), saved per stock.

The page owns the drawing format. The server only limits the size and keeps
one JSON file per symbol: data/drawings/<SYMBOL>.json.
"""

from __future__ import annotations

import json
import logging
import re
from pathlib import Path

log = logging.getLogger(__name__)

MAX_DRAWINGS = 500
MAX_BYTES = 512_000
SYMBOL = re.compile(r"[A-Z0-9&_.-]{1,30}")  # NSE symbols, e.g. M&M, BAJAJ-AUTO


class DrawingStore:
    def __init__(self, directory: Path):
        self.directory = directory

    def path(self, symbol: str) -> Path:
        if not SYMBOL.fullmatch(symbol):
            raise ValueError(f"not a symbol: {symbol!r}")
        return self.directory / f"{symbol}.json"

    def load(self, symbol: str) -> list[dict]:
        path = self.path(symbol)
        if not path.exists():
            return []
        try:
            drawings = json.loads(path.read_text())
        except (OSError, ValueError) as exc:
            log.warning("Ignoring unreadable drawings file %s: %s", path, exc)
            return []
        return drawings if isinstance(drawings, list) else []

    def save(self, symbol: str, drawings: list[dict]) -> None:
        """Replace the symbol's drawings. An empty list removes the file."""
        path = self.path(symbol)
        if len(drawings) > MAX_DRAWINGS:
            raise ValueError(f"at most {MAX_DRAWINGS} drawings per stock")
        if not drawings:
            path.unlink(missing_ok=True)
            return
        text = json.dumps(drawings, separators=(",", ":"))
        if len(text) > MAX_BYTES:
            raise ValueError(f"drawings for {symbol} are over {MAX_BYTES // 1000} KB")
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_suffix(".json.tmp")
        tmp.write_text(text)
        tmp.replace(path)  # atomic: a crash never leaves half a file
