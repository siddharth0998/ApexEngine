// ApexEngine chart page. Talks to the local server (python/apex/web/server.py):
//   GET /api/symbols                         the stock pool for the search box
//   GET /api/chart?symbol&tf&start&end       bars, averages, breakouts, filter checks
//   GET/PUT /api/drawings/<symbol>           the stock's drawings (drawings.js)
// Charts use TradingView Lightweight Charts v4 (static/vendor).
"use strict";

const LC = window.LightweightCharts;
const $ = (id) => document.getElementById(id);

// Pattern name, marker code, and one line on what it is.
const PATTERNS = {
  double_bottom: ["Double bottom", "DB", "Two lows at about the same price. Breakout above the peak between them."],
  triple_bottom: ["Triple bottom", "TB", "Three lows at about the same price. Breakout above the peaks between them."],
  inverse_head_shoulders: ["Inverse head & shoulders", "IHS", "A deep low (head) between two higher lows (shoulders). Breakout above the neckline."],
  cup_handle: ["Cup & handle", "C&H", "A rounded U-shaped base, then a small dip (handle). Breakout above the rim."],
  rounding_bottom: ["Rounding bottom", "RB", "A long saucer-shaped base. Breakout above its rim."],
  ascending_triangle: ["Ascending triangle", "AT", "A flat top with rising lows. Breakout above the flat top."],
  symmetrical_triangle: ["Symmetrical triangle", "ST", "Falling highs and rising lows squeezing together. Breakout above the upper line."],
  falling_wedge: ["Falling wedge", "FW", "Highs and lows both falling, highs faster. Breakout above the upper line."],
  rectangle: ["Rectangle", "R", "Price boxed between a flat top and a flat bottom. Breakout above the top."],
  trendline_breakout: ["Trendline breakout", "TL", "Three or more falling highs on one line. Breakout above that line."],
  resistance_breakout: ["Resistance breakout", "RES", "Several turns at the same price. Breakout above that level."],
  bull_flag: ["Bull flag", "FLG", "A sharp rise (the pole), then a short gentle pullback. Breakout above the flag."],
  bull_pennant: ["Bull pennant", "PEN", "A sharp rise, then a small converging triangle. Breakout above it."],
  high_tight_flag: ["High tight flag", "HTF", "Price nearly doubles fast, then a tight pause. Breakout above the pause."],
  vcp: ["VCP", "VCP", "Pullbacks that get smaller each time (volatility contraction). Breakout above the last high."],
};
const patternName = (kind) => (PATTERNS[kind] || [kind])[0];
const patternCode = (kind) => (PATTERNS[kind] || [, kind])[1];

const EXIT_REASONS = {
  stop: "stop hit", gap_stop: "gapped below the stop", trailing: "trailing stop", target: "target hit",
  gap_target: "gapped above the target", time: "time limit", open: "still open",
};
const RANGE_MONTHS = { "3M": 3, "6M": 6, "1Y": 12, "3Y": 36, "5Y": 60 };

const state = {
  pool: [], dataUntil: null, mainStrategy: "",
  symbol: null, tf: "1D", range: "1Y", from: null, to: null,
  data: null, selected: null, request: null,
};

// --- Small helpers ------------------------------------------------------------

const store = {
  get(key) { try { return localStorage.getItem(key); } catch { return null; } },
  set(key, value) { try { localStorage.setItem(key, value); } catch { /* private mode etc. */ } },
};
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const cssVar = (name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
function fmt(n, digits = 2) {
  if (n === null || n === undefined) return "–";
  return n.toLocaleString("en-IN", { minimumFractionDigits: digits, maximumFractionDigits: digits });
}
const rupees = (n, digits = 2) => (n === null || n === undefined ? "–" : "₹" + fmt(n, digits));
function signed(n, digits = 1, unit = "%") {
  if (n === null || n === undefined) return "–";
  return `<span class="${n >= 0 ? "up" : "down"}">${n > 0 ? "+" : ""}${fmt(n, digits)}${unit}</span>`;
}
function compact(n) {
  if (n >= 1e7) return fmt(n / 1e7, 2) + " Cr";
  if (n >= 1e5) return fmt(n / 1e5, 2) + " L";
  return fmt(n, 0);
}
const isoDate = (d) => d.toISOString().slice(0, 10);

// --- Chart --------------------------------------------------------------------

let chart, candles, volume, smaFast, smaSlow, drawLayer;
let overlays = [], priceLines = [];
let barTimes = new Set();

function createChart() {
  chart = LC.createChart($("chart"), {
    autoSize: true,
    crosshair: { mode: LC.CrosshairMode.Normal },
    timeScale: { rightOffset: 4, borderVisible: false },
    rightPriceScale: { borderVisible: false },
    localization: { priceFormatter: (p) => fmt(p, 2) },
  });
  candles = chart.addCandlestickSeries({ borderVisible: false });
  candles.priceScale().applyOptions({ scaleMargins: { top: 0.06, bottom: 0.24 } });
  volume = chart.addHistogramSeries({ priceFormat: { type: "volume" }, priceScaleId: "vol", lastValueVisible: false, priceLineVisible: false });
  chart.priceScale("vol").applyOptions({ scaleMargins: { top: 0.8, bottom: 0 } });
  const lineOptions = { lineWidth: 1, priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false };
  smaFast = chart.addLineSeries(lineOptions);
  smaSlow = chart.addLineSeries(lineOptions);
  chart.subscribeCrosshairMove(showLegend);
  chart.subscribeClick(onChartClick);
  drawLayer = createDrawingLayer({
    chart, series: candles, wrap: document.querySelector(".chart-wrap"), toolbar: $("drawTools"), card: $("drawCard"),
  });
  applyTheme();
  window.matchMedia("(prefers-color-scheme: dark)").addEventListener("change", applyTheme);
}

function applyTheme() {
  chart.applyOptions({
    layout: { background: { type: LC.ColorType.Solid, color: cssVar("--bg") }, textColor: cssVar("--muted"), fontSize: 11 },
    grid: { vertLines: { color: cssVar("--grid") }, horzLines: { color: cssVar("--grid") } },
  });
  candles.applyOptions({
    upColor: cssVar("--up"), downColor: cssVar("--down"), wickUpColor: cssVar("--up"), wickDownColor: cssVar("--down"),
  });
  smaFast.applyOptions({ color: cssVar("--sma-fast") });
  smaSlow.applyOptions({ color: cssVar("--sma-slow") });
  drawLayer.refreshTheme();
  if (state.data) {
    setVolume();
    drawSelection();
  }
}

function setVolume() {
  const up = cssVar("--vol-up"), down = cssVar("--vol-down");
  volume.setData(state.data.bars.map((b) => ({ time: b.time, value: b.volume, color: b.close >= b.open ? up : down })));
}

function renderChart() {
  const d = state.data;
  barTimes = new Set(d.bars.map((b) => b.time));
  candles.setData(d.bars);
  setVolume();
  smaFast.setData(d.sma.fast.points);
  smaSlow.setData(d.sma.slow.points);
  $("keyFast").textContent = `${d.sma.fast.period}-day average`;
  $("keySlow").textContent = `${d.sma.slow.period}-day average`;
  chart.timeScale().fitContent();
  showLegend(null);
}

// Markers: one per chart bar with a breakout (codes joined, e.g. "TB+DB"),
// plus the exit of the selected trade.
function setMarkers() {
  const d = state.data, sel = state.selected;
  const byTime = new Map();
  for (const b of d.breakouts) {
    if (!byTime.has(b.time)) byTime.set(b.time, []);
    byTime.get(b.time).push(b);
  }
  const markers = [];
  for (const [time, group] of byTime) {
    const taken = group.some((b) => b.signal);
    const selected = sel && group.some((b) => b.id === sel.id);
    markers.push({
      time, position: "belowBar", shape: "arrowUp",
      color: selected ? cssVar("--accent") : taken ? cssVar("--up") : cssVar("--raw"),
      text: group.map((b) => patternCode(b.kind)).join("+"),
      size: selected ? 1.6 : 1,
    });
  }
  if (sel && sel.status === "forming" && barTimes.has(sel.time)) {
    markers.push({ time: sel.time, position: "aboveBar", shape: "circle", color: cssVar("--level"), text: "forming" });
  }
  const o = sel && sel.outcome;
  if (o && barTimes.has(o.exit_time) && o.exit_reason !== "open") {
    markers.push({
      time: o.exit_time, position: "aboveBar", shape: "arrowDown",
      color: o.r_multiple >= 0 ? cssVar("--up") : cssVar("--down"),
      text: `exit ${o.r_multiple > 0 ? "+" : ""}${fmt(o.r_multiple, 1)}R`,
    });
  }
  markers.sort((a, b) => (a.time < b.time ? -1 : a.time > b.time ? 1 : 0));
  candles.setMarkers(markers.filter((m) => barTimes.has(m.time)));
}

// The selected pattern: its swing points, its breakout line, and horizontal
// lines for the breakout level, stop and measured-move target.
function drawSelection() {
  overlays.forEach((s) => chart.removeSeries(s));
  priceLines.forEach((p) => candles.removePriceLine(p));
  overlays = [];
  priceLines = [];
  if (!state.data) return;
  setMarkers();
  const sel = state.selected;
  if (!sel) return;

  const bars = state.data.bars;
  const first = bars.length ? bars[0].time : "", last = bars.length ? bars[bars.length - 1].time : "";
  const clip = (points) => points.filter((p) => p.time >= first && p.time <= last);
  const addLine = (points, color, style, dots) => {
    const data = clip(points);
    if (data.length < 2) return;
    const series = chart.addLineSeries({
      color, lineWidth: 2, lineStyle: style,
      priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false,
    });
    series.setData(data);
    // Dots via markers, not the `pointMarkersVisible` option: with that option,
    // Lightweight Charts 4.2.3 fills the previously drawn line (the 200-day
    // average) in black whenever all of this line's points are scrolled off-screen.
    if (dots) series.setMarkers(data.map((p) => ({ time: p.time, position: "inBar", shape: "circle", color, size: 0.5 })));
    overlays.push(series);
  };
  addLine(sel.points, cssVar("--line"), LC.LineStyle.Solid, true);
  addLine(sel.line, cssVar("--level"), LC.LineStyle.Dashed, false);

  const level = (price, color, title, style) => {
    if (price === null || price === undefined) return;
    priceLines.push(candles.createPriceLine({ price, color, title, lineWidth: 1, lineStyle: style, axisLabelVisible: true }));
  };
  level(sel.level, cssVar("--level"), "breakout", LC.LineStyle.Dashed);
  level(sel.signal ? sel.signal.stop : sel.protective_low, cssVar("--stop"), "stop", LC.LineStyle.Dashed);
  level(sel.target, cssVar("--target"), "target", LC.LineStyle.Dotted);
}

function showLegend(param) {
  const d = state.data;
  if (!d || !d.bars.length) { $("legend").innerHTML = ""; return; }
  let bar = param && param.time ? param.seriesData.get(candles) : null;
  if (!bar) bar = d.bars[d.bars.length - 1];
  const i = d.bars.findIndex((b) => b.time === bar.time);
  const prev = i > 0 ? d.bars[i - 1].close : null;
  const full = d.bars[i] || bar;
  const change = prev ? (bar.close / prev - 1) * 100 : null;
  $("legend").innerHTML =
    `${esc(bar.time)} · O <b>${fmt(bar.open)}</b> H <b>${fmt(bar.high)}</b> L <b>${fmt(bar.low)}</b> C <b>${fmt(bar.close)}</b> ` +
    `${change === null ? "" : signed(change, 2)} · Vol <b>${compact(full.volume)}</b>`;
}

function onChartClick(param) {
  if (!param.time || !state.data) return;
  const hits = state.data.breakouts.filter((b) => b.time === param.time);
  if (hits.length) select(hits.find((b) => b.signal) || hits[0], false);
}

// Zoom so the whole selected pattern (and its trade, if any) is in view.
function focusOn(item) {
  const bars = state.data.bars;
  const index = (time) => {
    const i = bars.findIndex((b) => b.time >= time);
    return i === -1 ? bars.length - 1 : i;
  };
  const endTime = item.outcome && item.outcome.exit_time > item.time ? item.outcome.exit_time : item.time;
  const from = Math.max(0, index(item.start_time) - 15);
  const to = Math.min(bars.length - 1, index(endTime) + 15);
  chart.timeScale().setVisibleLogicalRange({ from, to: Math.max(to, from + 40) });
}

// --- Data loading -------------------------------------------------------------

function rangeDates() {
  if (state.range === "custom") return [state.from, state.to];
  if (state.range === "All" || !state.dataUntil) return [null, null];
  const start = new Date(state.dataUntil + "T00:00:00Z");
  start.setUTCMonth(start.getUTCMonth() - RANGE_MONTHS[state.range]);
  return [isoDate(start), null];
}

async function load() {
  if (!state.symbol) return;
  const [start, end] = rangeDates();
  const params = new URLSearchParams({ symbol: state.symbol, tf: state.tf });
  if (start) params.set("start", start);
  if (end) params.set("end", end);
  saveState();
  syncControls();

  if (state.request) state.request.abort();
  const request = (state.request = new AbortController());
  showMessage("Loading…");
  try {
    const response = await fetch(`/api/chart?${params}`, { signal: request.signal });
    const body = await response.json();
    if (!response.ok) throw new Error(body.detail || response.statusText);
    state.data = body;
  } catch (error) {
    if (error.name === "AbortError") return;
    state.data = null;
    showMessage(`Couldn't load ${esc(state.symbol)}: ${esc(error.message)}`);
    $("panelBody").innerHTML = "";
    return;
  }

  const d = state.data;
  $("symbol").textContent = d.symbol;
  $("company").textContent = [d.name, d.industry].filter(Boolean).join(" · ");
  document.title = `${d.symbol} · ApexEngine Charts`;
  if (!d.bars.length) {
    showMessage("No trading days in this date range.");
  } else {
    showMessage(null);
  }
  renderChart();
  drawLayer.setBars(d.bars, d.timeframe, d.now ? d.now.atr : null);
  drawLayer.setSymbol(d.symbol);
  const keep = state.selected && [...d.breakouts, ...d.forming].find((b) => b.id === state.selected.id);
  state.selected = keep || d.breakouts[d.breakouts.length - 1] || d.forming[0] || null;
  drawSelection();
  renderPanel();
}

function showMessage(text) {
  const box = $("message");
  box.hidden = !text;
  box.innerHTML = text || "";
}

function select(item, zoom = true) {
  state.selected = item;
  drawSelection();
  renderPanel();
  if (zoom && item) focusOn(item);
}

// --- Side panel ---------------------------------------------------------------

function checksList(checks) {
  return `<ul class="checks">${checks.map((c) => `
    <li class="${c.ok ? "ok" : "no"}"><span class="mark">${c.ok ? "✓" : "✗"}</span>
      <span>${esc(c.name)}</span><span class="detail">${esc(c.detail)}</span></li>`).join("")}</ul>`;
}

function failedGroups(checks) {
  return [...new Set(checks.filter((c) => !c.ok).map((c) => c.group))];
}

function nowCard(d) {
  const n = d.now, failed = n.checks.filter((c) => !c.ok);
  const verdict = n.passes_filters
    ? `<div class="verdict ok">✓ Passes every ${esc(d.main_strategy)} filter</div>`
    : `<div class="verdict no">✗ Fails ${failed.length} filter${failed.length > 1 ? "s" : ""}: ${esc(failedGroups(n.checks).join(", "))}</div>`;
  const today = n.signals_today.length
    ? `<p class="small"><b>Signal on ${esc(n.date)}:</b> ${n.signals_today.map((s) =>
        `${esc(s.strategy)} (${esc(patternName(s.label))}, score ${fmt(s.score, 0)}, stop ${rupees(s.stop)})`).join("; ")}</p>`
    : `<p class="small muted">No strategy signal on ${esc(n.date)}.</p>`;
  return `<section class="card">
    <div class="price">${rupees(n.close)}<span class="chg">${signed(n.change_pct, 2)}</span></div>
    <div class="small muted">Close on ${esc(n.date)} · ${fmt(n.from_high_pct, 1)}% from the 52-week high</div>
    ${verdict}${checksList(n.checks)}${today}
  </section>`;
}

function detailCard(item) {
  if (!item) {
    return `<section class="card"><h2>Pattern</h2><p class="empty-note">No breakouts in this date range. Try a longer range, or All.</p></section>`;
  }
  const [name, , about] = PATTERNS[item.kind] || [item.kind, "", ""];
  const stop = item.signal ? item.signal.stop : item.protective_low;
  const risk = item.signal ? item.signal.risk_pct : (item.level - stop) / item.level * 100;
  let badge, rows;
  if (item.status === "forming") {
    badge = `<span class="badge forming">forming</span>`;
    rows = `<dt>Buy above</dt><dd>${rupees(item.level)}</dd>
      <dt>Distance</dt><dd>${fmt(item.distance_pct, 1)}%</dd>
      <dt>Close</dt><dd>${rupees(item.close)}</dd>
      <dt>Stop (pattern low)</dt><dd>${rupees(stop)}</dd>
      <dt>Risk from the level</dt><dd>${fmt(risk, 1)}%</dd>
      <dt>Measured target</dt><dd>${rupees(item.target)}</dd>
      <dt>Pattern quality</dt><dd>${fmt(item.quality, 0)} / 100</dd>`;
  } else {
    badge = item.signal ? `<span class="badge ok">taken by ${esc(state.data.main_strategy)}</span>` : `<span class="badge raw">pattern only</span>`;
    rows = `<dt>Breakout level</dt><dd>${rupees(item.level)}</dd>
      <dt>Close that day</dt><dd>${rupees(item.close)}</dd>
      <dt>Volume</dt><dd>${fmt(item.volume_ratio, 1)}× average</dd>
      <dt>Pattern quality</dt><dd>${fmt(item.quality, 0)} / 100</dd>
      <dt>Stop${item.signal ? ` (${esc(item.signal.stop_method)})` : " (pattern low)"}</dt><dd>${rupees(stop)}</dd>
      <dt>Risk</dt><dd>${fmt(risk, 1)}%</dd>
      <dt>Measured target</dt><dd>${rupees(item.target)}</dd>`;
  }

  let extra = "";
  if (item.signal) {
    const s = item.signal;
    const parts = [["Relative strength", s.scores.relative_strength], ["Volume", s.scores.volume],
      ["Pattern quality", s.scores.pattern_quality], ["Candlestick", s.scores.candlestick]];
    extra += `<div class="outcome"><b>Score ${fmt(s.score, 0)} / 100</b>
      <div class="scorebar">${parts.map(([label, v]) => `<span>${label}</span><span class="num">${fmt(v, 0)}</span>
        <span class="bar"><i style="width:${Math.max(0, Math.min(100, v || 0))}%"></i></span>`).join("")}</div></div>`;
  }
  if (item.outcome) {
    const o = item.outcome;
    extra += `<div class="outcome"><b>What happened</b> <span class="small muted">(backtest, costs included)</span>
      <dl class="kv">
        <dt>Bought</dt><dd>${esc(o.entry_date)} at ${rupees(o.entry_price)}</dd>
        <dt>${o.exit_reason === "open" ? "Still held" : "Sold"}</dt><dd>${esc(o.exit_date)} at ${rupees(o.exit_price)}</dd>
        <dt>Why sold</dt><dd>${esc(EXIT_REASONS[o.exit_reason] || o.exit_reason)}</dd>
        <dt>Held</dt><dd>${o.bars_held} trading days</dd>
        <dt>Result</dt><dd>${signed(o.return_pct, 1)} · ${signed(o.r_multiple, 2, "R")}</dd>
      </dl></div>`;
  } else if (item.status === "breakout" && !item.signal) {
    const failed = item.checks.filter((c) => !c.ok);
    extra += `<div class="outcome"><b>Why the strategy skipped it</b>
      ${failed.length ? checksList(failed) : `<p class="small muted">All filters passed, but no trade was simulated for it.</p>`}</div>`;
  }
  if (item.status === "breakout") {
    const others = item.strategies.filter((s) => s !== state.data.main_strategy);
    if (others.length) extra += `<p class="small muted">Also a signal for: ${others.map(esc).join(", ")}</p>`;
    extra += `<details><summary>All filter checks on ${esc(item.date)}</summary>${checksList(item.checks)}</details>`;
  }

  return `<section class="card detail">
    <h2>Selected pattern</h2>
    <h3>${esc(name)} ${badge}</h3>
    <div class="small muted">${item.status === "forming" ? "Forming as of" : "Breakout on"} ${esc(item.date)}</div>
    <p>${esc(about)}</p>
    <dl class="kv">${rows}</dl>${extra}
  </section>`;
}

function listCard(title, items, emptyText) {
  if (!items.length) return `<section class="card"><h2>${title}</h2><p class="empty-note">${emptyText}</p></section>`;
  const sel = state.selected;
  const rows = items.map((b) => {
    let badge, info;
    if (b.status === "forming") {
      badge = `<span class="badge forming">${fmt(b.distance_pct, 1)}%</span>`;
      info = `buy above ${rupees(b.level)} · quality ${fmt(b.quality, 0)}`;
    } else {
      badge = b.signal ? `<span class="badge ok">signal</span>` : `<span class="badge raw">pattern only</span>`;
      const o = b.outcome;
      const result = o ? (o.exit_reason === "open" ? "trade open" : `${o.r_multiple > 0 ? "+" : ""}${fmt(o.r_multiple, 1)}R in ${o.bars_held}d`)
        : b.signal ? "" : `failed: ${failedGroups(b.checks).join(", ")}`;
      info = `${rupees(b.level)} · vol ${fmt(b.volume_ratio, 1)}× · q ${fmt(b.quality, 0)}${result ? " · " + esc(result) : ""}`;
    }
    return `<li data-id="${esc(b.id)}" class="${sel && sel.id === b.id ? "selected" : ""}">
      <div class="row1"><span class="small muted num">${esc(b.date)}</span><span class="name">${esc(patternName(b.kind))}</span>${badge}</div>
      <div class="row2">${info}</div></li>`;
  }).join("");
  return `<section class="card"><h2>${title} (${items.length})</h2><ul class="list">${rows}</ul></section>`;
}

function numbersCard(d) {
  const n = d.now, r = n.returns;
  return `<section class="card"><h2>Key numbers</h2><dl class="kv">
    <dt>52-week high / low</dt><dd>${rupees(n.high_52w)} / ${rupees(n.low_52w)}</dd>
    <dt>${d.sma.fast.period}-day average</dt><dd>${rupees(n.fast_sma)}</dd>
    <dt>${d.sma.slow.period}-day average</dt><dd>${rupees(n.slow_sma)}</dd>
    <dt>ATR (typical daily move)</dt><dd>${rupees(n.atr)} · ${fmt(n.atr_pct, 1)}%</dd>
    <dt>Avg traded value</dt><dd>₹${fmt(n.avg_value_cr, 1)} cr/day</dd>
    <dt>vs Nifty 500, 3 months</dt><dd>${signed(n.rs_short, 1, " pts")}</dd>
    <dt>vs Nifty 500, 6 months</dt><dd>${signed(n.rs_long, 1, " pts")}</dd>
    <dt>Return 1M · 3M</dt><dd>${signed(r["1M"])} · ${signed(r["3M"])}</dd>
    <dt>Return 6M · 1Y</dt><dd>${signed(r["6M"])} · ${signed(r["1Y"])}</dd>
  </dl></section>`;
}

function marketCard(m) {
  if (!m) return "";
  const status = m.healthy ? `<span class="up">healthy</span>` : `<span class="down">weak</span>`;
  const note = !m.filter_on ? "" : m.healthy ? "New buys allowed." : "The strategy takes no new buys until this recovers.";
  return `<section class="card"><h2>Market</h2>
    <div>Nifty 500 ${fmt(m.close)} · ${signed(m.pct_vs_sma, 1)} vs its ${m.sma_period}-day average · ${status}</div>
    <div class="small muted">${note} As of ${esc(m.date)}.</div></section>`;
}

function renderPanel() {
  const d = state.data;
  if (!d) return;
  const newestFirst = [...d.breakouts].reverse();
  $("panelBody").innerHTML =
    nowCard(d) +
    detailCard(state.selected) +
    listCard("Breakouts in range", newestFirst, "None in this date range.") +
    (d.forming.length ? listCard("Forming now", d.forming, "") : "") +
    numbersCard(d) +
    marketCard(d.market);
  for (const li of $("panelBody").querySelectorAll(".list li")) {
    li.addEventListener("click", () => {
      const item = [...d.breakouts, ...d.forming].find((b) => b.id === li.dataset.id);
      if (item) select(item);
    });
  }
}

// --- Controls: search, timeframe, range, URL --------------------------------

function setupSearch() {
  const input = $("search"), list = $("results");
  let matches = [], active = 0;

  const close = () => { list.hidden = true; input.setAttribute("aria-expanded", "false"); };
  const render = () => {
    if (!matches.length) {
      list.innerHTML = `<li class="empty">No stock matches</li>`;
    } else {
      list.innerHTML = matches.map((m, i) =>
        `<li role="option" data-symbol="${esc(m.symbol)}" aria-selected="${i === active}"><b>${esc(m.symbol)}</b><span>${esc(m.name)}</span></li>`).join("");
    }
    list.hidden = false;
    input.setAttribute("aria-expanded", "true");
    const current = list.querySelector('[aria-selected="true"]');
    if (current) current.scrollIntoView({ block: "nearest" });
  };
  const search = () => {
    const q = input.value.trim().toUpperCase();
    if (!q) { matches = state.pool.slice(0, 50); active = 0; render(); return; }
    const starts = [], contains = [];
    for (const p of state.pool) {
      if (p.symbol.startsWith(q)) starts.push(p);
      else if (p.symbol.includes(q) || p.name.toUpperCase().includes(q)) contains.push(p);
    }
    matches = [...starts, ...contains].slice(0, 50);
    active = 0;
    render();
  };
  const choose = (symbol) => {
    close();
    input.value = "";
    input.blur();
    if (symbol && symbol !== state.symbol) {
      state.symbol = symbol;
      state.selected = null;
      load();
    }
  };

  input.addEventListener("input", search);
  input.addEventListener("focus", search);
  input.addEventListener("blur", () => setTimeout(close, 120));
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!matches.length) return;
      active = (active + (e.key === "ArrowDown" ? 1 : -1) + matches.length) % matches.length;
      render();
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (matches[active]) choose(matches[active].symbol);
    } else if (e.key === "Escape") {
      close();
      input.blur();
    }
  });
  list.addEventListener("mousedown", (e) => {
    const li = e.target.closest("li[data-symbol]");
    if (li) choose(li.dataset.symbol);
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "/" && document.activeElement.tagName !== "INPUT") {
      e.preventDefault();
      input.focus();
    }
  });
}

function setupControls() {
  for (const button of $("timeframes").querySelectorAll("button:not(:disabled)")) {
    button.addEventListener("click", () => { state.tf = button.dataset.tf; load(); });
  }
  for (const button of $("ranges").querySelectorAll("button")) {
    button.addEventListener("click", () => { state.range = button.dataset.range; state.from = state.to = null; load(); });
  }
  for (const id of ["from", "to"]) {
    $(id).addEventListener("change", () => {
      state.range = "custom";
      state.from = $("from").value || null;
      state.to = $("to").value || null;
      load();
    });
  }
}

function syncControls() {
  for (const b of $("timeframes").querySelectorAll("button")) b.classList.toggle("active", b.dataset.tf === state.tf);
  for (const b of $("ranges").querySelectorAll("button")) b.classList.toggle("active", b.dataset.range === state.range);
  const [start, end] = rangeDates();
  $("from").value = start || "";
  $("to").value = end || "";
  $("from").max = $("to").max = state.dataUntil || "";
  document.querySelector(".dates").classList.toggle("custom", state.range === "custom");
}

// State lives in the URL (#s=TCS&tf=1W&r=3Y), so a view can be bookmarked.
function saveState() {
  const p = new URLSearchParams({ s: state.symbol, tf: state.tf });
  if (state.range === "custom") {
    if (state.from) p.set("from", state.from);
    if (state.to) p.set("to", state.to);
  } else {
    p.set("r", state.range);
  }
  history.replaceState(null, "", "#" + p.toString());
  store.set("apex.view", p.toString());
}

function restoreState() {
  const saved = location.hash.length > 1 ? location.hash.slice(1) : store.get("apex.view") || "";
  const p = new URLSearchParams(saved);
  const symbols = new Set(state.pool.map((x) => x.symbol));
  const wanted = (p.get("s") || "").toUpperCase();
  state.symbol = symbols.has(wanted) ? wanted : symbols.has("RELIANCE") ? "RELIANCE" : (state.pool[0] || {}).symbol;
  if (["1D", "1W", "1M"].includes(p.get("tf"))) state.tf = p.get("tf");
  if (p.get("from") || p.get("to")) {
    state.range = "custom";
    state.from = p.get("from");
    state.to = p.get("to");
  } else if (p.get("r") in RANGE_MONTHS || p.get("r") === "All") {
    state.range = p.get("r");
  }
}

async function start() {
  createChart();
  setupSearch();
  setupControls();
  try {
    const response = await fetch("/api/symbols");
    const body = await response.json();
    state.pool = body.symbols;
    state.dataUntil = body.data_until;
    state.mainStrategy = body.main_strategy;
    drawLayer.setAccount(body.account);
    $("dataUntil").textContent = `${state.pool.length} stocks · data to ${body.data_until}`;
  } catch (error) {
    showMessage(`Couldn't reach the ApexEngine server. Is <code>uv run apex web</code> running?`);
    return;
  }
  restoreState();
  load();
}

start();
