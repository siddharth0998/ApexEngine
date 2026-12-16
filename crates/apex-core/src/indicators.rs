//! Technical indicators.
//!
//! Every function takes slices (`&[f64]`) and returns a `Vec<f64>` of the
//! same length. Bars before an indicator has enough data are `f64::NAN`
//! ("not a number"), so index `i` of the output always lines up with bar `i`.
//!
//! All indicators are *causal*: the value at bar `i` only uses bars `0..=i`.
//! That is what makes backtests honest (no peeking at the future).
//!
//! Periods are counted in bars, never days, so these work on any timeframe.

use std::collections::VecDeque;

/// Simple moving average: the mean of the last `period` values.
///
/// A NaN input (e.g. the benchmark before its first bar) makes every window
/// containing it NaN, and nothing after: NaNs are kept out of the running
/// sum, which would otherwise stay NaN forever.
pub fn sma(values: &[f64], period: usize) -> Vec<f64> {
    let mut out = vec![f64::NAN; values.len()];
    if period == 0 {
        return out;
    }
    let mut running_sum = 0.0;
    let mut nans_in_window = 0;
    for i in 0..values.len() {
        if values[i].is_nan() {
            nans_in_window += 1;
        } else {
            running_sum += values[i];
        }
        if i >= period {
            // Drop the value leaving the window.
            let leaving = values[i - period];
            if leaving.is_nan() {
                nans_in_window -= 1;
            } else {
                running_sum -= leaving;
            }
        }
        if i + 1 >= period && nans_in_window == 0 {
            out[i] = running_sum / period as f64;
        }
    }
    out
}

/// Exponential moving average. Seeded with the SMA of the first `period`
/// values, then `ema = previous + alpha * (value - previous)` with
/// `alpha = 2 / (period + 1)`.
pub fn ema(values: &[f64], period: usize) -> Vec<f64> {
    smoothed(values, period, 2.0 / (period as f64 + 1.0))
}

/// Wilder's smoothing (also called RMA): like an EMA with `alpha = 1 / period`.
/// RSI and ATR use it.
pub fn wilder(values: &[f64], period: usize) -> Vec<f64> {
    smoothed(values, period, 1.0 / period as f64)
}

/// Shared code for EMA and Wilder smoothing.
fn smoothed(values: &[f64], period: usize, alpha: f64) -> Vec<f64> {
    let mut out = vec![f64::NAN; values.len()];
    if period == 0 || values.len() < period {
        return out;
    }
    let seed: f64 = values[..period].iter().sum::<f64>() / period as f64;
    out[period - 1] = seed;
    for i in period..values.len() {
        out[i] = out[i - 1] + alpha * (values[i] - out[i - 1]);
    }
    out
}

/// Relative Strength Index (Wilder), 0..100.
///
/// The first value is at bar `period`, because it needs `period` price
/// *changes*, and the first change is between bars 0 and 1.
pub fn rsi(close: &[f64], period: usize) -> Vec<f64> {
    let n = close.len();
    let mut out = vec![f64::NAN; n];
    if period == 0 || n <= period {
        return out;
    }
    // Average gain and loss over the first `period` changes.
    let mut avg_gain = 0.0;
    let mut avg_loss = 0.0;
    for i in 1..=period {
        let change = close[i] - close[i - 1];
        avg_gain += change.max(0.0);
        avg_loss += (-change).max(0.0);
    }
    avg_gain /= period as f64;
    avg_loss /= period as f64;
    out[period] = rsi_from_averages(avg_gain, avg_loss);

    let p = period as f64;
    for i in (period + 1)..n {
        let change = close[i] - close[i - 1];
        avg_gain = (avg_gain * (p - 1.0) + change.max(0.0)) / p;
        avg_loss = (avg_loss * (p - 1.0) + (-change).max(0.0)) / p;
        out[i] = rsi_from_averages(avg_gain, avg_loss);
    }
    out
}

fn rsi_from_averages(avg_gain: f64, avg_loss: f64) -> f64 {
    if avg_loss == 0.0 {
        if avg_gain == 0.0 { 50.0 } else { 100.0 }
    } else {
        100.0 - 100.0 / (1.0 + avg_gain / avg_loss)
    }
}

/// True range of each bar: the largest of high-low, |high - previous close|
/// and |low - previous close|. The first bar has no previous close, so it's
/// just high - low.
pub fn true_range(high: &[f64], low: &[f64], close: &[f64]) -> Vec<f64> {
    (0..high.len())
        .map(|i| {
            let range = high[i] - low[i];
            if i == 0 {
                range
            } else {
                let prev = close[i - 1];
                range.max((high[i] - prev).abs()).max((low[i] - prev).abs())
            }
        })
        .collect()
}

/// Average True Range (Wilder's smoothing of the true range).
pub fn atr(high: &[f64], low: &[f64], close: &[f64], period: usize) -> Vec<f64> {
    wilder(&true_range(high, low, close), period)
}

/// Highest value of the last `period` values (including the current one).
pub fn rolling_max(values: &[f64], period: usize) -> Vec<f64> {
    rolling_extreme(values, period, |new, old| new >= old)
}

/// Lowest value of the last `period` values (including the current one).
pub fn rolling_min(values: &[f64], period: usize) -> Vec<f64> {
    rolling_extreme(values, period, |new, old| new <= old)
}

/// Sliding-window max/min in O(n) using a "monotonic deque".
///
/// The deque holds indices of values that could still become the window's
/// extreme. When a new value arrives, every older value it beats can never
/// be the extreme again (the new one is both better *and* stays in the
/// window longer), so those are popped off the back. The front is always the
/// current extreme; it's dropped once it slides out of the window.
///
/// `beats` is a *closure*: a small inline function passed as an argument.
/// `impl Fn(f64, f64) -> bool` means "any function taking two f64s and
/// returning a bool".
fn rolling_extreme(values: &[f64], period: usize, beats: impl Fn(f64, f64) -> bool) -> Vec<f64> {
    let mut out = vec![f64::NAN; values.len()];
    if period == 0 {
        return out;
    }
    let mut window: VecDeque<usize> = VecDeque::new();
    for i in 0..values.len() {
        while let Some(&back) = window.back() {
            if beats(values[i], values[back]) {
                window.pop_back();
            } else {
                break;
            }
        }
        window.push_back(i);
        if let Some(&front) = window.front()
            && front + period <= i
        {
            window.pop_front();
        }
        if i + 1 >= period {
            out[i] = values[*window.front().unwrap()];
        }
    }
    out
}

/// Population standard deviation of the last `period` values.
pub fn rolling_std(values: &[f64], period: usize) -> Vec<f64> {
    let mean = sma(values, period);
    let mut out = vec![f64::NAN; values.len()];
    for i in 0..values.len() {
        if mean[i].is_nan() {
            continue;
        }
        let window = &values[i + 1 - period..=i];
        let variance = window.iter().map(|v| (v - mean[i]).powi(2)).sum::<f64>() / period as f64;
        out[i] = variance.sqrt();
    }
    out
}

/// Bollinger Bands: middle = SMA, upper/lower = middle ± k standard deviations.
pub struct Bollinger {
    pub middle: Vec<f64>,
    pub upper: Vec<f64>,
    pub lower: Vec<f64>,
    /// Band width relative to the middle: (upper - lower) / middle.
    /// Small values mean a quiet, "squeezed" market.
    pub width: Vec<f64>,
}

pub fn bollinger(close: &[f64], period: usize, k: f64) -> Bollinger {
    let middle = sma(close, period);
    let std = rolling_std(close, period);
    let upper: Vec<f64> = middle.iter().zip(&std).map(|(m, s)| m + k * s).collect();
    let lower: Vec<f64> = middle.iter().zip(&std).map(|(m, s)| m - k * s).collect();
    let width = (0..close.len())
        .map(|i| (upper[i] - lower[i]) / middle[i])
        .collect();
    Bollinger {
        middle,
        upper,
        lower,
        width,
    }
}

/// Percentage change over `period` bars: (value[i] / value[i - period] - 1) * 100.
pub fn pct_change(values: &[f64], period: usize) -> Vec<f64> {
    (0..values.len())
        .map(|i| {
            if i >= period && values[i - period] > 0.0 {
                (values[i] / values[i - period] - 1.0) * 100.0
            } else {
                f64::NAN
            }
        })
        .collect()
}

/// Line the benchmark index up with a stock's bars.
///
/// For each stock timestamp, take the index close at that time, or the most
/// recent one before it (NaN if the index has no data yet). `index_ts` must
/// be sorted. Both series move forward together, so this is a single pass.
pub fn align_to(stock_ts: &[i64], index_ts: &[i64], index_close: &[f64]) -> Vec<f64> {
    let mut out = vec![f64::NAN; stock_ts.len()];
    let mut j = 0; // position in the index series
    for (i, &ts) in stock_ts.iter().enumerate() {
        while j + 1 < index_ts.len() && index_ts[j + 1] <= ts {
            j += 1;
        }
        if !index_ts.is_empty() && index_ts[j] <= ts {
            out[i] = index_close[j];
        }
    }
    out
}

/// Relative strength: the stock's % return over `period` bars minus the
/// index's % return over the same bars. +20 means it beat the index by 20
/// percentage points.
pub fn relative_strength(close: &[f64], aligned_index_close: &[f64], period: usize) -> Vec<f64> {
    let stock = pct_change(close, period);
    let index = pct_change(aligned_index_close, period);
    stock.iter().zip(&index).map(|(s, x)| s - x).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compare two series, treating NaN == NaN as equal.
    fn assert_close(actual: &[f64], expected: &[f64], tolerance: f64) {
        assert_eq!(actual.len(), expected.len(), "length differs");
        for (i, (a, e)) in actual.iter().zip(expected).enumerate() {
            let both_nan = a.is_nan() && e.is_nan();
            assert!(
                both_nan || (a - e).abs() <= tolerance,
                "bar {i}: got {a}, expected {e}"
            );
        }
    }

    const NAN: f64 = f64::NAN;

    #[test]
    fn sma_known_values() {
        let v = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_close(&sma(&v, 3), &[NAN, NAN, 2.0, 3.0, 4.0], 1e-12);
        // A leading NaN only affects the windows that contain it.
        let v = [NAN, 2.0, 3.0, 4.0, 5.0];
        assert_close(&sma(&v, 2), &[NAN, NAN, 2.5, 3.5, 4.5], 1e-12);
    }

    #[test]
    fn ema_known_values() {
        // Seed = SMA(1,2,3) = 2. alpha = 2/(3+1) = 0.5.
        // bar 3: 2 + 0.5*(4-2) = 3;  bar 4: 3 + 0.5*(5-3) = 4;  bar 5: 4 + 0.5*(10-4) = 7
        let v = [1.0, 2.0, 3.0, 4.0, 5.0, 10.0];
        assert_close(&ema(&v, 3), &[NAN, NAN, 2.0, 3.0, 4.0, 7.0], 1e-12);
    }

    #[test]
    fn rsi_matches_wilder_on_stockcharts_example() {
        // Closing prices from StockCharts' RSI worked example. The expected
        // values were computed independently with plain Python loops using
        // Wilder's formula.
        let close = [
            44.34, 44.09, 44.15, 43.61, 44.33, 44.83, 45.10, 45.42, 45.84, 46.08, 45.89, 46.03,
            45.61, 46.28, 46.28, 46.00, 46.03, 46.41, 46.22, 45.64, 46.21, 46.25, 45.71, 46.45,
            45.78, 45.35, 44.03, 44.18, 44.22, 44.57, 43.42, 42.66, 43.13,
        ];
        let expected_from_bar_14 = [
            70.46, 66.25, 66.48, 69.35, 66.29, 57.92, 62.88, 63.21, 56.01, 62.34, 54.67, 50.39,
            40.02, 41.49, 41.90, 45.50, 37.32, 33.09, 37.79,
        ];
        let result = rsi(&close, 14);
        assert!(result[13].is_nan());
        assert_close(&result[14..], &expected_from_bar_14, 0.006);
    }

    #[test]
    fn rsi_extremes() {
        let rising: Vec<f64> = (0..20).map(|i| 100.0 + i as f64).collect();
        assert_eq!(rsi(&rising, 14)[19], 100.0);
        let flat = [10.0; 20];
        assert_eq!(rsi(&flat, 14)[19], 50.0);
    }

    #[test]
    fn atr_known_values() {
        // Hand-computed with period 3:
        //   TR = [2, 3, 2, 4]   (bar 1: high 12 - prev close 9 = 3; bar 3: prev close 11 - low 7 = 4)
        //   ATR[2] = (2+3+2)/3 = 2.3333;  ATR[3] = (2.3333*2 + 4)/3 = 2.8889
        let high = [10.0, 12.0, 12.0, 11.0];
        let low = [8.0, 10.0, 10.0, 7.0];
        let close = [9.0, 11.0, 11.0, 8.0];
        assert_close(
            &true_range(&high, &low, &close),
            &[2.0, 3.0, 2.0, 4.0],
            1e-12,
        );
        assert_close(
            &atr(&high, &low, &close, 3),
            &[NAN, NAN, 7.0 / 3.0, (14.0 / 3.0 + 4.0) / 3.0],
            1e-12,
        );
    }

    #[test]
    fn rolling_max_and_min() {
        let v = [3.0, 1.0, 4.0, 1.0, 5.0, 9.0, 2.0, 6.0];
        assert_close(
            &rolling_max(&v, 3),
            &[NAN, NAN, 4.0, 4.0, 5.0, 9.0, 9.0, 9.0],
            0.0,
        );
        assert_close(
            &rolling_min(&v, 3),
            &[NAN, NAN, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0],
            0.0,
        );
        // Brute force agrees on a longer, wigglier series.
        let long: Vec<f64> = (0..200).map(|i| ((i * 37) % 101) as f64).collect();
        let fast = rolling_max(&long, 20);
        for i in 19..long.len() {
            let slow = long[i - 19..=i].iter().cloned().fold(f64::MIN, f64::max);
            assert_eq!(fast[i], slow);
        }
    }

    #[test]
    fn bollinger_known_values() {
        // Window [2, 4, 4, 4, 5, 5, 7, 9]: mean 5, population std 2.
        let close = [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0];
        let bands = bollinger(&close, 8, 2.0);
        assert_eq!(bands.middle[7], 5.0);
        assert_eq!(bands.upper[7], 9.0);
        assert_eq!(bands.lower[7], 1.0);
        assert_eq!(bands.width[7], 8.0 / 5.0);
        assert!(bands.width[6].is_nan());
    }

    #[test]
    fn relative_strength_against_aligned_index() {
        // The index has an extra timestamp (15) the stock doesn't; the stock
        // has one (40) the index doesn't. Alignment carries the last value forward.
        let index_ts = [10, 15, 20, 30];
        let index_close = [100.0, 101.0, 110.0, 121.0];
        let stock_ts = [10, 20, 30, 40];
        let aligned = align_to(&stock_ts, &index_ts, &index_close);
        assert_close(&aligned, &[100.0, 110.0, 121.0, 121.0], 0.0);

        let close = [50.0, 60.0, 66.0, 66.0];
        // Over 1 bar at bar 1: stock +20%, index +10% -> RS +10.
        let rs = relative_strength(&close, &aligned, 1);
        assert_close(&rs, &[NAN, 10.0, 0.0, 0.0], 1e-9);
        assert!(align_to(&[5], &index_ts, &index_close)[0].is_nan());
    }
}
