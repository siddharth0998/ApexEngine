// Drawing tools for the ApexEngine chart: trend line, horizontal line,
// rectangle, Fibonacci retracement, long/short position and measure.
//
// Lightweight Charts has no drawing tools, so this file adds them as a
// "series primitive" (its plugin API): our paint() runs inside the chart's
// own redraw, so drawings pan and zoom with the candles. Mouse handling sits
// on the chart's wrapper in the capture phase, so a click that starts or
// moves a drawing never reaches the chart (which would otherwise pan).
//
// Each drawing is anchored to dates and prices, not pixels or bar numbers,
// so it stays in place across 1D/1W/1M and date ranges. Drawings are saved
// per stock on the local server: PUT /api/drawings/<SYMBOL>.
// Uses fmt, rupees, esc, signed, cssVar and store from app.js.
"use strict";

const DRAW_TOOLS = {
  cursor: { label: "Cursor", key: "Esc", icon: '<path d="M4 2.5l10 6.2-4.3 1.2-2.2 4.3z"/>' },
  trend: { label: "Trend", name: "Trend line", key: "T", clicks: 2, icon: '<path d="M3 15L15 3"/><circle cx="3" cy="15" r="1.5"/><circle cx="15" cy="3" r="1.5"/>' },
  hline: { label: "Level", name: "Horizontal line", key: "H", clicks: 1, icon: '<path d="M1.5 9h15"/><circle cx="9" cy="9" r="1.5"/>' },
  rect: { label: "Box", name: "Rectangle", key: "R", clicks: 2, icon: '<rect x="2.5" y="4.5" width="13" height="9" rx="1"/>' },
  fib: { label: "Fib", name: "Fib retracement", key: "F", clicks: 2, icon: '<path d="M2 3h14M2 6.5h14M2 9h14M2 11.5h14M2 15h14"/>' },
  long: { label: "Long", name: "Long position", key: "L", clicks: 1, icon: '<path d="M2 15l5-5 3 3 6-7"/><path d="M12 6h4v4"/>' },
  short: { label: "Short", name: "Short position", key: "S", clicks: 1, icon: '<path d="M2 3l5 5 3-3 6 7"/><path d="M12 12h4V8"/>' },
  measure: { label: "Measure", name: "Measure", key: "M", clicks: 2, icon: '<path d="M9 2v14M5 6l4-4 4 4M5 12l4 4 4-4"/>' },
};
const DRAW_ICONS = {
  magnet: '<path d="M4 3v6a5 5 0 0010 0V3"/><path d="M4 6h3M11 6h3"/>',
  undo: '<path d="M6 4L2.5 7.5 6 11"/><path d="M3 7.5h7.5a4 4 0 010 8H8"/>',
  trash: '<path d="M3 5h12M7 5V3h4v2M5 5l1 11h6l1-11"/>',
};
// Fibonacci levels and colours (the usual retracement set plus two extensions).
const FIB_LEVELS = [
  [0, "#787b86"], [0.236, "#f23645"], [0.382, "#ff9800"], [0.5, "#4caf50"], [0.618, "#089981"],
  [0.786, "#2962ff"], [1, "#787b86"], [1.272, "#9c27b0"], [1.618, "#e91e63"],
];
const DRAW_FONT = '11px -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif';
const HANDLE_RADIUS = 5, HIT_PX = 6, MAGNET_PX = 24;

// --- Dates <-> chart positions ------------------------------------------------

const DAY_MS = 864e5;
const dayNum = (t) => Date.parse(t + "T00:00:00Z") / DAY_MS;
const isoDay = (n) => new Date(Math.round(n) * DAY_MS).toISOString().slice(0, 10);
const round2 = (v) => Math.round(v * 100) / 100;

// Monday-Friday days in (a, b], counted with a formula (no loop over days).
function weekdaysBetween(a, b) {
  const upTo = (d) => {  // weekdays from a fixed Monday up to day d
    const s = d + 3;     // day 0 (1970-01-01) was a Thursday
    const weeks = Math.floor(s / 7);
    return weeks * 5 + Math.min(s - weeks * 7 + 1, 5);
  };
  return upTo(b) - upTo(a);
}

// Bars between dates a <= b beyond the loaded data, on the timeframe's calendar.
function stepsBetween(a, b, tf) {
  if (tf === "1W") return (dayNum(b) - dayNum(a)) / 7;
  if (tf === "1M") return (dayNum(b) - dayNum(a)) / 30.44;
  return weekdaysBetween(dayNum(a), dayNum(b));
}

// The date k bars after (or before, k < 0) date t, beyond the loaded data.
function addSteps(t, k, tf) {
  if (tf === "1W") return isoDay(dayNum(t) + 7 * k);
  if (tf === "1M") {
    const d = new Date(t + "T00:00:00Z");
    d.setUTCMonth(d.getUTCMonth() + k);
    return d.toISOString().slice(0, 10);
  }
  let d = dayNum(t);
  const step = k > 0 ? 1 : -1;
  for (let left = Math.abs(k); left > 0;) {
    d += step;
    const weekday = new Date(d * DAY_MS).getUTCDay();
    if (weekday !== 0 && weekday !== 6) left--;
  }
  return isoDay(d);
}

// --- The drawing layer ----------------------------------------------------------

function createDrawingLayer({ chart, series, wrap, toolbar, card }) {
  let symbol = null, drawings = [], bars = [], times = [], tf = "1D", atr = null;
  let account = {
    capital: 1000000, risk_pct: 1, max_position_pct: 20,
    costs: { brokerage_pct: 0, brokerage_max: 20, stt_pct: 0.1, exchange_pct: 0.00297, sebi_pct: 0.0001, stamp_pct: 0.015, gst_pct: 18 },
  };
  let tool = "cursor", magnet = store.get("apex.magnet") !== "off";
  let selectedId = null, hoverId = null, hoverHandle = null;
  let creating = null;  // { d, x, y, moved }: a two-click drawing being placed
  let drag = null;      // { d, handle, x, y, index, price, orig, moved }
  let undoStack = [], pendingSave = null, saveTimer = null, statusTimer = null;
  let colors = {}, paneWidth = 0;
  let requestUpdate = () => {};

  // --- Coordinates ---

  function timeToIndex(t) {
    const n = times.length;
    if (!n) return null;
    if (t >= times[n - 1]) return n - 1 + stepsBetween(times[n - 1], t, tf);
    if (t <= times[0]) return -stepsBetween(t, times[0], tf);
    let lo = 0, hi = n - 1;  // times[lo] <= t < times[hi]
    while (hi - lo > 1) {
      const mid = (lo + hi) >> 1;
      if (times[mid] <= t) lo = mid; else hi = mid;
    }
    return lo + (dayNum(t) - dayNum(times[lo])) / (dayNum(times[hi]) - dayNum(times[lo]));
  }

  function indexToTime(i) {
    const n = times.length;
    if (i >= 0 && i < n) return times[i];
    return i >= n ? addSteps(times[n - 1], i - (n - 1), tf) : addSteps(times[0], i, tf);
  }

  // Lightweight Charts only maps whole bar numbers to pixels, so a date that
  // falls inside a bar (a Wednesday on the weekly chart) is interpolated.
  function xAt(index) {
    if (index === null) return null;
    const ts = chart.timeScale(), whole = Math.floor(index), x0 = ts.logicalToCoordinate(whole);
    if (x0 === null || index === whole) return x0;
    return x0 + (index - whole) * (ts.logicalToCoordinate(whole + 1) - x0);
  }

  const X = (t) => xAt(timeToIndex(t));
  const Y = (p) => series.priceToCoordinate(p);
  const indexAt = (x) => chart.timeScale().coordinateToLogical(x);

  // The anchor under the mouse: the nearest bar's date and the price at y,
  // pulled to the bar's open/high/low/close when the magnet is on and close.
  function pointAt(x, y) {
    const i = Math.round(indexAt(x) ?? 0);
    let p = series.coordinateToPrice(y);
    if (magnet && i >= 0 && i < bars.length) {
      const b = bars[i];
      let best = null, bestDist = MAGNET_PX;
      for (const v of [b.open, b.high, b.low, b.close]) {
        const dist = Math.abs(Y(v) - y);
        if (dist < bestDist) { best = v; bestDist = dist; }
      }
      if (best !== null) p = best;
    }
    return { t: indexToTime(i), p: round2(p) };
  }

  function shiftTime(t, bars) {
    return bars ? indexToTime(Math.round(timeToIndex(t)) + bars) : t;
  }

  function inPane(x, y) {
    return x >= 0 && y >= 0 && x <= chart.timeScale().width() && y <= wrap.clientHeight - chart.timeScale().height();
  }

  function localXY(e) {
    const r = wrap.getBoundingClientRect();
    return [e.clientX - r.left, e.clientY - r.top];
  }

  // --- Drawings ---

  const selected = () => drawings.find((d) => d.id === selectedId) || null;

  function newDrawing(type, pt) {
    const d = { id: Math.random().toString(36).slice(2, 10), type, a: pt };
    if (type === "long" || type === "short") {
      // Same defaults as the engine: stop 2 x ATR away, target at 2R.
      const risk = atr ? 2 * atr : pt.p * 0.05, sign = type === "long" ? 1 : -1;
      d.stop = round2(pt.p - sign * risk);
      d.target = round2(pt.p + sign * 2 * risk);
      d.end = indexToTime(Math.round(timeToIndex(pt.t)) + 25);
      d.qty = null;  // null = size from capital and risk
    } else if (type !== "hline") {
      d.b = { ...pt };
    }
    return d;
  }

  function handles(d) {
    const h = (name, t, p) => ({ name, x: X(t), y: Y(p) });
    switch (d.type) {
      case "trend": case "fib": case "measure":
        return [h("a", d.a.t, d.a.p), h("b", d.b.t, d.b.p)];
      case "rect":
        return [h("a", d.a.t, d.a.p), h("b", d.b.t, d.b.p), h("ab", d.a.t, d.b.p), h("ba", d.b.t, d.a.p)];
      case "long": case "short":
        return [h("entry", d.a.t, d.a.p), h("stop", d.a.t, d.stop), h("target", d.a.t, d.target), h("end", d.end, d.a.p)];
      default:
        return [];
    }
  }

  function distToSegment(px, py, x1, y1, x2, y2) {
    const dx = x2 - x1, dy = y2 - y1, len = dx * dx + dy * dy;
    const k = len ? Math.max(0, Math.min(1, ((px - x1) * dx + (py - y1) * dy) / len)) : 0;
    return Math.hypot(px - (x1 + k * dx), py - (y1 + k * dy));
  }

  const inBox = (x, y, x1, y1, x2, y2) =>
    x >= Math.min(x1, x2) - HIT_PX && x <= Math.max(x1, x2) + HIT_PX && y >= Math.min(y1, y2) - HIT_PX && y <= Math.max(y1, y2) + HIT_PX;

  function hitsBody(d, x, y) {
    switch (d.type) {
      case "hline":
        return Math.abs(Y(d.a.p) - y) <= HIT_PX;
      case "trend":
        return distToSegment(x, y, X(d.a.t), Y(d.a.p), X(d.b.t), Y(d.b.p)) <= HIT_PX;
      case "rect": case "measure":
        return inBox(x, y, X(d.a.t), Y(d.a.p), X(d.b.t), Y(d.b.p));
      case "fib": {
        const x1 = Math.min(X(d.a.t), X(d.b.t)), x2 = Math.max(X(d.a.t), X(d.b.t));
        if (x < x1 - HIT_PX || x > x2 + HIT_PX) return false;
        return FIB_LEVELS.some(([level]) => Math.abs(Y(fibPrice(d, level)) - y) <= HIT_PX);
      }
      case "long": case "short":
        return inBox(x, y, X(d.a.t), Y(d.stop), positionRight(d), Y(d.target));
    }
    return false;
  }

  // The drawing (and handle) under the mouse; handles first, newest drawing first.
  function hitTest(x, y) {
    const sel = selected();
    const order = [...drawings].reverse().filter((d) => d !== sel);
    if (sel) order.unshift(sel);
    for (const d of order) {
      for (const h of handles(d)) {
        if (h.x !== null && h.y !== null && Math.hypot(h.x - x, h.y - y) <= HANDLE_RADIUS + 3) return { d, handle: h.name };
      }
    }
    for (const d of order) if (hitsBody(d, x, y)) return { d, handle: null };
    return null;
  }

  // --- Numbers shown on and beside the drawings ---

  const fibPrice = (d, level) => d.b.p + (d.a.p - d.b.p) * level;  // 0 at the end point, 1 at the start
  const pct = (v, digits = 2) => `${v > 0 ? "+" : v < 0 ? "−" : ""}${fmt(Math.abs(v), digits)}%`;
  const money = (v) => `${v > 0 ? "+" : v < 0 ? "−" : ""}₹${fmt(Math.abs(v), 0)}`;

  function change(d) {
    const diff = d.b.p - d.a.p;
    return {
      diff, pct: d.a.p ? diff / d.a.p * 100 : 0,
      bars: Math.round(timeToIndex(d.b.t) - timeToIndex(d.a.t)),
      days: Math.round(dayNum(d.b.t) - dayNum(d.a.t)),
    };
  }

  // Indian delivery charges for one round trip, as in config/backtest.yaml.
  function charges(buyPrice, sellPrice, qty) {
    const c = account.costs, buy = qty * buyPrice, sell = qty * sellPrice, turnover = buy + sell;
    const brokerage = Math.min(buy * c.brokerage_pct / 100, c.brokerage_max) + Math.min(sell * c.brokerage_pct / 100, c.brokerage_max);
    const exchange = turnover * c.exchange_pct / 100, sebi = turnover * c.sebi_pct / 100;
    const gst = (brokerage + exchange + sebi) * c.gst_pct / 100;
    return brokerage + turnover * c.stt_pct / 100 + exchange + sebi + buy * c.stamp_pct / 100 + gst;
  }

  // What happened after the entry, on the loaded candles: the first bar to
  // reach the stop or the target (stop first if one bar touched both).
  function outcome(d, sign) {
    const n = bars.length, start = timeToIndex(d.a.t), end = timeToIndex(d.end);
    if (start === null || start > n - 1) return { status: "pending" };
    if (start < 0) return { status: "unknown" };
    const first = Math.ceil(start - 1e-9) + 1, last = Math.min(n - 1, Math.floor(end + 1e-9));
    for (let i = first; i <= last; i++) {
      const b = bars[i];
      const worst = sign > 0 ? b.low : b.high, best = sign > 0 ? b.high : b.low;
      const beyond = (price, level) => sign * (price - level);
      if (beyond(b.open, d.stop) <= 0) return { status: "stop", time: b.time, price: b.open, gap: true };
      if (beyond(worst, d.stop) <= 0) return { status: "stop", time: b.time, price: d.stop };
      if (beyond(b.open, d.target) >= 0) return { status: "target", time: b.time, price: b.open, gap: true };
      if (beyond(best, d.target) >= 0) return { status: "target", time: b.time, price: d.target };
    }
    if (last < first) return { status: "open", time: bars[n - 1].time, price: bars[n - 1].close, fresh: true };
    const b = bars[last];
    return { status: last === n - 1 && end >= n - 1 ? "open" : "expired", time: b.time, price: b.close };
  }

  function position(d) {
    const sign = d.type === "long" ? 1 : -1, entry = d.a.p;
    const riskPerShare = sign * (entry - d.stop), rewardPerShare = sign * (d.target - entry);
    const valid = riskPerShare > 0 && rewardPerShare > 0;
    const autoQty = riskPerShare > 0
      ? Math.max(0, Math.floor(Math.min(account.capital * account.risk_pct / 100 / riskPerShare, account.capital * account.max_position_pct / 100 / entry)))
      : 0;
    const qty = d.qty ?? autoQty;
    const result = (exit) => {
      const gross = sign * (exit - entry) * qty;
      const cost = charges(sign > 0 ? entry : exit, sign > 0 ? exit : entry, qty);
      return { gross, cost, net: gross - cost, pct: sign * (exit / entry - 1) * 100 };
    };
    const out = valid ? outcome(d, sign) : { status: "invalid" };
    return {
      sign, entry, valid, qty, autoQty, value: qty * entry,
      rr: valid ? rewardPerShare / riskPerShare : null,
      atTarget: result(d.target), atStop: result(d.stop),
      outcome: out, atOutcome: out.price !== undefined ? result(out.price) : null,
    };
  }

  function outcomeText(s, long = true) {
    const o = s.outcome, r = s.atOutcome;
    switch (o.status) {
      case "target": return `Target hit ${o.time}${o.gap ? " (gapped)" : ""}: ${money(r.net)} net`;
      case "stop": return `Stopped ${o.time}${o.gap ? " (gapped)" : ""}: ${money(r.net)} net`;
      case "open": return o.fresh ? "Entry is on the last candle" : `Open, at ${fmt(o.price)}: ${money(r.gross)}${long ? ` (${pct(r.pct)})` : ""}`;
      case "expired": return `Neither hit by the end date (close ${fmt(o.price)})`;
      case "pending": return "Entry date is after the last candle";
      case "unknown": return "Entry is before the loaded date range";
      default: return "";
    }
  }

  const positionRight = (d) => Math.max(X(d.end) ?? 0, (X(d.a.t) ?? 0) + 12);

  // --- Painting ---

  function alpha(color, a) {
    const m = /^#([0-9a-f]{6})$/i.exec(color);
    if (!m) return color;
    const n = parseInt(m[1], 16);
    return `rgba(${n >> 16}, ${(n >> 8) & 255}, ${n & 255}, ${a})`;
  }

  function line(ctx, x1, y1, x2, y2, color, width = 1.5, dash = []) {
    ctx.strokeStyle = color;
    ctx.lineWidth = width;
    ctx.setLineDash(dash);
    ctx.beginPath();
    ctx.moveTo(x1, y1);
    ctx.lineTo(x2, y2);
    ctx.stroke();
    ctx.setLineDash([]);
  }

  // A text box. `align` is the box's anchor: left/center/right; `base`: top/middle/bottom.
  function label(ctx, text, x, y, bg, { fg = "#ffffff", align = "center", base = "middle" } = {}) {
    ctx.font = DRAW_FONT;
    const w = ctx.measureText(text).width + 10, h = 18;
    let left = align === "center" ? x - w / 2 : align === "right" ? x - w : x;
    left = Math.max(2, Math.min(left, paneWidth - w - 2));  // keep it inside the chart
    const top = base === "middle" ? y - h / 2 : base === "bottom" ? y - h : y;
    ctx.fillStyle = bg;
    ctx.beginPath();
    if (ctx.roundRect) ctx.roundRect(left, top, w, h, 4); else ctx.rect(left, top, w, h);
    ctx.fill();
    ctx.fillStyle = fg;
    ctx.textAlign = "left";
    ctx.textBaseline = "middle";
    ctx.fillText(text, left + 5, top + h / 2 + 0.5);
  }

  const PAINT = {
    trend(ctx, d, active) {
      const x1 = X(d.a.t), y1 = Y(d.a.p), x2 = X(d.b.t), y2 = Y(d.b.p);
      line(ctx, x1, y1, x2, y2, colors.line, 2);
      if (active) {
        const c = change(d);
        label(ctx, `${pct(c.pct)} · ${c.bars} bars`, x2, y2 + (y2 >= y1 ? 14 : -14), alpha(colors.line, 0.9));
      }
    },
    hline(ctx, d, active, width) {
      const y = Y(d.a.p);
      line(ctx, 0, y, width, y, colors.level, active ? 2 : 1.5);
    },
    rect(ctx, d) {
      const x1 = X(d.a.t), y1 = Y(d.a.p), x2 = X(d.b.t), y2 = Y(d.b.p);
      ctx.fillStyle = alpha(colors.line, 0.12);
      ctx.fillRect(Math.min(x1, x2), Math.min(y1, y2), Math.abs(x2 - x1), Math.abs(y2 - y1));
      ctx.strokeStyle = colors.line;
      ctx.lineWidth = 1.5;
      ctx.strokeRect(Math.min(x1, x2), Math.min(y1, y2), Math.abs(x2 - x1), Math.abs(y2 - y1));
    },
    fib(ctx, d) {
      const xa = X(d.a.t), xb = X(d.b.t);
      const x1 = Math.min(xa, xb), x2 = Math.max(xa, xb, x1 + 40);
      let prevY = null;
      for (const [level, color] of FIB_LEVELS) {
        const price = fibPrice(d, level), y = Y(price);
        if (prevY !== null && level <= 1) {
          ctx.fillStyle = alpha(color, 0.08);
          ctx.fillRect(x1, Math.min(prevY, y), x2 - x1, Math.abs(y - prevY));
        }
        line(ctx, x1, y, x2, y, color, 1);
        prevY = y;
      }
      line(ctx, xa, Y(d.a.p), xb, Y(d.b.p), colors.muted, 1, [4, 4]);
      // Labels in boxes left of the levels (inside, if there's no room on the left).
      ctx.font = DRAW_FONT;
      const widest = Math.max(...FIB_LEVELS.map(([level]) => ctx.measureText(`${level} (${fmt(fibPrice(d, level))})`).width)) + 14;
      const outside = x1 - widest >= 0;
      for (const [level, color] of FIB_LEVELS) {
        const price = fibPrice(d, level);
        label(ctx, `${level} (${fmt(price)})`, outside ? x1 - 4 : x1 + 4, Y(price), alpha(colors.bg, 0.85),
          { fg: color, align: outside ? "right" : "left" });
      }
    },
    measure(ctx, d) {
      const x1 = X(d.a.t), y1 = Y(d.a.p), x2 = X(d.b.t), y2 = Y(d.b.p);
      const c = change(d), color = c.diff >= 0 ? colors.up : colors.down;
      ctx.fillStyle = alpha(color, 0.16);
      ctx.fillRect(Math.min(x1, x2), Math.min(y1, y2), Math.abs(x2 - x1), Math.abs(y2 - y1));
      const midX = (x1 + x2) / 2, midY = (y1 + y2) / 2;
      line(ctx, midX, y1, midX, y2, color, 1.5);
      line(ctx, x1, midY, x2, midY, color, 1, [3, 3]);
      const text = `${c.diff >= 0 ? "+" : "−"}${fmt(Math.abs(c.diff))} (${pct(c.pct)}) · ${c.bars} bars · ${c.days}d`;
      label(ctx, text, midX, c.diff >= 0 ? Math.min(y1, y2) - 6 : Math.max(y1, y2) + 6, color, { base: c.diff >= 0 ? "bottom" : "top" });
    },
    long(ctx, d, active) { paintPosition(ctx, d, active); },
    short(ctx, d, active) { paintPosition(ctx, d, active); },
  };

  function paintPosition(ctx, d, active) {
    const s = position(d);
    const x0 = X(d.a.t), x1 = positionRight(d), ye = Y(d.a.p), ys = Y(d.stop), yt = Y(d.target);
    ctx.fillStyle = alpha(colors.up, 0.16);
    ctx.fillRect(x0, Math.min(ye, yt), x1 - x0, Math.abs(yt - ye));
    ctx.fillStyle = alpha(colors.down, 0.16);
    ctx.fillRect(x0, Math.min(ye, ys), x1 - x0, Math.abs(ys - ye));
    line(ctx, x0, ye, x1, ye, colors.muted, 1.5);

    const o = s.outcome;
    if (o.time && !o.fresh) {
      const xe = X(o.time), y = Y(o.price);
      const color = o.status === "stop" ? colors.down : o.status === "target" ? colors.up : colors.muted;
      ctx.fillStyle = alpha(color, 0.18);
      ctx.fillRect(x0, Math.min(ye, y), xe - x0, Math.abs(y - ye));
      line(ctx, x0, ye, xe, y, colors.fg, 1, [4, 3]);
    }

    const mid = (x0 + x1) / 2, up = s.sign > 0;
    const t = s.atTarget, st = s.atStop;
    label(ctx, `Target ${fmt(d.target)} · ${pct(t.pct)} · ${money(t.gross)}${s.rr ? ` · R:R ${fmt(s.rr, 2)}` : ""}`,
      mid, up ? Math.min(yt, ye) - 4 : Math.max(yt, ye) + 4, colors.up, { base: up ? "bottom" : "top" });
    label(ctx, `Stop ${fmt(d.stop)} · ${pct(st.pct)} · ${money(st.gross)}`,
      mid, up ? Math.max(ys, ye) + 4 : Math.min(ys, ye) - 4, colors.down, { base: up ? "top" : "bottom" });
    if (active || s.outcome.status !== "invalid") {
      const head = s.valid ? `${up ? "Long" : "Short"} ${fmt(s.qty, 0)} @ ${fmt(d.a.p)}` : `Check the stop and target`;
      label(ctx, head, mid, ye, alpha(colors.fg, 0.85), { fg: colors.bg });
    }
  }

  function paint(ctx, width) {
    if (!times.length) return;
    paneWidth = width;
    for (const d of drawings) {
      const active = d.id === selectedId || d.id === hoverId;
      try {
        PAINT[d.type](ctx, d, active, width);
      } catch {
        // A coordinate can be null for a moment (e.g. before the first data); skip that frame.
      }
    }
    const shown = drawings.find((d) => d.id === selectedId) || drawings.find((d) => d.id === hoverId);
    if (!shown) return;
    for (const h of handles(shown)) {
      if (h.x === null || h.y === null) continue;
      ctx.beginPath();
      ctx.arc(h.x, h.y, HANDLE_RADIUS, 0, Math.PI * 2);
      ctx.fillStyle = colors.bg;
      ctx.fill();
      ctx.lineWidth = 2;
      ctx.strokeStyle = h.name === hoverHandle && shown.id === hoverId ? colors.level : colors.accent;
      ctx.stroke();
    }
  }

  // Price-axis labels: every horizontal line, and the selected position's levels.
  function axisViews() {
    const view = (price, color) => ({
      coordinate: () => Y(price) ?? -100, text: () => fmt(price), textColor: () => "#ffffff",
      backColor: () => color, visible: () => true, tickVisible: () => true,
    });
    const out = drawings.filter((d) => d.type === "hline").map((d) => view(d.a.p, colors.level));
    const sel = selected();
    if (sel && (sel.type === "long" || sel.type === "short")) {
      out.push(view(sel.a.p, colors.muted), view(sel.stop, colors.down), view(sel.target, colors.up));
    }
    return out;
  }

  const paneView = {
    zOrder: () => "top",
    renderer: () => ({ draw: (target) => target.useMediaCoordinateSpace(({ context, mediaSize }) => paint(context, mediaSize.width)) }),
  };
  // Stretch the price scale so a position's stop and target stay on screen
  // while any part of it is in view.
  function autoscaleInfo(from, to) {
    let min = Infinity, max = -Infinity;
    for (const d of drawings) {
      if (d.type !== "long" && d.type !== "short") continue;
      if (timeToIndex(d.end) < from || timeToIndex(d.a.t) > to) continue;
      min = Math.min(min, d.stop, d.target, d.a.p);
      max = Math.max(max, d.stop, d.target, d.a.p);
    }
    return min <= max ? { priceRange: { minValue: min, maxValue: max } } : null;
  }

  series.attachPrimitive({
    attached: (params) => { requestUpdate = params.requestUpdate; },
    detached: () => { requestUpdate = () => {}; },
    updateAllViews: () => {},
    paneViews: () => [paneView],
    priceAxisViews: () => (times.length ? axisViews() : []),
    autoscaleInfo: (from, to) => (times.length ? autoscaleInfo(from, to) : null),
  });

  // --- Mouse ---

  function stop(e) {
    e.stopPropagation();
    e.preventDefault();
  }

  function onDown(e) {
    if (e.button !== 0 || !times.length) return;
    const [x, y] = localXY(e);
    if (!inPane(x, y)) return;
    if (creating) {
      finishCreate(x, y);
      return stop(e);
    }
    if (tool !== "cursor") {
      startCreate(x, y);
      return stop(e);
    }
    const hit = hitTest(x, y);
    if (hit) {
      select(hit.d.id);
      pushUndo();
      drag = { d: hit.d, handle: hit.handle, x, y, index: indexAt(x), price: series.coordinateToPrice(y), orig: structuredClone(hit.d), moved: false };
      return stop(e);
    }
    if (selectedId) select(null);  // and let the chart have the click
  }

  function onMove(e) {
    const [x, y] = localXY(e);
    if (creating) {
      if (Math.hypot(x - creating.x, y - creating.y) > 5) creating.moved = true;
      creating.d.b = pointAt(x, y);
      return changed(false);
    }
    if (drag) {
      if (Math.hypot(x - drag.x, y - drag.y) > 2) drag.moved = true;
      if (drag.moved) moveDrag(x, y);
      return;
    }
    const hit = wrap.contains(e.target) && inPane(x, y) && tool === "cursor" ? hitTest(x, y) : null;
    const id = hit ? hit.d.id : null, handle = hit ? hit.handle : null;
    if (id !== hoverId || handle !== hoverHandle) {
      hoverId = id;
      hoverHandle = handle;
      wrap.classList.toggle("over-drawing", !!hit && !handle);
      wrap.classList.toggle("over-handle", !!handle);
      requestUpdate();
    }
  }

  function onUp(e) {
    if (creating && creating.moved) {
      const [x, y] = localXY(e);
      finishCreate(x, y);
    } else if (drag) {
      if (!drag.moved) undoStack.pop();
      else changed();
      drag = null;
    }
  }

  function moveDrag(x, y) {
    const { d, handle, orig } = drag;
    const pt = pointAt(x, y);
    switch (handle) {
      case "a": case "b": d[handle] = pt; break;
      case "ab": d.a.t = pt.t; d.b.p = pt.p; break;
      case "ba": d.b.t = pt.t; d.a.p = pt.p; break;
      case "entry": d.a = pt; break;
      case "stop": d.stop = pt.p; break;
      case "target": d.target = pt.p; break;
      case "end": d.end = pt.t; break;
      default: {  // move the whole drawing
        const shift = Math.round((indexAt(x) ?? 0) - (drag.index ?? 0));
        const dp = (series.coordinateToPrice(y) ?? 0) - (drag.price ?? 0);
        const moved = (p) => ({ t: shiftTime(p.t, shift), p: round2(p.p + dp) });
        d.a = moved(orig.a);
        if (orig.b) d.b = moved(orig.b);
        if (orig.end) {
          d.end = shiftTime(orig.end, shift);
          d.stop = round2(orig.stop + dp);
          d.target = round2(orig.target + dp);
        }
      }
    }
    changed(false);
  }

  function startCreate(x, y) {
    pushUndo();
    const d = newDrawing(tool, pointAt(x, y));
    drawings.push(d);
    selectedId = d.id;
    if (DRAW_TOOLS[tool].clicks === 1) {
      if (d.end) scrollIntoView(timeToIndex(d.end) + 3);
      setTool("cursor");
      return changed();
    }
    creating = { d, x, y, moved: false };
    changed(false);
  }

  // Scroll right (keeping the zoom) until bar `index` is on screen.
  function scrollIntoView(index) {
    const ts = chart.timeScale(), range = ts.getVisibleLogicalRange();
    if (!range || index <= range.to) return;
    const shift = index - range.to;
    ts.setVisibleLogicalRange({ from: range.from + shift, to: range.to + shift });
  }

  function finishCreate(x, y) {
    const d = creating.d;
    d.b = pointAt(x, y);
    creating = null;
    if (d.a.t === d.b.t && d.a.p === d.b.p) {  // a click without a second point
      drawings = drawings.filter((other) => other !== d);
      undoStack.pop();
      selectedId = null;
    }
    setTool("cursor");
    changed();
  }

  function cancelCreate() {
    if (!creating) return false;
    drawings = drawings.filter((d) => d !== creating.d);
    creating = null;
    undoStack.pop();
    selectedId = null;
    changed(false);
    return true;
  }

  wrap.addEventListener("mousedown", onDown, true);
  window.addEventListener("mousemove", onMove);
  window.addEventListener("mouseup", onUp);

  // --- Keyboard ---

  document.addEventListener("keydown", (e) => {
    if (e.target.closest && e.target.closest("input, textarea, select")) return;
    if (e.metaKey || e.ctrlKey) {
      if (e.key.toLowerCase() === "z" && !e.shiftKey) { e.preventDefault(); undo(); }
      return;
    }
    if (e.key === "Escape") {
      if (!cancelCreate()) { setTool("cursor"); select(null); }
      return;
    }
    if ((e.key === "Delete" || e.key === "Backspace") && selectedId) {
      e.preventDefault();
      remove(selectedId);
      return;
    }
    if (e.altKey || e.shiftKey) return;
    if (e.key.toLowerCase() === "g") return toggleMagnet();
    const name = Object.keys(DRAW_TOOLS).find((k) => DRAW_TOOLS[k].key === e.key.toUpperCase());
    if (name) setTool(name);
  });

  // --- Editing, undo, saving ---

  function pushUndo() {
    undoStack.push(JSON.stringify(drawings));
    if (undoStack.length > 100) undoStack.shift();
  }

  function undo() {
    if (cancelCreate()) return;
    const previous = undoStack.pop();
    if (previous === undefined) return status("Nothing to undo");
    drawings = JSON.parse(previous);
    if (!selected()) selectedId = null;
    changed();
  }

  function remove(id) {
    pushUndo();
    drawings = drawings.filter((d) => d.id !== id);
    if (selectedId === id) selectedId = null;
    if (hoverId === id) hoverId = null;
    changed();
  }

  function clearAll() {
    if (!drawings.length) return;
    if (!confirm(`Delete all ${drawings.length} drawings on ${symbol}? (⌘Z / Ctrl+Z undoes it)`)) return;
    pushUndo();
    drawings = [];
    selectedId = hoverId = null;
    changed();
  }

  function select(id) {
    if (id === selectedId) return;
    selectedId = id;
    renderCard();
    requestUpdate();
    if (id) card.closest(".panel")?.scrollTo({ top: 0, behavior: "smooth" });
  }

  // Redraw, refresh the card, and (unless mid-gesture) save.
  function changed(save = true) {
    requestUpdate();
    renderCard();
    if (save) scheduleSave();
  }

  function scheduleSave() {
    if (!symbol) return;
    pendingSave = { symbol, body: JSON.stringify({ drawings }) };
    clearTimeout(saveTimer);
    saveTimer = setTimeout(flushSave, 400);
  }

  async function flushSave() {
    clearTimeout(saveTimer);
    const job = pendingSave;
    pendingSave = null;
    if (!job) return;
    try {
      const response = await fetch(`/api/drawings/${encodeURIComponent(job.symbol)}`, {
        method: "PUT", headers: { "Content-Type": "application/json" }, body: job.body,
      });
      if (!response.ok) throw new Error((await response.json()).detail || response.statusText);
      status("Saved");
    } catch (error) {
      status(`Couldn't save drawings: ${error.message}`, true);
    }
  }

  function status(text, sticky = false) {
    const box = toolbar.querySelector(".draw-status");
    box.textContent = text;
    box.classList.toggle("error", sticky);
    clearTimeout(statusTimer);
    if (!sticky) statusTimer = setTimeout(() => { box.textContent = ""; }, 1500);
  }

  // --- Toolbar ---

  const svg = (paths) => `<svg viewBox="0 0 18 18" aria-hidden="true">${paths}</svg>`;

  function renderToolbar() {
    const toolButtons = Object.entries(DRAW_TOOLS).map(([name, t]) =>
      `<button type="button" data-tool="${name}" title="${esc(t.name || t.label)} (${t.key})" aria-pressed="${tool === name}"
        class="${tool === name ? "active" : ""}">${svg(t.icon)}<span>${esc(t.label)}</span></button>`).join("");
    toolbar.innerHTML = `
      <div class="group" role="group" aria-label="Drawing tools">${toolButtons}</div>
      <div class="group" role="group" aria-label="Drawing options">
        <button type="button" data-act="magnet" class="${magnet ? "on" : ""}" aria-pressed="${magnet}"
          title="Magnet (G): snap points to the candle's open, high, low or close">${svg(DRAW_ICONS.magnet)}</button>
        <button type="button" data-act="undo" title="Undo (⌘Z / Ctrl+Z)">${svg(DRAW_ICONS.undo)}</button>
        <button type="button" data-act="clear" title="Delete all drawings on this stock">${svg(DRAW_ICONS.trash)}</button>
      </div>
      <span class="draw-status small muted" role="status"></span>`;
  }

  function setTool(name) {
    if (creating && name !== tool) cancelCreate();
    tool = name;
    wrap.classList.toggle("drawing", tool !== "cursor");
    for (const b of toolbar.querySelectorAll("[data-tool]")) {
      b.classList.toggle("active", b.dataset.tool === tool);
      b.setAttribute("aria-pressed", String(b.dataset.tool === tool));
    }
  }

  function toggleMagnet() {
    magnet = !magnet;
    store.set("apex.magnet", magnet ? "on" : "off");
    const b = toolbar.querySelector('[data-act="magnet"]');
    b.classList.toggle("on", magnet);
    b.setAttribute("aria-pressed", String(magnet));
    status(magnet ? "Magnet on" : "Magnet off");
  }

  toolbar.addEventListener("click", (e) => {
    const b = e.target.closest("button");
    if (!b) return;
    if (b.dataset.tool) setTool(b.dataset.tool === tool ? "cursor" : b.dataset.tool);
    else if (b.dataset.act === "magnet") toggleMagnet();
    else if (b.dataset.act === "undo") undo();
    else if (b.dataset.act === "clear") clearAll();
  });

  // --- The selected drawing's card (top of the side panel) ---

  const field = (name, labelText, value, extra = "") =>
    `<label>${labelText}<input type="number" step="0.05" data-f="${name}" value="${value ?? ""}" ${extra}></label>`;

  function cardBody(d) {
    switch (d.type) {
      case "long": case "short": {
        const s = position(d), c = account;
        const result = (r) => `${money(r.gross)} (${pct(r.pct)}) · charges ₹${fmt(r.cost, 0)} · <b>net ${money(r.net)}</b>`;
        return `<div class="fields">
            ${field("entry", "Entry", d.a.p)}${field("qty", "Quantity", d.qty, `step="1" min="0" placeholder="auto: ${s.autoQty}"`)}
            ${field("stop", "Stop", d.stop)}${field("target", "Target", d.target)}
          </div>
          ${s.valid ? "" : `<p class="warn">${d.type === "long" ? "A long needs stop < entry < target." : "A short needs target < entry < stop."}</p>`}
          <dl class="kv">
            <dt>Risk : reward</dt><dd>${s.rr ? `1 : ${fmt(s.rr, 2)}` : "–"}</dd>
            <dt>Position</dt><dd>${fmt(s.qty, 0)} × ${fmt(d.a.p)} = ${rupees(s.value, 0)} (${fmt(s.value / c.capital * 100, 1)}% of capital)</dd>
            <dt>At target</dt><dd>${result(s.atTarget)}</dd>
            <dt>At stop</dt><dd>${result(s.atStop)}</dd>
            <dt>Result</dt><dd>${outcomeText(s, d.type === "long")}</dd>
          </dl>
          <p class="small muted">Auto quantity risks ${fmt(c.risk_pct, 1)}% of ${rupees(c.capital, 0)} at the stop, capped at
            ${fmt(c.max_position_pct, 0)}% of capital (config/backtest.yaml). Charges are for delivery: STT, stamp duty,
            exchange, SEBI and GST.${d.type === "short" ? " In the cash market a short can only be intraday." : ""}
            Result uses the candles on screen (${esc(tf)}).</p>`;
      }
      case "fib": {
        const rows = FIB_LEVELS.map(([level, color]) =>
          `<dt><i class="swatch" style="background:${color}"></i>${level}</dt><dd>${fmt(fibPrice(d, level))}</dd>`).join("");
        return `<dl class="kv">${rows}</dl>
          <p class="small muted">Drawn from swing low to swing high, the levels show where a pullback might stop
            (0.382–0.618 is the usual zone). Drawn from high to low, 1.272 and 1.618 become upside targets.</p>`;
      }
      case "trend": case "measure": {
        const c = change(d);
        return `<dl class="kv">
          <dt>From</dt><dd>${esc(d.a.t)} · ${fmt(d.a.p)}</dd>
          <dt>To</dt><dd>${esc(d.b.t)} · ${fmt(d.b.p)}</dd>
          <dt>Change</dt><dd>${signed(c.diff, 2, "")} (${signed(c.pct, 2)})</dd>
          <dt>Length</dt><dd>${c.bars} bars · ${c.days} calendar days</dd>
        </dl>`;
      }
      case "rect": {
        const top = Math.max(d.a.p, d.b.p), bottom = Math.min(d.a.p, d.b.p);
        return `<dl class="kv">
          <dt>Top</dt><dd>${fmt(top)}</dd><dt>Bottom</dt><dd>${fmt(bottom)}</dd>
          <dt>Height</dt><dd>${fmt(top - bottom)} (${fmt((top / bottom - 1) * 100, 2)}%)</dd>
          <dt>Dates</dt><dd>${esc([d.a.t, d.b.t].sort().join(" → "))}</dd>
        </dl>`;
      }
      case "hline": {
        const close = bars.length ? bars[bars.length - 1].close : null;
        return `<div class="fields">${field("price", "Price", d.a.p)}</div>
          ${close ? `<dl class="kv"><dt>From the last close</dt><dd>${signed((d.a.p / close - 1) * 100, 2)}</dd></dl>` : ""}`;
      }
    }
    return "";
  }

  function renderCard() {
    const d = selected();
    if (!d || creating) { card.innerHTML = ""; return; }
    const t = DRAW_TOOLS[d.type];
    card.innerHTML = `<section class="card draw-card">
      <div class="head"><h2>${esc(t.name || t.label)}</h2>
        <button type="button" class="btn danger" data-act="delete" title="Delete (Del)">Delete</button></div>
      ${cardBody(d)}
    </section>`;
  }

  card.addEventListener("change", (e) => {
    const input = e.target.closest("input[data-f]");
    const d = selected();
    if (!input || !d) return;
    const raw = input.value.trim(), value = raw === "" ? null : Number(raw);
    if (value !== null && !Number.isFinite(value)) return renderCard();
    if (value === null && input.dataset.f !== "qty") return renderCard();
    pushUndo();
    switch (input.dataset.f) {
      case "entry": case "price": d.a.p = round2(value); break;
      case "stop": d.stop = round2(value); break;
      case "target": d.target = round2(value); break;
      case "qty": d.qty = value === null ? null : Math.max(0, Math.floor(value)); break;
    }
    changed();
  });

  card.addEventListener("click", (e) => {
    if (e.target.closest('[data-act="delete"]') && selectedId) remove(selectedId);
  });

  function refreshTheme() {
    colors = Object.fromEntries(["fg", "muted", "bg", "line", "level", "up", "down", "accent"].map((k) => [k, cssVar("--" + k)]));
    requestUpdate();
  }

  renderToolbar();
  refreshTheme();

  // --- What app.js calls ---

  return {
    setAccount(value) {
      if (value) account = value;
      renderCard();
    },
    setBars(newBars, timeframe, latestAtr) {
      bars = newBars;
      times = newBars.map((b) => b.time);
      tf = timeframe;
      atr = latestAtr;
      changed(false);
    },
    async setSymbol(newSymbol) {
      if (newSymbol === symbol) return;
      await flushSave();
      symbol = newSymbol;
      drawings = [];
      undoStack = [];
      selectedId = hoverId = null;
      creating = drag = null;
      changed(false);
      try {
        const response = await fetch(`/api/drawings/${encodeURIComponent(newSymbol)}`);
        const body = await response.json();
        if (!response.ok) throw new Error(body.detail || response.statusText);
        if (symbol === newSymbol) {
          drawings = body.drawings;
          changed(false);
        }
      } catch (error) {
        status(`Couldn't load drawings: ${error.message}`, true);
      }
    },
    refreshTheme,
  };
}
