"""Load config/settings.yaml into typed, read-only settings objects.

Each YAML section maps onto one dataclass below. A misspelled key raises an
error straight away instead of being silently ignored.
"""

from __future__ import annotations

import os
from dataclasses import dataclass
from datetime import date
from pathlib import Path

import yaml

from apex.models import Timeframe


@dataclass(frozen=True)
class UniverseSettings:
    url: str
    benchmark_symbol: str
    benchmark_yahoo: str
    benchmark_nse_name: str


@dataclass(frozen=True)
class BackfillSettings:
    start_date: date
    batch_size: int
    pause_between_batches_seconds: float
    max_retries: int
    retry_backoff_seconds: float


@dataclass(frozen=True)
class NseSettings:
    bhavcopy_url: str
    index_close_url: str
    user_agent: str
    min_delay_seconds: float
    max_delay_seconds: float
    timeout_seconds: float
    max_retries: int
    series: tuple[str, ...]


@dataclass(frozen=True)
class CorporateActionSettings:
    tolerance_pct: float


@dataclass(frozen=True)
class ScanSettings:
    strategies: tuple[str, ...] = ("chart_breakout",)
    main_strategy: str = "chart_breakout"
    top_k: int = 10
    chart_bars: int = 180


@dataclass(frozen=True)
class AlertSettings:
    telegram: bool = True
    top_k: int = 5


@dataclass(frozen=True)
class Settings:
    root: Path
    data_dir: Path
    universe: UniverseSettings
    backfill: BackfillSettings
    nse: NseSettings
    corporate_actions: CorporateActionSettings
    scan: ScanSettings = ScanSettings()
    alerts: AlertSettings = AlertSettings()

    # --- Rule files (under config/) ---

    @property
    def config_dir(self) -> Path:
        return self.root / "config"

    @property
    def strategies_dir(self) -> Path:
        return self.config_dir / "strategies"

    # --- Where things live on disk (all under data_dir) ---

    @property
    def raw_dir(self) -> Path:
        """Cached downloads exactly as received (bhavcopy zips, index CSVs)."""
        return self.data_dir / "raw"

    @property
    def bars_dir(self) -> Path:
        return self.data_dir / "bars"

    @property
    def universe_dir(self) -> Path:
        return self.data_dir / "universe"

    @property
    def logs_dir(self) -> Path:
        return self.data_dir / "logs"

    @property
    def cache_dir(self) -> Path:
        """Scratch caches used by libraries (e.g. yfinance's timezone cache)."""
        return self.data_dir / "cache"

    @property
    def reports_dir(self) -> Path:
        """Scan and backtest reports (CSV + HTML)."""
        return self.data_dir / "reports"

    @property
    def drawings_dir(self) -> Path:
        """Chart drawings from `apex web`, one JSON file per stock."""
        return self.data_dir / "drawings"

    @property
    def state_dir(self) -> Path:
        """Small bookkeeping files, e.g. when `apex daily` last succeeded."""
        return self.data_dir / "state"

    def bars_file(self, timeframe: Timeframe) -> Path:
        """Stock bars for one timeframe, e.g. data/bars/daily.parquet."""
        return self.bars_dir / f"{timeframe.value}.parquet"

    def index_bars_file(self, timeframe: Timeframe) -> Path:
        """Benchmark index bars, e.g. data/bars/index_daily.parquet."""
        return self.bars_dir / f"index_{timeframe.value}.parquet"


def find_project_root() -> Path:
    """The folder that contains config/settings.yaml.

    Order: the APEX_HOME environment variable, then the repository this
    package lives in (python/apex/ -> two levels up), then the current folder.
    """
    if "APEX_HOME" in os.environ:
        return Path(os.environ["APEX_HOME"]).expanduser().resolve()
    repo_root = Path(__file__).resolve().parents[2]
    if (repo_root / "config" / "settings.yaml").exists():
        return repo_root
    return Path.cwd()


def load_settings(config_path: Path | None = None) -> Settings:
    root = find_project_root() if config_path is None else config_path.resolve().parent.parent
    config_path = config_path or root / "config" / "settings.yaml"
    raw = yaml.safe_load(config_path.read_text())

    nse = dict(raw["nse"])
    nse["series"] = tuple(nse["series"])
    backfill = dict(raw["backfill"])
    backfill["start_date"] = date.fromisoformat(str(backfill["start_date"]))

    data_dir = Path(raw.get("data_dir", "data"))
    if not data_dir.is_absolute():
        data_dir = root / data_dir

    scan = dict(raw.get("scan", {}))
    if "strategies" in scan:
        scan["strategies"] = tuple(scan["strategies"])

    return Settings(
        root=root,
        data_dir=data_dir,
        universe=UniverseSettings(**raw["universe"]),
        backfill=BackfillSettings(**backfill),
        nse=NseSettings(**nse),
        corporate_actions=CorporateActionSettings(**raw["corporate_actions"]),
        scan=ScanSettings(**scan),
        alerts=AlertSettings(**raw.get("alerts", {})),
    )
