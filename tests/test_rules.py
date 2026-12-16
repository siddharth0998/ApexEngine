"""Rule files: the repo's own configs are valid, typos fail loudly."""

import dataclasses

import pytest

from apex.rules import RulesError, date_to_ts, load_rules


def test_repo_configs_load_and_validate(settings):
    rules = load_rules(settings)
    assert rules.names == list(settings.scan.strategies)
    assert rules.names[0] == settings.scan.main_strategy == "chart_breakout"
    assert rules.backtest["split_ts"] == date_to_ts("2022-01-01")
    assert "start_date" not in rules.backtest  # converted to start_ts


def test_unknown_strategy_lists_the_available_ones(settings):
    with pytest.raises(RulesError, match="available: .*chart_breakout"):
        load_rules(settings, ["nope"])


def test_typo_in_a_strategy_names_the_file(settings, tmp_path):
    root = tmp_path / "project"
    (root / "config" / "strategies").mkdir(parents=True)
    for name in ["patterns.yaml", "backtest.yaml"]:
        (root / "config" / name).write_text((settings.config_dir / name).read_text())
    (root / "config" / "strategies" / "bad.yaml").write_text("trend:\n  close_above_smaa: 50\n")
    custom = dataclasses.replace(settings, root=root)
    with pytest.raises(RulesError, match=r"bad\.yaml.*close_above_smaa"):
        load_rules(custom, ["bad"])


def test_command_line_dates_override_the_file(settings):
    from datetime import date

    rules = load_rules(settings, ["chart_breakout"], start=date(2020, 1, 1), split=date(2023, 6, 1))
    assert rules.backtest["start_ts"] == date_to_ts(date(2020, 1, 1))
    assert rules.backtest["split_ts"] == date_to_ts("2023-06-01")
