//! Backtesting: what would have happened if we had traded every signal?
//!
//! Two levels:
//!
//! 1. **Trades** – each signal is simulated on its own: buy at the next
//!    bar's open, then sell at the stop, the target, the trailing stop or
//!    after `max_hold_bars`, whichever comes first. Charges and slippage are
//!    included. These give win rate, average return, profit factor, ... per
//!    strategy and per pattern.
//! 2. **Portfolio** – the same trades fed through a model account: limited
//!    capital, a fixed % risked per trade and a maximum number of open
//!    positions, marked to market every day. This gives CAGR and the worst
//!    drawdown you would have lived through.
//!
//! Honesty rules: signals use only data up to their bar (see `patterns`),
//! entries happen on the *next* bar, and when a bar touches both the stop and
//! the target we assume the stop was hit first (we can't know the order).

use serde::Serialize;

use crate::bar::BarSeries;
use crate::config::{CostConfig, ExitMode, PortfolioConfig, TradePlanConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitReason {
    /// Low touched the stop.
    Stop,
    /// Opened below the stop: sold at the (worse) open price.
    GapStop,
    Target,
    /// Opened above the target: sold at the (better) open price.
    GapTarget,
    /// The trailing stop, after it had moved up from the initial stop.
    Trailing,
    /// Held for `max_hold_bars`; sold at the close.
    Time,
    /// Still open at the end of the data (valued at the last close).
    Open,
}

/// One simulated trade.
#[derive(Debug, Clone, Serialize)]
pub struct Trade {
    pub symbol: String,
    /// The setup that triggered it ("cup_handle", "pullback", ...).
    pub label: String,
    pub score: f64,
    pub signal_ts: i64,
    pub entry_ts: i64,
    pub entry_price: f64,
    pub exit_ts: i64,
    pub exit_price: f64,
    pub exit_reason: ExitReason,
    pub stop: f64,
    pub target: Option<f64>,
    pub bars_held: usize,
    /// Price change from entry fill to exit fill, in %.
    pub gross_return_pct: f64,
    /// After all charges, for an order of `typical_order_value` rupees.
    pub net_return_pct: f64,
    /// Net profit in units of the initial risk (entry - stop).
    pub r_multiple: f64,
    // Bookkeeping for the portfolio simulation; not part of the output.
    #[serde(skip)]
    pub series: usize,
    #[serde(skip)]
    pub entry_bar: usize,
    #[serde(skip)]
    pub exit_bar: usize,
}

impl Trade {
    pub fn is_open(&self) -> bool {
        self.exit_reason == ExitReason::Open
    }
}

impl CostConfig {
    fn brokerage(&self, value: f64) -> f64 {
        (value * self.brokerage_pct / 100.0).min(self.brokerage_max)
    }

    /// Fees on an order of `value` rupees: STT + exchange + SEBI + GST on
    /// (brokerage + exchange + SEBI) + brokerage, plus stamp duty if buying.
    pub fn charges(&self, value: f64, buying: bool) -> f64 {
        let brokerage = self.brokerage(value);
        let exchange = value * self.exchange_pct / 100.0;
        let sebi = value * self.sebi_pct / 100.0;
        let gst = (brokerage + exchange + sebi) * self.gst_pct / 100.0;
        let stt = value * self.stt_pct / 100.0;
        let stamp = if buying {
            value * self.stamp_pct / 100.0
        } else {
            0.0
        };
        brokerage + exchange + sebi + gst + stt + stamp
    }
}

/// The trade-specific inputs to `simulate`.
pub struct Entry<'a> {
    pub series: usize,
    pub signal_bar: usize,
    pub stop: f64,
    pub label: &'a str,
    pub score: f64,
}

/// Simulate one trade. Returns None when there's no trade: the signal was
/// on the last bar (entry would be tomorrow) or the next bar opened at or
/// below the stop.
///
/// `atr` is the ATR column for this stock (used by the trailing stop).
pub fn simulate(
    s: &BarSeries,
    atr: &[f64],
    entry: &Entry,
    plan: &TradePlanConfig,
    costs: &CostConfig,
) -> Option<Trade> {
    let n = s.len();
    let e = entry.signal_bar + 1;
    if e >= n || s.open[e] <= entry.stop {
        return None;
    }
    let slip = costs.slippage_pct / 100.0;
    let entry_price = s.open[e] * (1.0 + slip);
    let risk = entry_price - entry.stop;
    if risk <= 0.0 {
        return None;
    }
    let target = match plan.exit {
        ExitMode::Target => Some(entry_price + plan.target_r * risk),
        ExitMode::Trailing => None,
    };
    let mut stop = entry.stop;
    let mut highest_close = f64::MIN;

    // `exit` is an Option<(bar, raw price, reason)> set by the first rule that fires.
    let mut exit: Option<(usize, f64, ExitReason)> = None;
    let stop_reason = |stop_now: f64| {
        if stop_now > entry.stop {
            ExitReason::Trailing
        } else {
            ExitReason::Stop
        }
    };
    for j in e..n {
        let (open, high, low, close) = (s.open[j], s.high[j], s.low[j], s.close[j]);
        // Gaps (not on the entry bar: we bought at that open).
        if j > e && open <= stop {
            let reason = if stop > entry.stop {
                ExitReason::Trailing
            } else {
                ExitReason::GapStop
            };
            exit = Some((j, open, reason));
            break;
        }
        if let Some(t) = target
            && j > e
            && open >= t
        {
            exit = Some((j, open, ExitReason::GapTarget));
            break;
        }
        // Intraday: stop first if both were touched.
        if low <= stop {
            exit = Some((j, stop, stop_reason(stop)));
            break;
        }
        if let Some(t) = target
            && high >= t
        {
            exit = Some((j, t, ExitReason::Target));
            break;
        }
        if j - e + 1 >= plan.max_hold_bars {
            exit = Some((j, close, ExitReason::Time));
            break;
        }
        // End of bar: move the trailing stop up (never down).
        if plan.exit == ExitMode::Trailing && atr[j].is_finite() {
            highest_close = highest_close.max(close);
            stop = stop.max(highest_close - plan.trailing_atr_multiple * atr[j]);
        }
    }
    let (exit_bar, raw_exit, reason) = exit.unwrap_or((n - 1, s.close[n - 1], ExitReason::Open));
    let exit_price = raw_exit * (1.0 - slip);

    // Returns for one order of `typical_order_value` rupees.
    let buy_value = costs.typical_order_value;
    let shares = buy_value / entry_price;
    let sell_value = shares * exit_price;
    let net_pnl =
        sell_value - costs.charges(sell_value, false) - buy_value - costs.charges(buy_value, true);
    Some(Trade {
        symbol: s.symbol.clone(),
        label: entry.label.to_string(),
        score: entry.score,
        signal_ts: s.ts[entry.signal_bar],
        entry_ts: s.ts[e],
        entry_price,
        exit_ts: s.ts[exit_bar],
        exit_price,
        exit_reason: reason,
        stop: entry.stop,
        target,
        bars_held: exit_bar - e + 1,
        gross_return_pct: (exit_price / entry_price - 1.0) * 100.0,
        net_return_pct: net_pnl / (buy_value + costs.charges(buy_value, true)) * 100.0,
        r_multiple: net_pnl / (shares * risk),
        series: entry.series,
        entry_bar: e,
        exit_bar,
    })
}

// ---------------------------------------------------------------------------
// Statistics
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Default)]
pub struct Stats {
    pub trades: usize,
    pub win_rate_pct: f64,
    pub avg_return_pct: f64,
    pub median_return_pct: f64,
    pub avg_win_pct: f64,
    pub avg_loss_pct: f64,
    /// Total winnings / total losses. None if there were no losses.
    pub profit_factor: Option<f64>,
    /// Average R multiple: what one unit of risk earned per trade.
    pub expectancy_r: f64,
    pub avg_bars_held: f64,
    pub best_pct: f64,
    pub worst_pct: f64,
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    }
}

/// Stats over closed trades (open ones are ignored).
pub fn stats<'t>(trades: impl Iterator<Item = &'t Trade>) -> Stats {
    let closed: Vec<&Trade> = trades.filter(|t| !t.is_open()).collect();
    if closed.is_empty() {
        return Stats::default();
    }
    let mut returns: Vec<f64> = closed.iter().map(|t| t.net_return_pct).collect();
    returns.sort_by(f64::total_cmp);
    let wins: Vec<f64> = returns.iter().copied().filter(|r| *r > 0.0).collect();
    let losses: Vec<f64> = returns.iter().copied().filter(|r| *r <= 0.0).collect();
    let loss_sum: f64 = losses.iter().sum::<f64>().abs();
    let mid = returns.len() / 2;
    Stats {
        trades: closed.len(),
        win_rate_pct: wins.len() as f64 / closed.len() as f64 * 100.0,
        avg_return_pct: mean(&returns),
        median_return_pct: if returns.len() % 2 == 1 {
            returns[mid]
        } else {
            (returns[mid - 1] + returns[mid]) / 2.0
        },
        avg_win_pct: mean(&wins),
        avg_loss_pct: mean(&losses),
        profit_factor: if loss_sum > 0.0 {
            Some(wins.iter().sum::<f64>() / loss_sum)
        } else {
            None
        },
        expectancy_r: mean(&closed.iter().map(|t| t.r_multiple).collect::<Vec<_>>()),
        avg_bars_held: mean(
            &closed
                .iter()
                .map(|t| t.bars_held as f64)
                .collect::<Vec<_>>(),
        ),
        best_pct: *returns.last().unwrap(),
        worst_pct: returns[0],
    }
}

/// Stats for one group of trades, overall and split into train / test.
#[derive(Debug, Clone, Serialize)]
pub struct GroupStats {
    pub label: String,
    pub all: Stats,
    pub train: Option<Stats>,
    pub test: Option<Stats>,
}

pub fn group_stats(label: &str, trades: &[&Trade], split_ts: Option<i64>) -> GroupStats {
    let (train, test) = match split_ts {
        Some(split) => (
            Some(stats(trades.iter().copied().filter(|t| t.entry_ts < split))),
            Some(stats(
                trades.iter().copied().filter(|t| t.entry_ts >= split),
            )),
        ),
        None => (None, None),
    };
    GroupStats {
        label: label.to_string(),
        all: stats(trades.iter().copied()),
        train,
        test,
    }
}

// ---------------------------------------------------------------------------
// Portfolio simulation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct PortfolioResult {
    pub initial_capital: f64,
    pub final_equity: f64,
    pub total_return_pct: f64,
    pub cagr_pct: f64,
    pub max_drawdown_pct: f64,
    pub years: f64,
    pub trades_taken: usize,
    pub win_rate_pct: f64,
    /// Signals passed over because the account was full or out of cash.
    pub skipped_no_room: usize,
    /// Average share of equity invested in stocks, in %.
    pub exposure_pct: f64,
    /// Daily (timestamp, equity) marked at each close.
    pub equity_curve: Vec<(i64, f64)>,
}

struct Position {
    trade: usize,
    shares: f64,
    /// Position in the stock's bars of the latest close seen.
    cursor: usize,
}

/// Run `trades` through a model account, day by day over `timeline`
/// (sorted, unique timestamps covering every stock).
///
/// Each day: first new entries (at the open, sized from yesterday's
/// equity), then exits, then mark everything to the close. Doing entries
/// first means cash freed by a sale later in the day can't be reused that
/// same morning. Trades that enter on the same day are taken best score first.
pub fn simulate_portfolio(
    trades: &[Trade],
    market: &[BarSeries],
    timeline: &[i64],
    cfg: &PortfolioConfig,
    costs: &CostConfig,
) -> PortfolioResult {
    let mut order: Vec<usize> = (0..trades.len()).collect();
    order.sort_by(|&a, &b| {
        trades[a]
            .entry_ts
            .cmp(&trades[b].entry_ts)
            .then(trades[b].score.total_cmp(&trades[a].score))
    });

    let mut cash = cfg.initial_capital;
    let mut equity = cfg.initial_capital;
    let mut peak = equity;
    let mut max_drawdown: f64 = 0.0;
    let mut positions: Vec<Position> = Vec::new();
    let (mut taken, mut wins, mut skipped) = (0usize, 0usize, 0usize);
    let mut exposure_sum = 0.0;
    let mut curve = Vec::with_capacity(timeline.len());
    let mut next = 0;

    for &day in timeline {
        // 1. Entries at today's open.
        while next < order.len() && trades[order[next]].entry_ts <= day {
            let ti = order[next];
            next += 1;
            let trade = &trades[ti];
            if trade.entry_ts < day {
                continue; // entry day not in the timeline (can't happen with a full timeline)
            }
            let already_held = positions
                .iter()
                .any(|p| trades[p.trade].symbol == trade.symbol);
            if already_held || positions.len() >= cfg.max_positions {
                skipped += 1;
                continue;
            }
            let risk_per_share = trade.entry_price - trade.stop;
            let by_risk = equity * cfg.risk_per_trade_pct / 100.0 / risk_per_share;
            let by_size = equity * cfg.max_position_pct / 100.0 / trade.entry_price;
            let by_cash = cash / (trade.entry_price * 1.002); // leave room for charges
            let shares = by_risk.min(by_size).min(by_cash).floor();
            if shares < 1.0 {
                skipped += 1;
                continue;
            }
            let value = shares * trade.entry_price;
            cash -= value + costs.charges(value, true);
            positions.push(Position {
                trade: ti,
                shares,
                cursor: trade.entry_bar,
            });
            taken += 1;
        }

        // 2. Exits.
        positions.retain(|p| {
            let trade = &trades[p.trade];
            if trade.is_open() || trade.exit_ts != day {
                return true; // keep holding
            }
            let value = p.shares * trade.exit_price;
            cash += value - costs.charges(value, false);
            if trade.net_return_pct > 0.0 {
                wins += 1;
            }
            false
        });

        // 3. Mark to market at today's close (or the latest close before today).
        let mut invested = 0.0;
        for p in positions.iter_mut() {
            let s = &market[trades[p.trade].series];
            while p.cursor + 1 < s.len() && s.ts[p.cursor + 1] <= day {
                p.cursor += 1;
            }
            invested += p.shares * s.close[p.cursor];
        }
        equity = cash + invested;
        if equity > 0.0 {
            exposure_sum += invested / equity;
        }
        peak = peak.max(equity);
        max_drawdown = max_drawdown.max((peak - equity) / peak * 100.0);
        curve.push((day, equity));
    }

    let years = match (timeline.first(), timeline.last()) {
        (Some(a), Some(b)) => (b - a) as f64 / (365.25 * 86_400_000.0),
        _ => 0.0,
    };
    let growth = equity / cfg.initial_capital;
    let closed_taken = taken - positions.len();
    PortfolioResult {
        initial_capital: cfg.initial_capital,
        final_equity: equity,
        total_return_pct: (growth - 1.0) * 100.0,
        cagr_pct: if years > 0.0 && growth > 0.0 {
            (growth.powf(1.0 / years) - 1.0) * 100.0
        } else {
            0.0
        },
        max_drawdown_pct: max_drawdown,
        years,
        trades_taken: taken,
        win_rate_pct: if closed_taken > 0 {
            wins as f64 / closed_taken as f64 * 100.0
        } else {
            0.0
        },
        skipped_no_room: skipped,
        exposure_pct: if timeline.is_empty() {
            0.0
        } else {
            exposure_sum / timeline.len() as f64 * 100.0
        },
        equity_curve: curve,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar::{Bar, Timeframe};

    /// Bars from (open, high, low, close) tuples, one day apart.
    fn bars(rows: &[(f64, f64, f64, f64)]) -> BarSeries {
        let bars: Vec<Bar> = rows
            .iter()
            .enumerate()
            .map(|(i, &(open, high, low, close))| Bar {
                ts: i as i64 * 86_400_000,
                open,
                high,
                low,
                close,
                volume: 1e5,
            })
            .collect();
        BarSeries::from_bars("T", Timeframe::Daily, &bars)
    }

    fn no_costs() -> CostConfig {
        CostConfig {
            stt_pct: 0.0,
            exchange_pct: 0.0,
            sebi_pct: 0.0,
            stamp_pct: 0.0,
            slippage_pct: 0.0,
            ..Default::default()
        }
    }

    fn run(s: &BarSeries, stop: f64, plan: &TradePlanConfig) -> Option<Trade> {
        let atr = vec![2.0; s.len()];
        simulate(
            s,
            &atr,
            &Entry {
                series: 0,
                signal_bar: 0,
                stop,
                label: "test",
                score: 0.0,
            },
            plan,
            &no_costs(),
        )
    }

    #[test]
    fn target_hit() {
        // Buy at 100 (bar 1 open), stop 95 -> 2R target = 110.
        let s = bars(&[
            (99.0, 100.0, 98.0, 100.0),
            (100.0, 104.0, 99.0, 103.0),
            (103.0, 111.0, 102.0, 110.5),
        ]);
        let t = run(&s, 95.0, &TradePlanConfig::default()).unwrap();
        assert_eq!(t.exit_reason, ExitReason::Target);
        assert_eq!(t.exit_price, 110.0);
        assert!((t.r_multiple - 2.0).abs() < 1e-9);
        assert_eq!(t.bars_held, 2);
    }

    #[test]
    fn stop_wins_when_both_are_touched() {
        let s = bars(&[(99.0, 100.0, 98.0, 100.0), (100.0, 112.0, 94.0, 100.0)]);
        let t = run(&s, 95.0, &TradePlanConfig::default()).unwrap();
        assert_eq!(t.exit_reason, ExitReason::Stop);
        assert!((t.r_multiple + 1.0).abs() < 1e-9);
    }

    #[test]
    fn gaps_fill_at_the_open() {
        let s = bars(&[
            (99.0, 100.0, 98.0, 100.0),
            (100.0, 101.0, 99.0, 100.0),
            (90.0, 91.0, 88.0, 89.0),
        ]);
        let t = run(&s, 95.0, &TradePlanConfig::default()).unwrap();
        assert_eq!((t.exit_reason, t.exit_price), (ExitReason::GapStop, 90.0));

        let s = bars(&[
            (99.0, 100.0, 98.0, 100.0),
            (100.0, 101.0, 99.0, 100.0),
            (115.0, 116.0, 114.0, 115.0),
        ]);
        let t = run(&s, 95.0, &TradePlanConfig::default()).unwrap();
        assert_eq!(
            (t.exit_reason, t.exit_price),
            (ExitReason::GapTarget, 115.0)
        );
    }

    #[test]
    fn no_trade_if_opening_below_the_stop_or_no_next_bar() {
        let s = bars(&[(99.0, 100.0, 98.0, 100.0), (94.0, 96.0, 93.0, 95.0)]);
        assert!(run(&s, 95.0, &TradePlanConfig::default()).is_none());
        let s = bars(&[(99.0, 100.0, 98.0, 100.0)]);
        assert!(run(&s, 95.0, &TradePlanConfig::default()).is_none());
    }

    #[test]
    fn time_exit_and_open_trades() {
        let flat = [(100.0, 101.0, 99.0, 100.0); 10];
        let plan = TradePlanConfig {
            max_hold_bars: 5,
            ..Default::default()
        };
        let t = run(&bars(&flat), 95.0, &plan).unwrap();
        assert_eq!((t.exit_reason, t.bars_held), (ExitReason::Time, 5));

        let plan = TradePlanConfig {
            max_hold_bars: 50,
            ..Default::default()
        };
        assert!(run(&bars(&flat), 95.0, &plan).unwrap().is_open());
    }

    #[test]
    fn trailing_stop_follows_the_highest_close() {
        // ATR is 2 and the multiple 3, so the stop trails 6 below the highest close.
        let rows = [
            (99.0, 100.0, 98.0, 100.0),
            (100.0, 106.0, 99.0, 105.0),  // stop -> 99
            (105.0, 111.0, 104.0, 110.0), // stop -> 104
            (110.0, 110.5, 103.0, 104.0), // low 103 <= 104: out at 104
        ];
        let plan = TradePlanConfig {
            exit: ExitMode::Trailing,
            ..Default::default()
        };
        let t = run(&bars(&rows), 95.0, &plan).unwrap();
        assert_eq!((t.exit_reason, t.exit_price), (ExitReason::Trailing, 104.0));
    }

    #[test]
    fn indian_delivery_charges() {
        // ₹1 lakh buy: STT 100 + stamp 15 + exchange 2.97 + SEBI 0.10 + GST 0.55.
        let c = CostConfig::default();
        let buy = c.charges(100_000.0, true);
        assert!((buy - 118.62).abs() < 0.01, "{buy}");
        let sell = c.charges(100_000.0, false);
        assert!((sell - 103.62).abs() < 0.01, "{sell}");
    }

    #[test]
    fn stats_basics() {
        let s = bars(&[
            (99.0, 100.0, 98.0, 100.0),
            (100.0, 104.0, 99.0, 103.0),
            (103.0, 111.0, 102.0, 110.5),
        ]);
        let win = run(&s, 95.0, &TradePlanConfig::default()).unwrap();
        let s = bars(&[(99.0, 100.0, 98.0, 100.0), (100.0, 112.0, 94.0, 100.0)]);
        let loss = run(&s, 95.0, &TradePlanConfig::default()).unwrap();
        let st = stats([&win, &loss].into_iter());
        assert_eq!(st.trades, 2);
        assert_eq!(st.win_rate_pct, 50.0);
        assert!((st.profit_factor.unwrap() - 2.0).abs() < 1e-9);
        assert!((st.expectancy_r - 0.5).abs() < 1e-9);
    }

    #[test]
    fn portfolio_sizes_by_risk_and_tracks_drawdown() {
        // Buy at 100 with stop 95, target 110: 1% risk of ₹10 lakh = ₹10,000
        // / ₹5 per share = 2,000 shares, capped at 20% of equity = 2,000 shares.
        let s = bars(&[
            (99.0, 100.0, 98.0, 100.0),
            (100.0, 101.0, 97.0, 98.0),
            (98.0, 111.0, 97.0, 110.0),
        ]);
        let trade = run(&s, 95.0, &TradePlanConfig::default()).unwrap();
        let timeline: Vec<i64> = s.ts.clone();
        let p = simulate_portfolio(
            &[trade],
            &[s],
            &timeline,
            &PortfolioConfig::default(),
            &no_costs(),
        );
        assert_eq!(p.trades_taken, 1);
        // Day 1 close: 2,000 x 98 = -₹4,000; day 2: sold at 110 = +₹20,000.
        assert!(
            (p.final_equity - 1_020_000.0).abs() < 1e-6,
            "{}",
            p.final_equity
        );
        assert!(
            (p.max_drawdown_pct - 0.4).abs() < 1e-9,
            "{}",
            p.max_drawdown_pct
        );
        assert_eq!(p.win_rate_pct, 100.0);
    }
}
