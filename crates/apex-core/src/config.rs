//! Every tunable number in the engine, grouped into config structs.
//!
//! Python reads the YAML files in `config/`, turns them into JSON and hands
//! them to Rust. `serde` (a serialization library) then fills in these
//! structs. Two attributes do the heavy lifting:
//!   * `#[serde(default)]` – any field missing from the YAML takes the value
//!     from the struct's `Default` implementation below.
//!   * `#[serde(deny_unknown_fields)]` – a misspelled key is an error, not
//!     silently ignored.

use serde::{Deserialize, Serialize};

use crate::patterns::PatternKind;

// ---------------------------------------------------------------------------
// Swing points (pivots)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PivotConfig {
    /// A swing high must be the highest high within this many bars on each side.
    pub min_bars: usize,
    /// ...and price must then move at least this % the other way to confirm it.
    pub min_move_pct: f64,
}

impl Default for PivotConfig {
    fn default() -> Self {
        PivotConfig {
            min_bars: 4,
            min_move_pct: 4.0,
        }
    }
}

// ---------------------------------------------------------------------------
// Chart patterns
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PatternConfig {
    pub pivots: PivotConfig,
    /// Breakout bar volume must be at least this multiple of the average.
    pub breakout_volume_ratio: f64,
    /// Bars in that volume average (the average ends the bar *before* the breakout).
    pub volume_avg_bars: usize,
    /// Never look further back than this many bars for a pattern.
    pub lookback_bars: usize,
    /// A breakout must come within this many bars of the pattern's last point.
    pub max_bars_after_pattern: usize,
    /// "Forming" watchlist: patterns whose close is within this % below the breakout level.
    pub near_breakout_pct: f64,

    pub double_bottom: DoubleBottomConfig,
    pub triple_bottom: TripleBottomConfig,
    pub inverse_head_shoulders: HeadShouldersConfig,
    pub cup_handle: CupHandleConfig,
    pub rounding_bottom: RoundingBottomConfig,
    pub ascending_triangle: AscendingTriangleConfig,
    pub symmetrical_triangle: TriangleConfig,
    pub falling_wedge: TriangleConfig,
    pub rectangle: RectangleConfig,
    pub trendline: TrendlineConfig,
    pub bull_flag: FlagConfig,
    pub bull_pennant: FlagConfig,
    pub high_tight_flag: FlagConfig,
    pub vcp: VcpConfig,
    pub resistance_zone: ZoneConfig,
}

impl Default for PatternConfig {
    fn default() -> Self {
        PatternConfig {
            pivots: PivotConfig::default(),
            breakout_volume_ratio: 1.5,
            volume_avg_bars: 20,
            lookback_bars: 250,
            max_bars_after_pattern: 40,
            near_breakout_pct: 3.0,
            double_bottom: DoubleBottomConfig::default(),
            triple_bottom: TripleBottomConfig::default(),
            inverse_head_shoulders: HeadShouldersConfig::default(),
            cup_handle: CupHandleConfig::default(),
            rounding_bottom: RoundingBottomConfig::default(),
            ascending_triangle: AscendingTriangleConfig::default(),
            symmetrical_triangle: TriangleConfig::default(),
            falling_wedge: TriangleConfig::default(),
            rectangle: RectangleConfig::default(),
            trendline: TrendlineConfig::default(),
            bull_flag: FlagConfig::default(),
            bull_pennant: FlagConfig::default(),
            high_tight_flag: FlagConfig::high_tight(),
            vcp: VcpConfig::default(),
            resistance_zone: ZoneConfig::default(),
        }
    }
}

impl PatternConfig {
    /// Whether a pattern kind is switched on in the config.
    pub fn is_enabled(&self, kind: PatternKind) -> bool {
        match kind {
            PatternKind::DoubleBottom => self.double_bottom.enabled,
            PatternKind::TripleBottom => self.triple_bottom.enabled,
            PatternKind::InverseHeadShoulders => self.inverse_head_shoulders.enabled,
            PatternKind::CupHandle => self.cup_handle.enabled,
            PatternKind::RoundingBottom => self.rounding_bottom.enabled,
            PatternKind::AscendingTriangle => self.ascending_triangle.enabled,
            PatternKind::SymmetricalTriangle => self.symmetrical_triangle.enabled,
            PatternKind::FallingWedge => self.falling_wedge.enabled,
            PatternKind::Rectangle => self.rectangle.enabled,
            PatternKind::TrendlineBreakout => self.trendline.enabled,
            PatternKind::BullFlag => self.bull_flag.enabled,
            PatternKind::BullPennant => self.bull_pennant.enabled,
            PatternKind::HighTightFlag => self.high_tight_flag.enabled,
            PatternKind::Vcp => self.vcp.enabled,
            PatternKind::ResistanceBreakout => self.resistance_zone.enabled,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DoubleBottomConfig {
    pub enabled: bool,
    /// The two lows may differ by at most this %.
    pub max_bottom_diff_pct: f64,
    /// The peak between them must be at least this % above the lower low.
    pub min_rise_pct: f64,
    pub min_width_bars: usize,
    pub max_width_bars: usize,
    /// Price should have fallen at least this % into the first low (it's a reversal pattern).
    pub min_prior_decline_pct: f64,
}

impl Default for DoubleBottomConfig {
    fn default() -> Self {
        DoubleBottomConfig {
            enabled: true,
            max_bottom_diff_pct: 4.0,
            min_rise_pct: 10.0,
            min_width_bars: 10,
            max_width_bars: 150,
            min_prior_decline_pct: 10.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TripleBottomConfig {
    pub enabled: bool,
    pub max_bottom_diff_pct: f64,
    pub min_rise_pct: f64,
    /// Minimum bars between consecutive lows.
    pub min_spacing_bars: usize,
    pub max_width_bars: usize,
}

impl Default for TripleBottomConfig {
    fn default() -> Self {
        TripleBottomConfig {
            enabled: true,
            max_bottom_diff_pct: 4.0,
            min_rise_pct: 8.0,
            min_spacing_bars: 8,
            max_width_bars: 200,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HeadShouldersConfig {
    pub enabled: bool,
    /// The head must be at least this % below both shoulders.
    pub min_head_depth_pct: f64,
    /// The two shoulders may differ by at most this %.
    pub max_shoulder_diff_pct: f64,
    /// Time from left shoulder to head vs head to right shoulder: at most this ratio either way.
    pub max_time_ratio: f64,
    /// The neckline may rise or fall at most this % from shoulder to shoulder.
    pub max_neckline_change_pct: f64,
    pub min_width_bars: usize,
    pub max_width_bars: usize,
}

impl Default for HeadShouldersConfig {
    fn default() -> Self {
        HeadShouldersConfig {
            enabled: true,
            min_head_depth_pct: 3.0,
            max_shoulder_diff_pct: 6.0,
            max_time_ratio: 2.5,
            max_neckline_change_pct: 8.0,
            min_width_bars: 15,
            max_width_bars: 200,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CupHandleConfig {
    pub enabled: bool,
    pub min_depth_pct: f64,
    pub max_depth_pct: f64,
    /// The right rim must be within this % of the left rim.
    pub rim_tolerance_pct: f64,
    pub min_cup_bars: usize,
    pub max_cup_bars: usize,
    pub max_handle_depth_pct: f64,
    pub min_handle_bars: usize,
    pub max_handle_bars: usize,
    /// Share of cup bars whose close sits in the bottom third of the cup.
    /// A straight "V" scores about 0.33; a round "U" about 0.5+.
    pub min_roundness: f64,
    /// Rise into the left rim (cups are continuation patterns).
    pub min_prior_rise_pct: f64,
}

impl Default for CupHandleConfig {
    fn default() -> Self {
        CupHandleConfig {
            enabled: true,
            min_depth_pct: 12.0,
            max_depth_pct: 50.0,
            rim_tolerance_pct: 5.0,
            min_cup_bars: 30,
            max_cup_bars: 250,
            max_handle_depth_pct: 15.0,
            min_handle_bars: 3,
            max_handle_bars: 40,
            min_roundness: 0.40,
            min_prior_rise_pct: 20.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RoundingBottomConfig {
    pub enabled: bool,
    pub min_depth_pct: f64,
    pub max_depth_pct: f64,
    pub min_bars: usize,
    pub max_bars: usize,
    pub min_roundness: f64,
}

impl Default for RoundingBottomConfig {
    fn default() -> Self {
        RoundingBottomConfig {
            enabled: true,
            min_depth_pct: 12.0,
            max_depth_pct: 50.0,
            min_bars: 40,
            max_bars: 250,
            min_roundness: 0.45,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AscendingTriangleConfig {
    pub enabled: bool,
    /// Swing highs within this % of each other count as one flat top.
    pub flat_tolerance_pct: f64,
    pub min_top_touches: usize,
    pub min_rising_lows: usize,
    pub min_bars: usize,
    pub max_bars: usize,
}

impl Default for AscendingTriangleConfig {
    fn default() -> Self {
        AscendingTriangleConfig {
            enabled: true,
            flat_tolerance_pct: 2.5,
            min_top_touches: 2,
            min_rising_lows: 2,
            min_bars: 15,
            max_bars: 150,
        }
    }
}

/// Shared by the symmetrical triangle and the falling wedge.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TriangleConfig {
    pub enabled: bool,
    /// Swing highs and swing lows each need at least this many touches.
    pub min_touches: usize,
    pub min_bars: usize,
    pub max_bars: usize,
}

impl Default for TriangleConfig {
    fn default() -> Self {
        TriangleConfig {
            enabled: true,
            min_touches: 2,
            min_bars: 15,
            max_bars: 150,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RectangleConfig {
    pub enabled: bool,
    pub flat_tolerance_pct: f64,
    pub min_height_pct: f64,
    pub max_height_pct: f64,
    pub min_bars: usize,
    pub max_bars: usize,
}

impl Default for RectangleConfig {
    fn default() -> Self {
        RectangleConfig {
            enabled: true,
            flat_tolerance_pct: 2.5,
            min_height_pct: 4.0,
            max_height_pct: 20.0,
            min_bars: 20,
            max_bars: 200,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TrendlineConfig {
    pub enabled: bool,
    /// Falling swing highs the line must touch.
    pub min_touches: usize,
    pub min_bars: usize,
    pub max_bars: usize,
    /// A swing high may poke above the line by at most this %.
    pub tolerance_pct: f64,
}

impl Default for TrendlineConfig {
    fn default() -> Self {
        TrendlineConfig {
            enabled: true,
            min_touches: 3,
            min_bars: 30,
            max_bars: 250,
            tolerance_pct: 1.0,
        }
    }
}

/// Shared by bull flag, bull pennant and high tight flag.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FlagConfig {
    pub enabled: bool,
    /// The flagpole: a rise of at least this %...
    pub pole_min_rise_pct: f64,
    /// ...within at most this many bars.
    pub pole_max_bars: usize,
    pub flag_min_bars: usize,
    pub flag_max_bars: usize,
    /// The flag may give back at most this fraction of the pole (0.5 = half).
    pub max_retrace: f64,
}

impl Default for FlagConfig {
    fn default() -> Self {
        FlagConfig {
            enabled: true,
            pole_min_rise_pct: 15.0,
            pole_max_bars: 15,
            flag_min_bars: 5,
            flag_max_bars: 20,
            max_retrace: 0.5,
        }
    }
}

impl FlagConfig {
    /// Bulkowski's high and tight flag: price nearly doubles in under two
    /// months, then pauses without giving much back.
    pub fn high_tight() -> Self {
        FlagConfig {
            enabled: true,
            pole_min_rise_pct: 90.0,
            pole_max_bars: 40,
            flag_min_bars: 5,
            flag_max_bars: 25,
            max_retrace: 0.25,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VcpConfig {
    pub enabled: bool,
    pub min_contractions: usize,
    pub min_first_depth_pct: f64,
    pub max_first_depth_pct: f64,
    pub max_final_depth_pct: f64,
    /// Each pullback must be at most this fraction of the one before it.
    pub max_contraction_ratio: f64,
    /// The contraction highs must stay within this % of the base's top.
    pub max_high_spread_pct: f64,
    /// Volume in the last contraction must be lower than in the first.
    pub require_volume_dryup: bool,
}

impl Default for VcpConfig {
    fn default() -> Self {
        VcpConfig {
            enabled: true,
            min_contractions: 2,
            min_first_depth_pct: 10.0,
            max_first_depth_pct: 40.0,
            max_final_depth_pct: 10.0,
            max_contraction_ratio: 0.8,
            max_high_spread_pct: 15.0,
            require_volume_dryup: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ZoneConfig {
    pub enabled: bool,
    /// Swing points within this % of each other form one zone.
    pub zone_width_pct: f64,
    pub min_touches: usize,
    pub lookback_bars: usize,
    /// Ignore a zone touched within the last few bars (it's still being tested).
    pub min_bars_since_touch: usize,
}

impl Default for ZoneConfig {
    fn default() -> Self {
        ZoneConfig {
            enabled: true,
            zone_width_pct: 1.5,
            min_touches: 3,
            lookback_bars: 250,
            min_bars_since_touch: 5,
        }
    }
}

// ---------------------------------------------------------------------------
// Strategies
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StrategyConfig {
    pub name: String,
    pub description: String,
    pub tradability: TradabilityConfig,
    pub trend: TrendConfig,
    pub setups: SetupsConfig,
    pub ranking: RankingConfig,
    pub plan: TradePlanConfig,
}

impl Default for StrategyConfig {
    fn default() -> Self {
        StrategyConfig {
            name: "unnamed".into(),
            description: String::new(),
            tradability: TradabilityConfig::default(),
            trend: TrendConfig::default(),
            setups: SetupsConfig::default(),
            ranking: RankingConfig::default(),
            plan: TradePlanConfig::default(),
        }
    }
}

/// Layer 1: can we actually trade it?
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TradabilityConfig {
    /// Average daily traded value (close x volume), in rupees.
    pub min_avg_traded_value: f64,
    pub avg_value_bars: usize,
    pub min_price: f64,
    /// Skip a bar with high == low: the stock was stuck at its circuit limit.
    pub skip_circuit_locked: bool,
}

impl Default for TradabilityConfig {
    fn default() -> Self {
        TradabilityConfig {
            min_avg_traded_value: 10.0e7,
            avg_value_bars: 20,
            min_price: 50.0,
            skip_circuit_locked: true,
        }
    }
}

/// Layer 2: is the stock in an uptrend? Each check can be switched off.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TrendConfig {
    /// Close must be above the SMA of this many bars (None = no check).
    pub close_above_sma: Option<usize>,
    /// Require SMA(fast) > SMA(slow).
    pub require_fast_above_slow: bool,
    pub fast_sma: usize,
    pub slow_sma: usize,
    /// Close within this % of its highest high (None = no check).
    pub max_pct_below_high: Option<f64>,
    pub high_lookback_bars: usize,
    /// Market regime: the benchmark index must close above its SMA of this
    /// many bars (None = no check). Breakouts fail far more often when the
    /// whole market is falling.
    pub index_above_sma: Option<usize>,
}

impl Default for TrendConfig {
    fn default() -> Self {
        TrendConfig {
            close_above_sma: Some(50),
            require_fast_above_slow: true,
            fast_sma: 50,
            slow_sma: 200,
            max_pct_below_high: Some(25.0),
            high_lookback_bars: 252,
            index_above_sma: None,
        }
    }
}

/// Layer 3: what triggers a signal. Any enabled setup can fire.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SetupsConfig {
    /// Chart-pattern breakouts. An empty list means "every enabled pattern".
    pub chart_patterns: Option<Vec<PatternKind>>,
    pub breakout: Option<BreakoutSetup>,
    pub pullback: Option<PullbackSetup>,
    pub squeeze: Option<SqueezeSetup>,
}

impl Default for SetupsConfig {
    fn default() -> Self {
        SetupsConfig {
            chart_patterns: Some(Vec::new()),
            breakout: None,
            pullback: None,
            squeeze: None,
        }
    }
}

/// Close above the highest high of the previous `lookback_bars` bars.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BreakoutSetup {
    pub lookback_bars: usize,
    pub volume_ratio: f64,
}

impl Default for BreakoutSetup {
    fn default() -> Self {
        BreakoutSetup {
            lookback_bars: 20,
            volume_ratio: 1.5,
        }
    }
}

/// A dip to the moving average in an uptrend, then a bounce.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PullbackSetup {
    pub ema_bars: usize,
    /// The low must come within this % of the EMA...
    pub touch_tolerance_pct: f64,
    /// ...at some point in the last this-many bars.
    pub touch_within_bars: usize,
    pub rsi_bars: usize,
    pub rsi_min: f64,
    pub rsi_max: f64,
}

impl Default for PullbackSetup {
    fn default() -> Self {
        PullbackSetup {
            ema_bars: 20,
            touch_tolerance_pct: 1.0,
            touch_within_bars: 3,
            rsi_bars: 14,
            rsi_min: 40.0,
            rsi_max: 65.0,
        }
    }
}

/// Bollinger Bands at their narrowest in months, then a close above the upper band.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SqueezeSetup {
    pub bb_bars: usize,
    pub bb_k: f64,
    /// The previous bar's band width must be within `width_margin_pct` of
    /// its lowest value over this many bars.
    pub lookback_bars: usize,
    pub width_margin_pct: f64,
    pub volume_ratio: f64,
}

impl Default for SqueezeSetup {
    fn default() -> Self {
        SqueezeSetup {
            bb_bars: 20,
            bb_k: 2.0,
            lookback_bars: 120,
            width_margin_pct: 10.0,
            volume_ratio: 1.2,
        }
    }
}

/// Layer 4: how candidates are scored (0..100). Weights don't need to sum to 1.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RankingConfig {
    pub relative_strength: f64,
    pub volume: f64,
    pub pattern_quality: f64,
    pub candlestick: f64,
    /// Relative strength vs the index over these two windows (~3 and ~6 months of daily bars).
    pub rs_short_bars: usize,
    pub rs_long_bars: usize,
    /// Volume ratio = this bar's volume / average of this many bars before it.
    pub volume_avg_bars: usize,
    /// Drop signals scoring below this (0 = keep everything).
    pub min_score: f64,
}

impl Default for RankingConfig {
    fn default() -> Self {
        RankingConfig {
            relative_strength: 0.35,
            volume: 0.2,
            pattern_quality: 0.35,
            candlestick: 0.1,
            rs_short_bars: 63,
            rs_long_bars: 126,
            volume_avg_bars: 20,
            min_score: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopMethod {
    /// Just below the pattern's protective low (falls back to ATR if too wide).
    Structure,
    /// entry - atr_multiple x ATR.
    Atr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitMode {
    /// Sell at entry + target_r x risk (or the stop, or after max_hold_bars).
    Target,
    /// No fixed target: the stop trails the highest close by trailing_atr_multiple x ATR.
    Trailing,
}

/// Layer 5: entry, stop, target and sizing.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TradePlanConfig {
    pub stop: StopMethod,
    pub atr_bars: usize,
    pub atr_multiple: f64,
    /// A structure stop is placed this % below the protective low.
    pub stop_buffer_pct: f64,
    /// Use the ATR stop instead if the structure stop is further than this %.
    pub max_risk_pct: f64,
    pub target_r: f64,
    pub exit: ExitMode,
    pub trailing_atr_multiple: f64,
    pub max_hold_bars: usize,
}

impl Default for TradePlanConfig {
    fn default() -> Self {
        TradePlanConfig {
            stop: StopMethod::Structure,
            atr_bars: 14,
            atr_multiple: 2.0,
            stop_buffer_pct: 0.5,
            max_risk_pct: 10.0,
            target_r: 2.0,
            exit: ExitMode::Target,
            trailing_atr_multiple: 3.0,
            max_hold_bars: 60,
        }
    }
}

// ---------------------------------------------------------------------------
// Backtest
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[derive(Default)]
pub struct BacktestConfig {
    /// Only signals from this time on (epoch ms, None = from the start).
    pub start_ts: Option<i64>,
    /// Trades entered before this time are "train", the rest "test" (None = no split).
    pub split_ts: Option<i64>,
    pub costs: CostConfig,
    pub portfolio: PortfolioConfig,
}

/// Indian equity-delivery charges. Percentages are of the traded value.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CostConfig {
    pub brokerage_pct: f64,
    /// Cap on brokerage per order, in rupees.
    pub brokerage_max: f64,
    /// Securities Transaction Tax, charged on both buy and sell for delivery.
    pub stt_pct: f64,
    pub exchange_pct: f64,
    pub sebi_pct: f64,
    /// Stamp duty, buy side only.
    pub stamp_pct: f64,
    /// GST, charged on brokerage + exchange + SEBI fees.
    pub gst_pct: f64,
    /// Assumed price slippage on every fill, each side.
    pub slippage_pct: f64,
    /// Order size used to turn the rupee brokerage cap into a % for per-trade stats.
    pub typical_order_value: f64,
}

impl Default for CostConfig {
    fn default() -> Self {
        CostConfig {
            brokerage_pct: 0.0,
            brokerage_max: 20.0,
            stt_pct: 0.1,
            exchange_pct: 0.00297,
            sebi_pct: 0.0001,
            stamp_pct: 0.015,
            gst_pct: 18.0,
            slippage_pct: 0.1,
            typical_order_value: 100_000.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PortfolioConfig {
    pub initial_capital: f64,
    pub risk_per_trade_pct: f64,
    pub max_positions: usize,
    /// No single position larger than this % of equity.
    pub max_position_pct: f64,
}

impl Default for PortfolioConfig {
    fn default() -> Self {
        PortfolioConfig {
            initial_capital: 1_000_000.0,
            risk_per_trade_pct: 1.0,
            max_positions: 10,
            max_position_pct: 20.0,
        }
    }
}
