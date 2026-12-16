//! The core data model: the `Timeframe` of a bar, a single `Bar`, and a
//! `BarSeries` holding every bar for one symbol.
//!
//! Golden rule for the whole engine: **never assume bars are daily.**
//! Indicators and patterns count *bars*, not days. A "20-bar average volume"
//! then means the same thing on daily data and on 5-minute data, and adding
//! intraday timeframes later needs no rewrite.
//!
//! Timestamps are `i64` milliseconds since 1970-01-01 UTC (the "Unix epoch"),
//! marking the bar's *start*. A daily bar is stamped at 00:00 IST of its
//! trading date; a 5-minute bar at 09:15 IST is stamped 09:15 IST.

use std::fmt;
use std::str::FromStr;

// ---------------------------------------------------------------------------
// Timeframe
// ---------------------------------------------------------------------------

/// How much time one bar covers.
///
/// `#[derive(...)]` asks the compiler to write standard trait implementations
/// for us. A *trait* is Rust's version of an interface: a named set of
/// methods a type promises to provide.
///   * `Debug` – printable with `{:?}` (useful in tests and logs)
///   * `Clone, Copy` – the enum is tiny, so it is copied like an integer
///     instead of being "moved" (see the Rust book, chapter 4)
///   * `PartialEq, Eq` – comparable with `==`
///   * `Hash` – usable as a `HashMap` key
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Timeframe {
    Min1,
    Min5,
    Min15,
    Daily,
}

impl Timeframe {
    /// Every timeframe, smallest first.
    pub const ALL: [Timeframe; 4] = [
        Timeframe::Min1,
        Timeframe::Min5,
        Timeframe::Min15,
        Timeframe::Daily,
    ];

    /// Short name used in file names and YAML config, e.g. `"daily"`, `"5m"`.
    ///
    /// The return type `&'static str` is a borrowed string that lives for the
    /// whole program (`'static` is a *lifetime*). String literals written in
    /// the source code are baked into the binary, so they are always valid.
    pub fn as_str(self) -> &'static str {
        match self {
            Timeframe::Min1 => "1m",
            Timeframe::Min5 => "5m",
            Timeframe::Min15 => "15m",
            Timeframe::Daily => "daily",
        }
    }

    /// True for timeframes shorter than one trading session.
    pub fn is_intraday(self) -> bool {
        self != Timeframe::Daily
    }
}

/// Implementing `Display` lets us write `format!("{}", tf)` or `tf.to_string()`.
impl fmt::Display for Timeframe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Implementing `FromStr` lets us write `"daily".parse::<Timeframe>()`.
/// Parsing can fail, so it returns a `Result`: `Ok(value)` or `Err(error)`.
impl FromStr for Timeframe {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "1m" | "min1" => Ok(Timeframe::Min1),
            "5m" | "min5" => Ok(Timeframe::Min5),
            "15m" | "min15" => Ok(Timeframe::Min15),
            "daily" | "1d" | "d" => Ok(Timeframe::Daily),
            other => Err(format!("unknown timeframe '{other}'")),
        }
    }
}

// ---------------------------------------------------------------------------
// Bar
// ---------------------------------------------------------------------------

/// One OHLCV bar.
///
/// The symbol is deliberately *not* stored here: a series has thousands of
/// bars for the same symbol, so it lives once on `BarSeries` instead.
///
/// Volume is an `f64` (not an integer) because indicators divide and average
/// it constantly. An `f64` holds every whole number up to 2^53 exactly,
/// far more shares than any stock trades in one bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    /// Bar start time, milliseconds since the Unix epoch (UTC).
    pub ts: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

// ---------------------------------------------------------------------------
// BarSeries
// ---------------------------------------------------------------------------

/// All bars for one symbol at one timeframe, oldest first.
///
/// This is stored "column-wise" (a *struct of arrays*): one `Vec` per field
/// rather than one `Vec<Bar>`. Indicators read one field over and over
/// (e.g. an SMA only needs `close`), and keeping each field contiguous in
/// memory makes those loops fast and lets us hand a whole column to a
/// function as a plain slice `&[f64]`.
#[derive(Debug, Clone, PartialEq)]
pub struct BarSeries {
    pub symbol: String,
    pub timeframe: Timeframe,
    pub ts: Vec<i64>,
    pub open: Vec<f64>,
    pub high: Vec<f64>,
    pub low: Vec<f64>,
    pub close: Vec<f64>,
    pub volume: Vec<f64>,
}

/// Things that can be wrong with a series. Returned by `BarSeries::validate`.
#[derive(Debug, Clone, PartialEq)]
pub enum BarError {
    /// The column vectors don't all have the same length.
    LengthMismatch,
    /// `ts[index]` is not strictly later than `ts[index - 1]`.
    NotSorted { index: usize },
    /// Prices at `index` are NaN, non-positive, or high/low don't bracket
    /// open/close.
    BadPrices { index: usize },
}

impl fmt::Display for BarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BarError::LengthMismatch => write!(f, "columns have different lengths"),
            BarError::NotSorted { index } => {
                write!(f, "timestamps not strictly increasing at bar {index}")
            }
            BarError::BadPrices { index } => write!(f, "invalid OHLC prices at bar {index}"),
        }
    }
}

/// Marks `BarError` as a proper error type, so it works with `?` and
/// error-handling libraries.
impl std::error::Error for BarError {}

impl BarSeries {
    /// An empty series.
    ///
    /// `impl Into<String>` means "anything convertible into a `String`", so
    /// callers can pass either `"TCS"` (a `&str`) or an owned `String`.
    pub fn new(symbol: impl Into<String>, timeframe: Timeframe) -> Self {
        BarSeries {
            symbol: symbol.into(),
            timeframe,
            ts: Vec::new(),
            open: Vec::new(),
            high: Vec::new(),
            low: Vec::new(),
            close: Vec::new(),
            volume: Vec::new(),
        }
    }

    /// Build a series from a slice of bars (handy in tests).
    ///
    /// `&[Bar]` is a *slice*: a borrowed view into some bars owned elsewhere.
    /// We only read them, so we don't need to take ownership.
    pub fn from_bars(symbol: impl Into<String>, timeframe: Timeframe, bars: &[Bar]) -> Self {
        let mut series = BarSeries::new(symbol, timeframe);
        for bar in bars {
            series.push(*bar); // `*bar` copies the Bar out of the borrowed slice
        }
        series
    }

    /// Append one bar at the end.
    pub fn push(&mut self, bar: Bar) {
        self.ts.push(bar.ts);
        self.open.push(bar.open);
        self.high.push(bar.high);
        self.low.push(bar.low);
        self.close.push(bar.close);
        self.volume.push(bar.volume);
    }

    /// Number of bars.
    pub fn len(&self) -> usize {
        self.ts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ts.is_empty()
    }

    /// Read bar `i` back as a `Bar`. Panics if `i` is out of range.
    pub fn bar(&self, i: usize) -> Bar {
        Bar {
            ts: self.ts[i],
            open: self.open[i],
            high: self.high[i],
            low: self.low[i],
            close: self.close[i],
            volume: self.volume[i],
        }
    }

    /// Check the series is internally consistent. Returns the first problem
    /// found, or `Ok(())` if everything is fine.
    pub fn validate(&self) -> Result<(), BarError> {
        let n = self.ts.len();
        let all_same_length = [
            self.open.len(),
            self.high.len(),
            self.low.len(),
            self.close.len(),
            self.volume.len(),
        ]
        .iter()
        .all(|&len| len == n);
        if !all_same_length {
            return Err(BarError::LengthMismatch);
        }

        for i in 0..n {
            if i > 0 && self.ts[i] <= self.ts[i - 1] {
                return Err(BarError::NotSorted { index: i });
            }
            if !prices_look_valid(&self.bar(i)) {
                return Err(BarError::BadPrices { index: i });
            }
        }
        Ok(())
    }
}

/// True if a bar's prices are finite, positive, and high/low bracket open/close.
fn prices_look_valid(bar: &Bar) -> bool {
    let prices = [bar.open, bar.high, bar.low, bar.close];
    let finite_and_positive = prices.iter().all(|p| p.is_finite() && *p > 0.0);
    finite_and_positive
        && bar.high >= bar.open.max(bar.close)
        && bar.low <= bar.open.min(bar.close)
        && bar.volume >= 0.0
}

// ---------------------------------------------------------------------------
// Tests – run with `cargo test`
// ---------------------------------------------------------------------------

// `#[cfg(test)]` means this module is only compiled when running tests.
#[cfg(test)]
mod tests {
    use super::*; // bring everything from the parent module into scope

    fn bar(ts: i64, close: f64) -> Bar {
        Bar {
            ts,
            open: close,
            high: close + 1.0,
            low: close - 1.0,
            close,
            volume: 1000.0,
        }
    }

    #[test]
    fn timeframe_round_trips_through_strings() {
        for tf in Timeframe::ALL {
            let parsed: Timeframe = tf.as_str().parse().unwrap();
            assert_eq!(parsed, tf);
        }
        assert_eq!("DAILY".parse::<Timeframe>(), Ok(Timeframe::Daily));
        assert!("2h".parse::<Timeframe>().is_err());
        assert!(Timeframe::Min5.is_intraday());
        assert!(!Timeframe::Daily.is_intraday());
    }

    #[test]
    fn series_push_and_read_back() {
        let bars = [bar(1, 100.0), bar(2, 101.0), bar(3, 102.0)];
        let series = BarSeries::from_bars("TCS", Timeframe::Daily, &bars);
        assert_eq!(series.len(), 3);
        assert_eq!(series.bar(1), bars[1]);
        assert_eq!(series.close, vec![100.0, 101.0, 102.0]);
        assert_eq!(series.validate(), Ok(()));
    }

    #[test]
    fn validate_catches_unsorted_timestamps() {
        let series = BarSeries::from_bars("X", Timeframe::Daily, &[bar(5, 10.0), bar(5, 11.0)]);
        assert_eq!(series.validate(), Err(BarError::NotSorted { index: 1 }));
    }

    #[test]
    fn validate_catches_bad_prices() {
        let mut broken = bar(2, 10.0);
        broken.high = 9.0; // high below close: impossible
        let series = BarSeries::from_bars("X", Timeframe::Daily, &[bar(1, 10.0), broken]);
        assert_eq!(series.validate(), Err(BarError::BadPrices { index: 1 }));
    }

    #[test]
    fn validate_catches_length_mismatch() {
        let mut series = BarSeries::from_bars("X", Timeframe::Daily, &[bar(1, 10.0)]);
        series.close.push(11.0);
        assert_eq!(series.validate(), Err(BarError::LengthMismatch));
    }
}
