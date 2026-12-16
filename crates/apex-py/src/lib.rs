//! Python bindings for apex-core, built with PyO3 and packaged by maturin.
//!
//! From Python this module is imported as `apex._engine`. Keep this file a
//! *thin* translation layer: convert Python values to Rust types, call into
//! `apex_core`, and convert the results back. Real logic belongs in
//! apex-core, where it can be tested with plain `cargo test`.
//!
//! How data crosses the boundary:
//!   * Bars go in as numpy arrays (one per column, every symbol back to back,
//!     plus `offsets` saying where each symbol starts). Rust copies them once
//!     into a `Market` object that Python keeps and reuses.
//!   * Configs go in as JSON strings (Python reads the YAML and dumps it as
//!     JSON); `serde` turns them into the Rust config structs.
//!   * Results come back as JSON strings, which Python turns into dicts.
//!
//! JSON keeps apex-core free of any Python types, and copying ~1M bars takes
//! a few milliseconds, which is nothing next to the analysis itself.

// `#[pyo3::pymodule]` on a Rust `mod` turns everything marked `#[pyfunction]`
// (functions) or `#[pyclass]` (classes) inside it into part of a Python
// module. The module name (`_engine`) must match `[lib] name` in Cargo.toml.
#[pyo3::pymodule]
mod _engine {
    use apex_core::config::{BacktestConfig, PatternConfig, StrategyConfig};
    use apex_core::engine;
    use apex_core::indicators;
    use apex_core::patterns::scan_series;
    use apex_core::{BarSeries, Timeframe};
    use numpy::{IntoPyArray, PyArray1, PyReadonlyArray1};
    use pyo3::exceptions::PyValueError;
    use pyo3::prelude::*;
    use serde::Serialize;
    use serde::de::DeserializeOwned;

    /// Version of the compiled Rust engine, e.g. "0.1.0".
    ///
    /// `env!("CARGO_PKG_VERSION")` is filled in by Cargo at compile time
    /// from the `version` field in Cargo.toml.
    #[pyfunction]
    fn engine_version() -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    /// Names of every timeframe the engine understands, smallest first.
    ///
    /// PyO3 converts the returned Rust `Vec<&str>` into a Python `list[str]`.
    #[pyfunction]
    fn timeframes() -> Vec<&'static str> {
        Timeframe::ALL.iter().map(|tf| tf.as_str()).collect()
    }

    /// Normalise a timeframe name, e.g. "DAILY" -> "daily", "min5" -> "5m".
    ///
    /// Returning `PyResult<T>` lets us raise a Python exception: an `Err`
    /// becomes a `ValueError` on the Python side.
    #[pyfunction]
    fn parse_timeframe(name: &str) -> PyResult<&'static str> {
        name.parse::<Timeframe>()
            .map(|tf| tf.as_str())
            .map_err(PyValueError::new_err)
    }

    // -----------------------------------------------------------------------
    // JSON helpers
    // -----------------------------------------------------------------------

    /// Parse a JSON config into any config struct.
    ///
    /// `T: DeserializeOwned` is a *trait bound*: this generic function works
    /// for every type `T` that serde knows how to build from JSON.
    fn parse<T: DeserializeOwned>(what: &str, json: &str) -> PyResult<T> {
        serde_json::from_str(json)
            .map_err(|e| PyValueError::new_err(format!("invalid {what} config: {e}")))
    }

    fn to_json<T: Serialize>(value: &T) -> PyResult<String> {
        serde_json::to_string(value)
            .map_err(|e| PyValueError::new_err(format!("could not encode result: {e}")))
    }

    /// Default values of a config section as JSON: "patterns", "strategy"
    /// or "backtest". Used by `apex config` to show every available setting.
    #[pyfunction]
    fn default_config(section: &str) -> PyResult<String> {
        match section {
            "patterns" => to_json(&PatternConfig::default()),
            "strategy" => to_json(&StrategyConfig::default()),
            "backtest" => to_json(&BacktestConfig::default()),
            other => Err(PyValueError::new_err(format!(
                "unknown config section {other:?}"
            ))),
        }
    }

    /// Check a config without running anything (raises ValueError on a typo).
    #[pyfunction]
    fn validate_config(section: &str, json: &str) -> PyResult<()> {
        match section {
            "patterns" => parse::<PatternConfig>(section, json).map(|_| ()),
            "strategy" => parse::<StrategyConfig>(section, json).map(|_| ()),
            "backtest" => parse::<BacktestConfig>(section, json).map(|_| ()),
            other => Err(PyValueError::new_err(format!(
                "unknown config section {other:?}"
            ))),
        }
    }

    // -----------------------------------------------------------------------
    // Market: all bars, held on the Rust side
    // -----------------------------------------------------------------------

    /// Turn a read-only numpy array into a Rust slice (fails if the array
    /// isn't contiguous in memory, e.g. a strided view).
    fn slice<'a, T: numpy::Element>(
        name: &str,
        array: &'a PyReadonlyArray1<'_, T>,
    ) -> PyResult<&'a [T]> {
        array
            .as_slice()
            .map_err(|_| PyValueError::new_err(format!("{name} must be a contiguous numpy array")))
    }

    /// Every stock's bars plus the benchmark index, copied into Rust.
    ///
    /// `#[pyclass]` makes this Rust struct a Python class. `frozen` means
    /// Python can't change it after creation, which lets many threads read
    /// it at once without locking.
    #[pyclass(frozen)]
    struct Market {
        inner: engine::Market,
    }

    #[pymethods]
    impl Market {
        /// `Market(symbols, offsets, ts, open, high, low, close, volume, index_ts, index_close)`
        ///
        /// Symbol k's bars are rows `offsets[k]..offsets[k+1]` of the column
        /// arrays, sorted by time. `ts` is epoch milliseconds.
        ///
        /// `'py` is a *lifetime*: it says these numpy borrows are only valid
        /// while we hold Python's interpreter lock (the `Python<'py>` token).
        #[new]
        #[pyo3(signature = (symbols, offsets, ts, open, high, low, close, volume, index_ts, index_close, timeframe="daily"))]
        #[allow(clippy::too_many_arguments)]
        fn new<'py>(
            symbols: Vec<String>,
            offsets: PyReadonlyArray1<'py, i64>,
            ts: PyReadonlyArray1<'py, i64>,
            open: PyReadonlyArray1<'py, f64>,
            high: PyReadonlyArray1<'py, f64>,
            low: PyReadonlyArray1<'py, f64>,
            close: PyReadonlyArray1<'py, f64>,
            volume: PyReadonlyArray1<'py, f64>,
            index_ts: PyReadonlyArray1<'py, i64>,
            index_close: PyReadonlyArray1<'py, f64>,
            timeframe: &str,
        ) -> PyResult<Self> {
            let timeframe: Timeframe = timeframe.parse().map_err(PyValueError::new_err)?;
            let offsets = slice("offsets", &offsets)?;
            let (ts, open, high, low, close, volume) = (
                slice("ts", &ts)?,
                slice("open", &open)?,
                slice("high", &high)?,
                slice("low", &low)?,
                slice("close", &close)?,
                slice("volume", &volume)?,
            );
            let rows = ts.len();
            if [open.len(), high.len(), low.len(), close.len(), volume.len()]
                .iter()
                .any(|&n| n != rows)
            {
                return Err(PyValueError::new_err("bar columns have different lengths"));
            }
            if offsets.len() != symbols.len() + 1
                || offsets.first() != Some(&0)
                || offsets.last() != Some(&(rows as i64))
            {
                return Err(PyValueError::new_err(
                    "offsets must be [0, ..., len(ts)] with one more entry than symbols",
                ));
            }

            let mut series = Vec::with_capacity(symbols.len());
            for (k, symbol) in symbols.into_iter().enumerate() {
                let (a, b) = (offsets[k] as usize, offsets[k + 1] as usize);
                if a > b {
                    return Err(PyValueError::new_err("offsets must be increasing"));
                }
                let s = BarSeries {
                    symbol,
                    timeframe,
                    ts: ts[a..b].to_vec(),
                    open: open[a..b].to_vec(),
                    high: high[a..b].to_vec(),
                    low: low[a..b].to_vec(),
                    close: close[a..b].to_vec(),
                    volume: volume[a..b].to_vec(),
                };
                s.validate()
                    .map_err(|e| PyValueError::new_err(format!("{}: {e}", s.symbol)))?;
                series.push(s);
            }
            let index_ts = slice("index_ts", &index_ts)?.to_vec();
            let index_close = slice("index_close", &index_close)?.to_vec();
            if index_ts.len() != index_close.len() {
                return Err(PyValueError::new_err(
                    "index_ts and index_close have different lengths",
                ));
            }
            Ok(Market {
                inner: engine::Market {
                    series,
                    index_ts,
                    index_close,
                },
            })
        }

        fn __len__(&self) -> usize {
            self.inner.series.len()
        }

        /// Total number of bars across all symbols.
        #[getter]
        fn bars(&self) -> usize {
            self.inner.series.iter().map(|s| s.len()).sum()
        }

        #[getter]
        fn symbols(&self) -> Vec<String> {
            self.inner.series.iter().map(|s| s.symbol.clone()).collect()
        }

        /// Signals at or after `from_ts` for each strategy, as JSON.
        ///
        /// `py.detach(...)` releases Python's interpreter lock while Rust
        /// works, so other Python threads keep running and rayon's worker
        /// threads never need it.
        fn scan(
            &self,
            py: Python<'_>,
            patterns_json: &str,
            strategies_json: &str,
            from_ts: i64,
        ) -> PyResult<String> {
            let patterns: PatternConfig = parse("patterns", patterns_json)?;
            let strategies: Vec<StrategyConfig> = parse("strategy", strategies_json)?;
            let report = py.detach(|| engine::scan(&self.inner, &patterns, &strategies, from_ts));
            to_json(&report)
        }

        /// Backtest each strategy over the whole history, as JSON (a list,
        /// one result per strategy).
        fn backtest(
            &self,
            py: Python<'_>,
            patterns_json: &str,
            strategies_json: &str,
            backtest_json: &str,
        ) -> PyResult<String> {
            let patterns: PatternConfig = parse("patterns", patterns_json)?;
            let strategies: Vec<StrategyConfig> = parse("strategy", strategies_json)?;
            let bt: BacktestConfig = parse("backtest", backtest_json)?;
            let results = py.detach(|| engine::backtest(&self.inner, &patterns, &strategies, &bt));
            to_json(&results)
        }

        /// Raw pattern detection for one symbol (no strategy filters), as
        /// JSON: `{"breakouts": [...], "forming": [...]}`. For charts and
        /// for debugging why a pattern was or wasn't found.
        fn patterns(&self, symbol: &str, patterns_json: &str, from_ts: i64) -> PyResult<String> {
            let cfg: PatternConfig = parse("patterns", patterns_json)?;
            let s = self
                .inner
                .series
                .iter()
                .find(|s| s.symbol == symbol)
                .ok_or_else(|| PyValueError::new_err(format!("unknown symbol {symbol:?}")))?;
            let from_bar = s.ts.partition_point(|&ts| ts < from_ts);
            to_json(&scan_series(s, &cfg, from_bar))
        }
    }

    // -----------------------------------------------------------------------
    // Indicators: numpy in, numpy out
    // -----------------------------------------------------------------------

    // Each returns a new numpy array the same length as its input, with NaN
    // where there isn't enough data yet. `into_pyarray` hands the Rust Vec's
    // memory to numpy without copying.

    #[pyfunction]
    fn sma<'py>(
        py: Python<'py>,
        values: PyReadonlyArray1<'py, f64>,
        period: usize,
    ) -> PyResult<Bound<'py, PyArray1<f64>>> {
        Ok(indicators::sma(slice("values", &values)?, period).into_pyarray(py))
    }

    #[pyfunction]
    fn ema<'py>(
        py: Python<'py>,
        values: PyReadonlyArray1<'py, f64>,
        period: usize,
    ) -> PyResult<Bound<'py, PyArray1<f64>>> {
        Ok(indicators::ema(slice("values", &values)?, period).into_pyarray(py))
    }

    #[pyfunction]
    fn rsi<'py>(
        py: Python<'py>,
        close: PyReadonlyArray1<'py, f64>,
        period: usize,
    ) -> PyResult<Bound<'py, PyArray1<f64>>> {
        Ok(indicators::rsi(slice("close", &close)?, period).into_pyarray(py))
    }

    #[pyfunction]
    fn atr<'py>(
        py: Python<'py>,
        high: PyReadonlyArray1<'py, f64>,
        low: PyReadonlyArray1<'py, f64>,
        close: PyReadonlyArray1<'py, f64>,
        period: usize,
    ) -> PyResult<Bound<'py, PyArray1<f64>>> {
        let (h, l, c) = (
            slice("high", &high)?,
            slice("low", &low)?,
            slice("close", &close)?,
        );
        if h.len() != l.len() || h.len() != c.len() {
            return Err(PyValueError::new_err(
                "high, low and close must have the same length",
            ));
        }
        Ok(indicators::atr(h, l, c, period).into_pyarray(py))
    }

    /// Bollinger Bands: returns (middle, upper, lower, width).
    #[pyfunction]
    #[allow(clippy::type_complexity)]
    fn bollinger<'py>(
        py: Python<'py>,
        close: PyReadonlyArray1<'py, f64>,
        period: usize,
        k: f64,
    ) -> PyResult<(
        Bound<'py, PyArray1<f64>>,
        Bound<'py, PyArray1<f64>>,
        Bound<'py, PyArray1<f64>>,
        Bound<'py, PyArray1<f64>>,
    )> {
        let b = indicators::bollinger(slice("close", &close)?, period, k);
        Ok((
            b.middle.into_pyarray(py),
            b.upper.into_pyarray(py),
            b.lower.into_pyarray(py),
            b.width.into_pyarray(py),
        ))
    }
}
