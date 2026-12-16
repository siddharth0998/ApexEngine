//! Bullish candlestick patterns, used as entry confirmation.
//!
//! Every check looks only at the current bar and up to two bars before it.
//! The reversal patterns (hammer, engulfing, ...) also need a short-term
//! decline before them; a hammer in the middle of a rally means little.

use serde::Serialize;

use crate::bar::BarSeries;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CandleKind {
    Hammer,
    InvertedHammer,
    BullishEngulfing,
    PiercingLine,
    MorningStar,
    BullishHarami,
    ThreeWhiteSoldiers,
    /// Not a classic pattern: a big green candle closing near its high.
    /// It's what a convincing breakout bar looks like.
    StrongBullishBar,
}

/// The parts of one candle, measured in price.
struct Candle {
    open: f64,
    close: f64,
    high: f64,
    low: f64,
}

impl Candle {
    fn at(s: &BarSeries, i: usize) -> Self {
        Candle {
            open: s.open[i],
            close: s.close[i],
            high: s.high[i],
            low: s.low[i],
        }
    }
    fn body(&self) -> f64 {
        (self.close - self.open).abs()
    }
    fn range(&self) -> f64 {
        (self.high - self.low).max(1e-9)
    }
    fn upper_shadow(&self) -> f64 {
        self.high - self.open.max(self.close)
    }
    fn lower_shadow(&self) -> f64 {
        self.open.min(self.close) - self.low
    }
    fn is_bullish(&self) -> bool {
        self.close > self.open
    }
    fn is_bearish(&self) -> bool {
        self.close < self.open
    }
    fn body_mid(&self) -> f64 {
        (self.open + self.close) / 2.0
    }
    /// A "long" candle: the body is at least half the day's range.
    fn is_long(&self) -> bool {
        self.body() >= 0.5 * self.range()
    }
}

/// Close fell over the few bars before `i` (a short-term decline).
fn declined_into(s: &BarSeries, i: usize) -> bool {
    i >= 5 && s.close[i - 1] < s.close[i - 5]
}

/// All bullish candlestick patterns completed at bar `i`.
pub fn detect(s: &BarSeries, i: usize) -> Vec<CandleKind> {
    let mut found = Vec::new();
    if i < 2 || i >= s.len() {
        return found;
    }
    let c = Candle::at(s, i);
    let p = Candle::at(s, i - 1); // previous bar
    let pp = Candle::at(s, i - 2); // two bars back
    let after_decline = declined_into(s, i);

    // Hammer: long lower shadow, tiny upper shadow, small body at the top.
    if after_decline
        && c.lower_shadow() >= 2.0 * c.body()
        && c.upper_shadow() <= 0.1 * c.range()
        && c.body() > 0.0
    {
        found.push(CandleKind::Hammer);
    }
    // Inverted hammer: the upside-down version.
    if after_decline
        && c.upper_shadow() >= 2.0 * c.body()
        && c.lower_shadow() <= 0.1 * c.range()
        && c.body() > 0.0
    {
        found.push(CandleKind::InvertedHammer);
    }
    // Bullish engulfing: a green body that swallows the previous red body.
    if after_decline
        && p.is_bearish()
        && c.is_bullish()
        && c.open <= p.close
        && c.close >= p.open
        && c.body() > p.body()
    {
        found.push(CandleKind::BullishEngulfing);
    }
    // Piercing line: after a long red candle, open below its close and close
    // above the middle of its body (but not above its open).
    if after_decline
        && p.is_bearish()
        && p.is_long()
        && c.is_bullish()
        && c.open < p.close
        && c.close > p.body_mid()
        && c.close < p.open
    {
        found.push(CandleKind::PiercingLine);
    }
    // Morning star: long red, then a small "star", then a green candle
    // closing above the middle of the first one.
    let decline_before_star = i >= 6 && s.close[i - 2] < s.close[i - 6];
    if decline_before_star
        && pp.is_bearish()
        && pp.is_long()
        && p.body() <= 0.3 * pp.body()
        && c.is_bullish()
        && c.close > pp.body_mid()
    {
        found.push(CandleKind::MorningStar);
    }
    // Bullish harami: a small green body inside the previous long red body.
    if after_decline
        && p.is_bearish()
        && p.is_long()
        && c.is_bullish()
        && c.open > p.close
        && c.close < p.open
        && c.body() < 0.6 * p.body()
    {
        found.push(CandleKind::BullishHarami);
    }
    // Three white soldiers: three long green candles, each opening inside the
    // previous body and closing higher, near the high.
    let soldiers = [&pp, &p, &c];
    let all_strong = soldiers
        .iter()
        .all(|k| k.is_bullish() && k.is_long() && k.upper_shadow() <= 0.3 * k.body());
    let each_higher = p.close > pp.close && c.close > p.close;
    let opens_inside =
        p.open >= pp.open && p.open <= pp.close && c.open >= p.open && c.open <= p.close;
    if all_strong && each_higher && opens_inside {
        found.push(CandleKind::ThreeWhiteSoldiers);
    }
    // Strong bullish bar: body >= 60% of range and close in the top 20%.
    if c.is_bullish() && c.body() >= 0.6 * c.range() && (c.high - c.close) <= 0.2 * c.range() {
        found.push(CandleKind::StrongBullishBar);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar::{Bar, Timeframe};

    /// Six falling bars (a decline), then the candles under test.
    fn series_with(tail: &[(f64, f64, f64, f64)]) -> BarSeries {
        let mut bars: Vec<Bar> = (0..6)
            .map(|i| {
                let c = 120.0 - 3.0 * i as f64;
                Bar {
                    ts: i,
                    open: c + 1.0,
                    high: c + 1.5,
                    low: c - 0.5,
                    close: c,
                    volume: 1000.0,
                }
            })
            .collect();
        for (k, &(open, high, low, close)) in tail.iter().enumerate() {
            bars.push(Bar {
                ts: 6 + k as i64,
                open,
                high,
                low,
                close,
                volume: 1000.0,
            });
        }
        BarSeries::from_bars("T", Timeframe::Daily, &bars)
    }

    fn found_at_last(s: &BarSeries) -> Vec<CandleKind> {
        detect(s, s.len() - 1)
    }

    #[test]
    fn hammer() {
        let s = series_with(&[(100.0, 100.6, 95.0, 100.5)]);
        assert!(found_at_last(&s).contains(&CandleKind::Hammer));
        // Same shape with a long upper shadow is not a hammer.
        let s = series_with(&[(100.0, 103.0, 95.0, 100.5)]);
        assert!(!found_at_last(&s).contains(&CandleKind::Hammer));
    }

    #[test]
    fn bullish_engulfing_and_near_miss() {
        let s = series_with(&[(102.0, 102.5, 99.0, 100.0), (99.5, 103.5, 99.0, 103.0)]);
        assert!(found_at_last(&s).contains(&CandleKind::BullishEngulfing));
        // Closes below the previous open: does not engulf.
        let s = series_with(&[(102.0, 102.5, 99.0, 100.0), (99.5, 101.8, 99.0, 101.5)]);
        assert!(!found_at_last(&s).contains(&CandleKind::BullishEngulfing));
    }

    #[test]
    fn piercing_line() {
        let s = series_with(&[(104.0, 104.5, 99.5, 100.0), (99.0, 103.0, 98.5, 102.8)]);
        assert!(found_at_last(&s).contains(&CandleKind::PiercingLine));
    }

    #[test]
    fn morning_star() {
        let s = series_with(&[
            (104.0, 104.5, 99.5, 100.0),
            (99.0, 99.8, 98.5, 99.3),
            (99.8, 103.5, 99.5, 103.2),
        ]);
        assert!(found_at_last(&s).contains(&CandleKind::MorningStar));
    }

    #[test]
    fn three_white_soldiers() {
        let s = series_with(&[
            (100.0, 103.2, 99.8, 103.0),
            (101.5, 106.2, 101.3, 106.0),
            (104.5, 109.1, 104.3, 109.0),
        ]);
        assert!(found_at_last(&s).contains(&CandleKind::ThreeWhiteSoldiers));
    }

    #[test]
    fn strong_bullish_bar() {
        let s = series_with(&[(100.0, 108.2, 99.5, 108.0)]);
        assert!(found_at_last(&s).contains(&CandleKind::StrongBullishBar));
        let s = series_with(&[(100.0, 108.2, 99.5, 101.0)]);
        assert!(!found_at_last(&s).contains(&CandleKind::StrongBullishBar));
    }
}
