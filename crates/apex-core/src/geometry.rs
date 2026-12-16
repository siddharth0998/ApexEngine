//! Small geometric helpers used by the pattern detectors:
//!   * `RangeQuery` – highest high / lowest low / highest close between two bars, in O(1).
//!   * `Line` – a straight line through bar space (trendlines, necklines).
//!   * `fit_line` – least-squares regression line.

/// Answers "highest value between bars a and b" in constant time.
///
/// It's a *sparse table*: `levels[k][i]` holds the max of the 2^k values
/// starting at `i`. Any range `a..=b` is covered by two (possibly
/// overlapping) power-of-two blocks, and max(overlap) is still the max.
/// Building takes O(n log n); every query after that is O(1). Pattern
/// detectors ask thousands of these questions per stock, so it pays off.
pub struct RangeMax {
    levels: Vec<Vec<f64>>,
}

impl RangeMax {
    pub fn new(values: &[f64]) -> Self {
        let mut levels = vec![values.to_vec()];
        let mut width = 1;
        while width * 2 <= values.len() {
            let previous = levels.last().unwrap();
            let next: Vec<f64> = (0..=values.len() - width * 2)
                .map(|i| previous[i].max(previous[i + width]))
                .collect();
            levels.push(next);
            width *= 2;
        }
        RangeMax { levels }
    }

    /// Highest value in `a..=b`. Requires `a <= b < len`.
    pub fn max(&self, a: usize, b: usize) -> f64 {
        let span = b - a + 1;
        let k = (usize::BITS - 1 - span.leading_zeros()) as usize; // floor(log2(span))
        self.levels[k][a].max(self.levels[k][b + 1 - (1 << k)])
    }
}

/// All the range queries a pattern detector needs for one stock.
pub struct RangeQuery {
    high: RangeMax,
    neg_low: RangeMax, // max of -low == -(min of low)
    close: RangeMax,
}

impl RangeQuery {
    pub fn new(high: &[f64], low: &[f64], close: &[f64]) -> Self {
        let negated: Vec<f64> = low.iter().map(|v| -v).collect();
        RangeQuery {
            high: RangeMax::new(high),
            neg_low: RangeMax::new(&negated),
            close: RangeMax::new(close),
        }
    }

    pub fn max_high(&self, a: usize, b: usize) -> f64 {
        self.high.max(a, b)
    }

    pub fn min_low(&self, a: usize, b: usize) -> f64 {
        -self.neg_low.max(a, b)
    }

    pub fn max_close(&self, a: usize, b: usize) -> f64 {
        self.close.max(a, b)
    }
}

/// A straight line `price = y0 + slope * (bar - x0)`.
///
/// `#[derive(Clone, Copy)]` because it's just three numbers; copying is free.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub x0: f64,
    pub y0: f64,
    pub slope: f64,
}

impl Line {
    /// A horizontal line at `price`.
    pub fn flat(price: f64) -> Self {
        Line {
            x0: 0.0,
            y0: price,
            slope: 0.0,
        }
    }

    /// The line through two points (bar index, price).
    pub fn through(x1: usize, y1: f64, x2: usize, y2: f64) -> Self {
        let slope = if x2 == x1 {
            0.0
        } else {
            (y2 - y1) / (x2 as f64 - x1 as f64)
        };
        Line {
            x0: x1 as f64,
            y0: y1,
            slope,
        }
    }

    pub fn at(&self, bar: usize) -> f64 {
        self.y0 + self.slope * (bar as f64 - self.x0)
    }

    /// Slope as % of price per bar (comparable across stocks).
    pub fn slope_pct(&self, bar: usize) -> f64 {
        let price = self.at(bar);
        if price > 0.0 {
            self.slope / price * 100.0
        } else {
            0.0
        }
    }

    /// The same slope, shifted up just enough that every value lies on or below it.
    pub fn raised_above(&self, xs: impl Iterator<Item = (usize, f64)>) -> Self {
        let lift = xs.map(|(x, y)| y - self.at(x)).fold(0.0_f64, f64::max);
        Line {
            y0: self.y0 + lift,
            ..*self
        }
    }

    /// The same slope, shifted down just enough that every value lies on or above it.
    pub fn lowered_below(&self, xs: impl Iterator<Item = (usize, f64)>) -> Self {
        let drop = xs.map(|(x, y)| self.at(x) - y).fold(0.0_f64, f64::max);
        Line {
            y0: self.y0 - drop,
            ..*self
        }
    }
}

/// Least-squares regression line through `values[start..=end]` (x = bar index).
pub fn fit_line(values: &[f64], start: usize, end: usize) -> Line {
    let n = (end - start + 1) as f64;
    let mean_x = (start + end) as f64 / 2.0;
    let mean_y = values[start..=end].iter().sum::<f64>() / n;
    let mut covariance = 0.0;
    let mut variance = 0.0;
    for (offset, y) in values[start..=end].iter().enumerate() {
        let dx = (start + offset) as f64 - mean_x;
        covariance += dx * (y - mean_y);
        variance += dx * dx;
    }
    let slope = if variance > 0.0 {
        covariance / variance
    } else {
        0.0
    };
    Line {
        x0: mean_x,
        y0: mean_y,
        slope,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_queries_match_brute_force() {
        let values: Vec<f64> = (0..100).map(|i| ((i * 53) % 97) as f64).collect();
        let lows: Vec<f64> = values.iter().map(|v| v - 1.0).collect();
        let q = RangeQuery::new(&values, &lows, &values);
        for a in 0..100 {
            for b in a..100 {
                let max = values[a..=b].iter().cloned().fold(f64::MIN, f64::max);
                let min = lows[a..=b].iter().cloned().fold(f64::MAX, f64::min);
                assert_eq!(q.max_high(a, b), max);
                assert_eq!(q.min_low(a, b), min);
            }
        }
    }

    #[test]
    fn lines_and_regression() {
        let line = Line::through(10, 100.0, 20, 90.0);
        assert_eq!(line.at(30), 80.0);
        assert_eq!(line.slope, -1.0);

        let values: Vec<f64> = (0..10).map(|i| 5.0 + 2.0 * i as f64).collect();
        let fit = fit_line(&values, 2, 8);
        assert!((fit.slope - 2.0).abs() < 1e-12);
        assert!((fit.at(9) - 23.0).abs() < 1e-9);

        let raised = Line::flat(10.0).raised_above([(1, 9.0), (2, 12.5)].into_iter());
        assert_eq!(raised.at(5), 12.5);
    }
}
