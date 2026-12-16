"""Load the rule files in config/ and hand them to the Rust engine as JSON.

    config/patterns.yaml          chart-pattern thresholds (shared)
    config/strategies/<name>.yaml one file per strategy
    config/backtest.yaml          costs, portfolio, train/test split

Each file is validated by the engine itself (`_engine.validate_config`), so a
misspelled key fails straight away with the file name in the message.
"""

from __future__ import annotations

import json
from dataclasses import dataclass
from datetime import date
from pathlib import Path

import yaml

from apex import _engine
from apex.config import Settings
from apex.dates import ist_midnight


class RulesError(ValueError):
    """A rule file is missing or invalid."""


@dataclass(frozen=True)
class Rules:
    patterns: dict
    strategies: list[dict]
    backtest: dict

    @property
    def names(self) -> list[str]:
        return [s["name"] for s in self.strategies]

    def patterns_json(self) -> str:
        return json.dumps(self.patterns)

    def strategies_json(self) -> str:
        return json.dumps(self.strategies)

    def backtest_json(self) -> str:
        return json.dumps(self.backtest)


def _read_yaml(path: Path) -> dict:
    if not path.exists():
        raise RulesError(f"missing rule file {path}")
    data = yaml.safe_load(path.read_text()) or {}
    if not isinstance(data, dict):
        raise RulesError(f"{path}: expected a mapping at the top level")
    return data


def _validated(section: str, data: dict, path: Path) -> dict:
    try:
        _engine.validate_config(section, json.dumps(data))
    except ValueError as error:
        raise RulesError(f"{path}: {error}") from None
    return data


def available_strategies(settings: Settings) -> list[str]:
    return sorted(p.stem for p in settings.strategies_dir.glob("*.yaml"))


def load_strategy(settings: Settings, name: str) -> dict:
    path = settings.strategies_dir / f"{name}.yaml"
    if not path.exists():
        raise RulesError(f"unknown strategy {name!r}; available: {', '.join(available_strategies(settings))}")
    data = _read_yaml(path)
    data.setdefault("name", name)
    return _validated("strategy", data, path)


def date_to_ts(value) -> int | None:
    """A YAML date (or "YYYY-MM-DD" string) -> epoch ms at 00:00 IST."""
    if value is None:
        return None
    day = value if isinstance(value, date) else date.fromisoformat(str(value))
    return int(ist_midnight(day).value // 1_000_000)


def load_backtest(settings: Settings, start: date | None = None, split: date | None = None) -> dict:
    """config/backtest.yaml, with its dates turned into the engine's timestamps.

    `start` / `split` (from the command line) override the file's dates.
    """
    path = settings.config_dir / "backtest.yaml"
    data = _read_yaml(path)
    start_value = start if start is not None else data.pop("start_date", None)
    split_value = split if split is not None else data.pop("split_date", None)
    data.pop("start_date", None)
    data.pop("split_date", None)
    data["start_ts"] = date_to_ts(start_value)
    data["split_ts"] = date_to_ts(split_value)
    return _validated("backtest", data, path)


def load_rules(
    settings: Settings,
    strategies: list[str] | None = None,
    start: date | None = None,
    split: date | None = None,
) -> Rules:
    """All rules needed for a scan or backtest.

    `strategies` defaults to the `scan.strategies` list in settings.yaml.
    """
    names = list(strategies or settings.scan.strategies)
    patterns_path = settings.config_dir / "patterns.yaml"
    return Rules(
        patterns=_validated("patterns", _read_yaml(patterns_path), patterns_path),
        strategies=[load_strategy(settings, name) for name in names],
        backtest=load_backtest(settings, start=start, split=split),
    )
