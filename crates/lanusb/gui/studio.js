// LanUSB: «Stampa foto…» con impaginazione. Fototessere, più foto per foglio,
// provini, strisce, tessere e poster: i fogli si compongono su questo PC a
// 300 dpi e al server arrivano già pronti da stampare.
'use strict';

// Se il driver non dice i suoi formati (o il server è più vecchio).
const PAPERS_STD = () => [['', L('Quella impostata sulla stampante (10 × 15)', 'The one set on the printer (10 × 15)'), 101.6, 152.4], ['', L('Quella impostata sulla stampante (13 × 18)', 'The one set on the printer (13 × 18)'), 127, 177.8], ['', L('Quella impostata sulla stampante (15 × 20)', 'The one set on the printer (15 × 20)'), 152.4, 203.2], ['', L('Quella impostata sulla stampante (20 × 30)', 'The one set on the printer (20 × 30)'), 203.2, 304.8], ['', L('Quella impostata sulla stampante (A4)', 'The one set on the printer (A4)'), 210, 297]];
// Misure fisse in mm. `head`: altezza del viso chiesta (guida a video).
const ID_SIZES = [
  ['eu', () => L('Passaporto e carta d’identità 35 × 45', 'Passport and ID card 35 × 45'), 35, 45, [32, 36]],
  ['us', () => L('Visto USA 51 × 51 (2 × 2 pollici)', 'US passport and visa 51 × 51 (2 × 2 in)'), 50.8, 50.8, [25, 35]],
  ['ca', () => L('Canada 50 × 70', 'Canada 50 × 70'), 50, 70, [31, 36]],
  ['cn', () => L('Cina 33 × 48', 'China 33 × 48'), 33, 48, [28, 33]],
  ['small', () => L('Formato piccolo 25 × 35', 'Small size 25 × 35'), 25, 35, [20, 25]],
];
const LAYOUTS = () => [
  ['one', L('Una per foglio', 'One per sheet')], ['2', L('2 per foglio', '2 per sheet')], ['4', L('4 per foglio', '4 per sheet')], ['6', L('6 per foglio', '6 per sheet')], ['9', L('9 per foglio', '9 per sheet')],
  ['id', L('Fototessere', 'ID photos')], ['card', L('Tessere 85,6 × 54 mm', 'Cards 85.6 × 54 mm')], ['strip', L('Strisce 5 × 15 (cabina foto)', '2 × 6 in strips (photo booth)')], ['proof', L('Provini con i nomi dei file', 'Contact sheet with file names')], ['free', L('Misura a scelta (mm)', 'Custom size (mm)')], ['poster', L('Poster su più fogli', 'Poster over several sheets')],
  ['cal', L('Calendario, una foto al mese', 'Calendar, one photo a month')], ['collage', L('Collage di tutte le foto', 'Collage of all the photos')], ['pola', L('Istantanee con il bordo bianco', 'Instant photos with a white frame')],
];
// Istantanee (mm): cartoncino, foto, margine in alto.
const POLA = { big: [88, 107, 79, 79, 5], mini: [54, 86, 46, 62, 7] };
// Feste italiane: quelle fisse, Pasqua e lunedì dell'Angelo.
function holidays(y) {
  const a = y % 19, b = Math.floor(y / 100), c = y % 100, d = Math.floor(b / 4), e = b % 4, f = Math.floor((b + 8) / 25), g = Math.floor((b - f + 1) / 3), h = (19 * a + b - d - g + 15) % 30, i = Math.floor(c / 4), k = c % 4, l = (32 + 2 * e + 2 * i - h - k) % 7, m = Math.floor((a + 11 * h + 22 * l) / 451), n = h + l - 7 * m + 114;
  const easter = new Date(y, Math.floor(n / 31) - 1, (n % 31) + 1), monday = new Date(y, easter.getMonth(), easter.getDate() + 1), id = (x) => `${x.getMonth() + 1}-${x.getDate()}`;
  return new Set(['1-1', '1-6', '4-25', '5-1', '6-2', '8-15', '11-1', '12-8', '12-25', '12-26', ...(y >= 2026 ? ['10-4'] : []), id(easter), id(monday)]);
}
/** Righe di un collage: ognuna alta quanto serve per stare in larghezza, poi tutte strette o allungate un poco per riempire il foglio. */
function collageRows(list, W, H, g) {
  let best = null; const rs = list.map(ratio), sum = rs.reduce((a, b) => a + b, 0);
  for (let n = 1; n <= list.length; n++) {
    const rows = Array.from({ length: n }, () => []); let at = 0;
    rs.forEach((v, i) => { rows[Math.min(n - 1, Math.floor((at + v / 2) / (sum / n)))].push(i); at += v; });
    if (rows.some((x) => !x.length)) continue;
    const hs = rows.map((x) => (W - g * (x.length - 1)) / x.reduce((a, i) => a + rs[i], 0)), f = (H - g * (n - 1)) / hs.reduce((a, b) => a + b, 0), bad = Math.abs(Math.log(f));
    if (!best || bad < best.bad) best = { bad, rows, hs: hs.map((h) => h * f) };
  }
  return best;
}

// Righe e colonne per `n` riquadri con le proporzioni più vicine a 3:2.
function gridFor(n, W, H) {
  let best = [1, n, 0];
  for (let c = 1; c <= n; c++) {
    if (n % c) continue;
    const w = W / c, h = H / (n / c), r = Math.max(w, h) / Math.min(w, h);
    const score = 1 / (1 + Math.abs(r - 1.5));
    if (score > best[2]) best = [c, n / c, score];
  }
  return best;
}

// Riquadri di un foglio (mm). `o`: layout, paper {w,h}, gap, border, id, free…
// Restituisce { w, h, slots, marks, poster }.
function layoutSheet(o) {
  let { w: W, h: H } = o.paper;
  const fixed = (w, h, gap) => {
    // Il verso del foglio (o del riquadro) che ne fa stare di più.
    const count = (PW, PH) => [Math.floor((PW - 4 + gap) / (w + gap)), Math.floor((PH - 4 + gap) / (h + gap))];
    let [c, r] = count(W, H); const [c2, r2] = count(H, W);
    if (c2 * r2 > c * r) { [W, H] = [H, W]; [c, r] = [c2, r2]; }
    if (c < 1 || r < 1) return { w: W, h: H, slots: [], marks: true, small: true };
    const x0 = (W - c * w - (c - 1) * gap) / 2, y0 = (H - r * h - (r - 1) * gap) / 2; const slots = [];
    for (let j = 0; j < r; j++) for (let i = 0; i < c; i++) slots.push({ x: x0 + i * (w + gap), y: y0 + j * (h + gap), w, h });
    return { w: W, h: H, slots, marks: true };
  };
  const b = o.border || 0;
  switch (o.layout) {
    case 'one': return { w: W, h: H, slots: [{ x: b, y: b, w: W - 2 * b, h: H - 2 * b }], turnPage: true };
    case 'id': return fixed(o.id[2], o.id[3], Math.max(2, o.gap));
    case 'card': return fixed(85.6, 53.98, Math.max(2, o.gap));
    case 'free': return fixed(Math.max(10, o.fw), Math.max(10, o.fh), o.gap);
    case 'strip': {
      if (W > H) [W, H] = [H, W];
      const n = Math.max(1, Math.floor(W / 50 + 0.05)), w = W / n, m = 3, cap = 14, k = o.frames || 3; const h = (H - cap - m * (k + 1)) / k; const slots = [];
      for (let i = 0; i < n; i++) for (let j = 0; j < k; j++) slots.push({ x: i * w + m, y: m + j * (h + m), w: w - 2 * m, h, strip: i, frame: j });
      return { w: W, h: H, slots, strips: n, sw: w, cap };
    }
    case 'proof': {
      const c = W > H ? 5 : 4, m = 6, cap = 5; const w = (W - m * (c + 1)) / c, h = w * 0.75 + cap; const r = Math.max(1, Math.floor((H - m) / (h + m))); const slots = [];
      for (let j = 0; j < r; j++) for (let i = 0; i < c; i++) slots.push({ x: m + i * (w + m), y: m + j * (h + m), w, h: h - cap, cap, fit: true });
      return { w: W, h: H, slots };
    }
    case 'pola': {
      const [cw, ch, pw, ph, m] = POLA[o.pola] || POLA.big, S = fixed(cw, ch, 3);
      return { ...S, slots: S.slots.map((s) => ({ x: s.x + (cw - pw) / 2, y: s.y + m, w: pw, h: ph, card: s })) };
    }
    case 'cal': {
      // In piedi il mese sta sotto la foto, di traverso di fianco.
      const m = Math.max(b, 6), tall = H >= W, k = 0.56, pic = tall ? { x: b, y: b, w: W - 2 * b, h: H * k - b } : { x: b, y: b, w: W * k - b, h: H - 2 * b };
      return { w: W, h: H, slots: [pic], month: tall ? { x: m, y: H * k + 3, w: W - 2 * m, h: H * (1 - k) - m - 3 } : { x: W * k + 5, y: m, w: W * (1 - k) - m - 5, h: H - 2 * m } };
    }
    case 'poster': return { w: W, h: H, slots: [{ x: 0, y: 0, w: W, h: H }], poster: o.tiles || 2, turnPage: true };
    default: {
      const n = Number(o.layout); const [c, r] = gridFor(n, W, H); const g = o.gap; const w = (W - 2 * b - (c - 1) * g) / c, f = o.footer || 0, h = (H - 2 * b - f - (r - 1) * g) / r; const slots = [];
      for (let j = 0; j < r; j++) for (let i = 0; i < c; i++) slots.push({ x: b + i * (w + g), y: b + j * (h + g), w, h });
      return { w: W, h: H, slots, footer: f };
    }
  }
}

// Foto → fogli: ogni foglio è { w, h, items: [{ slot, photo, part }] }.
function paginate(o, photos) {
  const sheets = [];
  const list = photos.flatMap((p) => Array(Math.max(0, p.count)).fill(p));
  if (!list.length) return sheets;
  if (o.layout === 'strip') {
    const L0 = layoutSheet(o); const k = o.frames || 3;
    for (let i = 0; i < list.length; i += k) {
      const g = list.slice(i, i + k);
      sheets.push({ ...L0, items: L0.slots.filter((s) => g[s.frame % g.length]).map((s) => ({ slot: s, photo: g[s.frame % g.length] })) });
    }
    return sheets;
  }
  if (o.layout === 'poster' || o.layout === 'one') {
    for (const p of list) {
      const r = ratio(p); const land = r > 1; const paper = (o.paper.w > o.paper.h) === land || Math.abs(r - 1) < 0.01 ? o.paper : { w: o.paper.h, h: o.paper.w };
      const Lx = layoutSheet({ ...o, paper }); const n = Lx.poster || 1;
      for (let j = 0; j < n; j++) for (let i = 0; i < n; i++) sheets.push({ ...Lx, items: [{ slot: Lx.slots[0], photo: p, part: n > 1 ? [i, j, n] : null }] });
    }
    return sheets;
  }
  if (o.layout === 'cal') {
    const S1 = layoutSheet(o), [y, m] = (/^\d{4}-\d{2}$/.test(o.calFrom) ? o.calFrom : nextMonth()).split('-').map(Number);
    for (let i = 0; i < Math.max(1, Math.min(24, o.months || 12)); i++) sheets.push({ ...S1, at: new Date(y, m - 1 + i, 1), items: [{ slot: S1.slots[0], photo: list[i % list.length] }] });
    return sheets;
  }
  if (o.layout === 'collage') {
    const { w: W, h: H } = o.paper, b = o.border || 0, per = Math.max(2, o.per || 9);
    for (let i = 0; i < list.length; i += per) {
      const part = list.slice(i, i + per); let rest = null;
      // Il verso del foglio che ritaglia di meno.
      for (const [pw, ph] of [[W, H], [H, W]]) { const x = collageRows(part, pw - 2 * b, ph - 2 * b, o.gap); if (!rest || x.bad < rest.bad - 0.02) rest = { ...x, pw, ph }; }
      const items = []; let y = b;
      rest.rows.forEach((row, j) => {
        const h = rest.hs[j], all = rest.pw - 2 * b - o.gap * (row.length - 1), sum = row.reduce((a, q) => a + ratio(part[q]), 0); let x = b;
        for (const q of row) { const w = all * ratio(part[q]) / sum; items.push({ slot: { x, y, w, h }, photo: part[q] }); x += w + o.gap; }
        y += h + o.gap;
      });
      sheets.push({ w: rest.pw, h: rest.ph, slots: items.map((t) => t.slot), items });
    }
    return sheets;
  }
  const S0 = layoutSheet(o); const n = S0.slots.length;
  if (!n) return [{ ...S0, items: [] }];
  // Fototessere, tessere e misura fissa: una foto sola riempie il foglio.
  const full = ['id', 'card', 'free'].includes(o.layout) && o.repeat;
  const src = full ? photos.flatMap((p) => Array(Math.max(0, p.count) * n).fill(p)) : list;
  for (let i = 0; i < src.length; i += n) sheets.push({ ...S0, items: src.slice(i, i + n).map((photo, k) => ({ slot: S0.slots[k], photo })) });
  return sheets;
}

const nextMonth = () => { const t = new Date(); return new Date(t.getFullYear(), t.getMonth() + 1, 15).toISOString().slice(0, 7); };
/** La griglia di un mese nel riquadro `a` (mm). */
function drawMonth(g, a, at, k, ink = '#222') {
  const y = at.getFullYear(), m = at.getMonth(), loc = IT ? 'it-IT' : 'en-GB', days = new Date(y, m + 1, 0).getDate(), first = (at.getDay() + 6) % 7, rows = Math.ceil((first + days) / 7), red = '#c62828', fest = IT ? holidays(y) : new Set();
  const title = Math.min(a.h * 0.17, a.w * 0.105), cw = a.w / 7, top = a.y + title * 1.45, head = Math.min(a.h * 0.08, cw * 0.42), rh = (a.y + a.h - top - head) / rows, fs = Math.min(rh * 0.62, cw * 0.5), name = at.toLocaleDateString(loc, { month: 'long' });
  const put = (t, x, yy, px, col, w = 500, al = 'center') => { g.fillStyle = col; g.textAlign = al; g.textBaseline = 'middle'; g.font = `${w} ${px * k}px "Segoe UI", system-ui, sans-serif`; g.fillText(t, x * k, yy * k); };
  put(name[0].toUpperCase() + name.slice(1), a.x, a.y + title * 0.6, title, ink, 700, 'left'); put(String(y), a.x + a.w, a.y + title * 0.66, title * 0.7, ink, 400, 'right');
  for (let i = 0; i < 7; i++) put(new Date(2024, 0, 1 + i).toLocaleDateString(loc, { weekday: 'short' }).slice(0, 3), a.x + (i + 0.5) * cw, top + head / 2, Math.min(head * 0.62, cw * 0.3), i === 6 ? red : '#777', 600);
  for (let d = 1; d <= days; d++) { const c = (first + d - 1) % 7, r = Math.floor((first + d - 1) / 7); put(String(d), a.x + (c + 0.5) * cw, top + head + (r + 0.5) * rh, fs, c === 6 || fest.has(`${m + 1}-${d}`) ? red : ink, c === 6 || fest.has(`${m + 1}-${d}`) ? 700 : 500); }
}

const ratio = (p) => (p.rot % 180 ? p.h / p.w : p.w / p.h);

// Disegna un foglio: `k` pixel per mm; `img(p)` dà l'immagine da usare.
function drawSheet(g, sheet, o, k, img, { guides = false, sel = null } = {}) {
  g.save(); g.fillStyle = o.bg || '#fff'; g.fillRect(0, 0, sheet.w * k, sheet.h * k);
  g.imageSmoothingQuality = 'high';
  for (const { slot: s, photo: p, part } of sheet.items) {
    const im = img(p); if (!im) continue;
    if (s.card) { const c = s.card; g.fillStyle = '#fff'; g.fillRect(c.x * k, c.y * k, c.w * k, c.h * k); if (o.cut) { g.strokeStyle = '#c4c4c4'; g.lineWidth = Math.max(1, .15 * k); g.strokeRect(c.x * k, c.y * k, c.w * k, c.h * k); } }
    // Nei riquadri piccoli la foto si gira da sola per riempire meglio.
    const turn = o.turn && !['one', 'id', 'poster', 'strip', 'proof', 'cal', 'collage', 'pola'].includes(o.layout) && (ratio(p) > 1) !== (s.w > s.h) && Math.abs(ratio(p) - 1) > 0.05 ? 90 : 0;
    const rot = (p.rot + turn) % 360; const side = rot % 180 !== 0;
    const pw = side ? im.height : im.width, ph = side ? im.width : im.height;
    const fit = s.fit || (o.fit === 'fit' && !['collage', 'pola'].includes(o.layout));
    const n = part ? part[2] : 1; const W = s.w * n, H = s.h * n;
    let z = (fit ? Math.min(W / pw, H / ph) : Math.max(W / pw, H / ph)) * (fit ? 1 : p.zoom);
    const ox = Math.max(0, (pw * z - W) / 2), oy = Math.max(0, (ph * z - H) / 2);
    g.save();
    g.beginPath(); g.rect(s.x * k, s.y * k, s.w * k, s.h * k); g.clip();
    const cx = s.x + (part ? W / 2 - part[0] * s.w : s.w / 2) + ox * p.dx, cy = s.y + (part ? H / 2 - part[1] * s.h : s.h / 2) + oy * p.dy;
    g.translate(cx * k, cy * k); g.rotate(rot * Math.PI / 180);
    g.filter = `${o.auto ? `url(#${levelsFilter(p)}) ` : ''}brightness(${o.bri}%) contrast(${o.con}%) saturate(${o.bw ? 0 : o.sat}%)`;
    g.drawImage(im, -im.width * z * k / 2, -im.height * z * k / 2, im.width * z * k, im.height * z * k);
    g.restore();
    g.filter = 'none';
    if (o.logo && !part && !['id', 'proof', 'poster'].includes(o.layout)) {
      const L0 = o.logo, w = Math.min(s.w, s.h) * o.logoSize / 100, h = w * L0.height / L0.width, m = Math.min(s.w, s.h) * 0.04, at = o.logoAt;
      const x = at === 'c' ? s.x + (s.w - w) / 2 : at[1] === 'r' ? s.x + s.w - w - m : s.x + m, y = at === 'c' ? s.y + (s.h - h) / 2 : at[0] === 'b' ? s.y + s.h - h - m : s.y + m;
      g.globalAlpha = at === 'c' ? 0.28 : 0.92; g.drawImage(L0, x * k, y * k, w * k, h * k); g.globalAlpha = 1;
    }
    if (s.cap) { g.fillStyle = '#222'; g.font = `${2.7 * k}px system-ui, sans-serif`; g.textAlign = 'center'; g.textBaseline = 'top'; g.fillText(p.name.slice(0, 34), (s.x + s.w / 2) * k, (s.y + s.h + 1) * k, s.w * k); }
    if (s.card) {
      const t = o.names ? p.name.replace(/\.[^.]+$/, '') : o.caption, c = s.card, free = c.y + c.h - s.y - s.h;
      if (t) { const font = (z) => `${z * k}px "Segoe Print", "Bradley Hand", "Noteworthy", "Comic Sans MS", cursive, sans-serif`; g.fillStyle = '#2b2b2b'; g.textAlign = 'center'; g.textBaseline = 'middle'; const z = Math.min(8, free * 0.42); g.font = font(z); g.font = font(z * Math.min(1, s.w * k / Math.max(1, g.measureText(t).width))); g.fillText(t, (s.x + s.w / 2) * k, (s.y + s.h + free / 2) * k); }
    }
    if (guides && o.layout === 'id') {
      // Guida del viso: ovale con l'altezza giusta. Non si stampa.
      const [a, b] = o.id[4], f = (a + b) / 2; g.strokeStyle = 'rgba(0,95,184,.85)'; g.lineWidth = Math.max(1, .3 * k); g.setLineDash([1.4 * k, 1 * k]);
      g.beginPath(); g.ellipse((s.x + s.w / 2) * k, (s.y + s.h * .09 + f / 2) * k, f * .36 * k, f / 2 * k, 0, 0, 7); g.stroke(); g.setLineDash([]);
    }
    if (guides && sel === p) { g.strokeStyle = '#ff9500'; g.lineWidth = Math.max(2, .5 * k); g.strokeRect(s.x * k + 1, s.y * k + 1, s.w * k - 2, s.h * k - 2); }
  }
  if (sheet.month && sheet.at) drawMonth(g, sheet.month, sheet.at, k, o.ink);
  if (sheet.strips) {
    g.fillStyle = o.ink || '#333'; g.textAlign = 'center'; g.textBaseline = 'middle';
    // Una o due righe, rimpicciolite se non ci stanno.
    const lines = (o.caption || '').split('\n').slice(0, 2), room = (sheet.sw - 6) * k;
    lines.forEach((t, j) => {
      const mm = lines.length > 1 ? [5, 3.4][j] : 4.6; const font = (z) => `600 ${z * k}px "Segoe UI", system-ui, sans-serif`;
      g.font = font(mm); g.font = font(mm * Math.min(1, room / Math.max(1, g.measureText(t).width)));
      for (let i = 0; i < sheet.strips; i++) g.fillText(t, (i + .5) * sheet.sw * k, (sheet.h - sheet.cap / 2 + (lines.length > 1 ? [-2.6, 2.8][j] : 0) - (lines.length > 1 ? 0.6 : 0)) * k);
    });
  } else if (o.caption && sheet.footer) {
    const font = (z) => `600 ${z * k}px "Segoe UI", system-ui, sans-serif`; g.fillStyle = o.ink || '#333'; g.textAlign = 'center'; g.textBaseline = 'middle';
    g.font = font(6); g.font = font(6 * Math.min(1, (sheet.w - 12) * k / Math.max(1, g.measureText(o.caption).width))); g.fillText(o.caption, sheet.w / 2 * k, (sheet.h - (o.border || 0) / 2 - sheet.footer / 2) * k);
  } else if (o.caption && o.layout === 'one') {
    g.font = `600 ${4.2 * k}px "Segoe UI", system-ui, sans-serif`; g.textAlign = 'right'; g.textBaseline = 'bottom'; g.lineWidth = .7 * k; g.strokeStyle = 'rgba(0,0,0,.55)'; g.fillStyle = '#fff'; g.lineJoin = 'round';
    const b = (o.border || 0) + 4; g.strokeText(o.caption, (sheet.w - b) * k, (sheet.h - b) * k); g.fillText(o.caption, (sheet.w - b) * k, (sheet.h - b) * k);
  }
  if (o.cut && (sheet.marks || sheet.strips || sheet.poster)) {
    g.strokeStyle = '#777'; g.lineWidth = Math.max(1, .12 * k); const line = (a, b, c, d) => { g.beginPath(); g.moveTo(a * k, b * k); g.lineTo(c * k, d * k); g.stroke(); };
    if (sheet.strips) for (let i = 1; i < sheet.strips; i++) line(i * sheet.sw, 0, i * sheet.sw, sheet.h);
    else if (sheet.marks && o.layout !== 'pola') for (const { slot: s } of sheet.items) for (const [x, y, a, b] of [[s.x, s.y, -1, -1], [s.x + s.w, s.y, 1, -1], [s.x, s.y + s.h, -1, 1], [s.x + s.w, s.y + s.h, 1, 1]]) { line(x + a * .4, y, x + a * 2, y); line(x, y + b * .4, x, y + b * 2); }
  }
  g.restore();
}

// Correzione delle misure: le stampanti senza bordi ingrandiscono un poco.
function scaled(sheet, pct) {
  const f = 100 / pct; if (Math.abs(f - 1) < 1e-4) return sheet;
  const t = (s) => ({ ...s, x: sheet.w / 2 + (s.x - sheet.w / 2) * f, y: sheet.h / 2 + (s.y - sheet.h / 2) * f, w: s.w * f, h: s.h * f, ...(s.card ? { card: t(s.card) } : {}) });
  return { ...sheet, items: sheet.items.map((i) => ({ ...i, slot: t(i.slot) })) };
}

// «Migliora»: toglie la velatura e le dominanti leggere (livelli per canale
// presi dalla foto stessa) e schiarisce le foto buie. Mai di più di tanto.
function autoLevels(p) {
  if (p.auto) return p.auto;
  const n = 160, c = document.createElement('canvas'); const k = Math.min(1, n / Math.max(p.small.width, p.small.height));
  c.width = Math.max(1, Math.round(p.small.width * k)); c.height = Math.max(1, Math.round(p.small.height * k));
  const g = c.getContext('2d', { willReadFrequently: true }); g.drawImage(p.small, 0, 0, c.width, c.height);
  const px = g.getImageData(0, 0, c.width, c.height).data, h = [0, 1, 2, 3].map(() => new Uint32Array(256)); let count = 0;
  for (let i = 0; i < px.length; i += 4) { if (px[i + 3] < 128) continue; count++; for (let j = 0; j < 3; j++) h[j][px[i + j]]++; h[3][Math.round(px[i] * 0.3 + px[i + 1] * 0.59 + px[i + 2] * 0.11)]++; }
  const at = (l, f) => { let s = 0; for (let v = 0; v < 256; v++) { s += l[v]; if (s >= count * f) return v / 255; } return 1; };
  const lo = at(h[3], 0.004), hi = at(h[3], 0.996), mid = at(h[3], 0.5);
  // Più dal canale che dall'insieme: toglie la dominante, ma un tramonto
  // resta un tramonto.
  p.auto = [0, 1, 2].map((j) => {
    const a = Math.min(0.2, at(h[j], 0.004) * 0.75 + lo * 0.25), b = Math.max(0.72, at(h[j], 0.996) * 0.75 + hi * 0.25), f = 1 / Math.max(0.55, b - a);
    return [f, -a * f];
  });
  const m = Math.max(0.02, Math.min(0.98, (mid - lo) / Math.max(0.1, hi - lo)));
  p.auto.gamma = Math.max(0.72, Math.min(1.12, Math.log(0.44) / Math.log(m))) * 0.6 + 0.4;
  return p.auto;
}
/** Il filtro SVG della correzione di una foto, creato una volta. */
function levelsFilter(p) {
  if (p.fid && document.getElementById(p.fid)) return p.fid;
  let host = document.getElementById('st-filters');
  if (!host) { document.body.insertAdjacentHTML('beforeend', '<svg id="st-filters" width="0" height="0" style="position:absolute" aria-hidden="true"></svg>'); host = document.getElementById('st-filters'); }
  const a = autoLevels(p); p.fid = 'lv' + (levelsFilter.n = (levelsFilter.n || 0) + 1);
  const ch = (t) => ['R', 'G', 'B'].map((c, i) => `<feFunc${c} ${t(a[i])}/>`).join('');
  host.insertAdjacentHTML('beforeend', `<filter id="${p.fid}" color-interpolation-filters="sRGB" x="0" y="0" width="1" height="1"><feComponentTransfer>${ch((l) => `type="linear" slope="${l[0].toFixed(4)}" intercept="${l[1].toFixed(4)}"`)}</feComponentTransfer><feComponentTransfer>${ch(() => `type="gamma" amplitude="1" exponent="${a.gamma.toFixed(4)}" offset="0"`)}</feComponentTransfer></filter>`);
  return p.fid;
}

// Il righello del foglio di prova: la decina di millimetri che ci sta.
const rulerFor = (mm) => Math.max(10, Math.floor((mm - 2 * Math.max(8, mm * 0.06) - 8) / 10) * 10);

/** Foglio di prova della misura della carta: colori, grigi, nitidezza, righelli e bordi. */
async function testSheet(name, paper) {
  const w = paper.w, h = paper.h, k = Math.min(300 / 25.4, Math.sqrt(60e6 / (w * h))), c = canvasOf(Math.round(w * k), Math.round(h * k)), g = c.getContext('2d'), small = Math.min(w, h);
  g.fillStyle = '#fff'; g.fillRect(0, 0, c.width, c.height); g.scale(c.width / w, c.height / h);
  const fs = Math.max(1.7, Math.min(5, small * 0.026)), text = (t, x, y, px = fs, al = 'left', bold = false, col = '#000') => { g.fillStyle = col; g.textAlign = al; g.font = `${bold ? 700 : 400} ${px}px system-ui, "Segoe UI", sans-serif`; g.fillText(t, x, y); };
  const box = (col, x, y, a, b) => { g.fillStyle = col; g.fillRect(x, y, a, b); };
  // Bordi: il primo numero che si legge intero dice quanti millimetri sono stati tagliati.
  g.lineWidth = 0.15; g.strokeStyle = '#000';
  for (let i = 1; i <= 5; i++) { g.strokeStyle = i === 5 ? '#000' : '#888'; g.strokeRect(i, i, w - 2 * i, h - 2 * i); }
  for (let i = 1; i <= 5; i++) { const f = Math.min(1.7, fs), a = w / 2 + (i - 3) * 4, b = h / 2 + (i - 3) * 4; box('#fff', a - 0.8, i - 0.75, 1.6, 1.5); text(i, a, i + 0.55, f, 'center'); box('#fff', a - 0.8, h - i - 0.75, 1.6, 1.5); text(i, a, h - i + 0.55, f, 'center'); box('#fff', i - 0.6, b - 0.9, 1.2, 1.8); text(i, i, b + 0.6, f, 'center'); box('#fff', w - i - 0.6, b - 0.9, 1.2, 1.8); text(i, w - i, b + 0.6, f, 'center'); }
  const mx = Math.max(8, w * 0.06), my = Math.max(8, h * 0.06), W = w - 2 * mx - 8, H = h - 2 * my; let y = my;
  const part = (f, draw) => { const a = H * f; draw(y, a * 0.86); y += a; };
  part(0.09, (t) => { text(`LanUSB · ${name}`, mx, t + fs * 1.1, fs * 1.25, 'left', true); text(`${paper.name || ''} ${num(w, 1)} × ${num(h, 1)} mm · ${new Date().toLocaleString()}`.trim(), mx, t + fs * 2.6, fs * 0.85); });
  part(0.25, (t, a) => { const cs = ['#00ffff', '#ff00ff', '#ffff00', '#ff0000', '#00ff00', '#0000ff', '#000000'], b = a / cs.length; cs.forEach((x, i) => { const l = g.createLinearGradient(mx, 0, mx + W * 0.86, 0); l.addColorStop(0, '#fff'); l.addColorStop(1, x); g.fillStyle = l; g.fillRect(mx, t + i * b, W * 0.86, b * 0.96); box(x, mx + W * 0.87, t + i * b, W * 0.13, b * 0.96); }); });
  part(0.11, (t, a) => { for (let i = 0; i <= 20; i++) { const v = Math.round(255 - i * 12.75); box(`rgb(${v},${v},${v})`, mx + i * W / 21, t, W / 21 + 0.02, a * 0.72); if (i % 5 === 0) text(`${i * 5}%`, mx + (i + 0.5) * W / 21, t + a, fs * 0.75, 'center'); } });
  part(0.1, (t, a) => { const b = W / 12; for (let i = 0; i < 6; i++) { const v = 255 - i * 3, n = i * 6; box(`rgb(${v},${v},${v})`, mx + i * b, t, b, a * 0.72); box(`rgb(${n},${n},${n})`, mx + (6 + i) * b, t, b, a * 0.72); } g.strokeStyle = '#999'; g.strokeRect(mx, t, W / 2, a * 0.72); text(L('chiari', 'lights'), mx, t + a, fs * 0.75); text(L('scuri', 'darks'), mx + W / 2, t + a, fs * 0.75); });
  part(0.1, (t, a) => { ['#fbe3d3', '#f1c7a9', '#dba27c', '#b97a55', '#8a5434', '#4f2f1f', '#7fa7d1', '#4f7a3a'].forEach((x, i) => box(x, mx + i * W / 8, t, W / 8 - 0.4, a)); });
  part(0.12, (t, a) => { const l = g.createLinearGradient(mx, t, mx, t + a); l.addColorStop(0, '#2f6fb5'); l.addColorStop(1, '#eaf3fb'); g.fillStyle = l; g.fillRect(mx, t, W / 2 - 1, a); const q = g.createRadialGradient(mx + W * 0.75, t + a / 2, 0, mx + W * 0.75, t + a / 2, W / 4); q.addColorStop(0, '#b5b5b5'); q.addColorStop(1, '#4a4a4a'); g.fillStyle = q; g.fillRect(mx + W / 2 + 1, t, W / 2 - 1, a); });
  part(0.13, (t, a) => { const one = 1 / k, b = W / 8; g.fillStyle = '#000'; [1, 2, 3].forEach((n, j) => { const at = Math.round((mx + j * b) * k) / k, up = Math.round(t * k) / k; for (let x = 0; x < b * 0.42; x += 2 * n * one) g.fillRect(at + x, up, n * one, a); for (let v = 0; v < a; v += 2 * n * one) g.fillRect(at + b * 0.47, up + v, b * 0.42, n * one); }); let v = t; for (const pt of [4, 5, 6, 8]) { const m = pt * 0.3528; v += m * 1.25; if (v > t + a) break; text(`${pt} pt  ${L('Pranzo d’acqua fa volti sghembi', 'The quick brown fox jumps')} 0123`, mx + W * 0.4, v, m); } });
  // Righelli: di fianco si legge quanto devono misurare.
  const rule = (len, x0, y0, up) => { g.fillStyle = '#000'; for (let i = 0; i <= len; i++) { const l = i % 10 === 0 ? 3 : i % 5 === 0 ? 2.2 : 1.4; if (up) g.fillRect(x0 - l, y0 + i - 0.06, l, 0.12); else g.fillRect(x0 + i - 0.06, y0, 0.12, l); } if (up) g.fillRect(x0 - 0.12, y0 - 0.06, 0.12, len + 0.12); else g.fillRect(x0 - 0.06, y0, len + 0.12, 0.12); };
  const lh = rulerFor(w), lv = rulerFor(h); rule(lh, mx, y + 0.5, false); text(L(`↔ deve misurare ${lh} mm`, `↔ must measure ${lh} mm`), mx, y + 4.2 + fs, fs, 'left', true);
  rule(lv, w - mx, my, true); g.save(); g.translate(w - mx - 4, my + lv / 2); g.rotate(-Math.PI / 2); text(`${lv} mm`, 0, 0, fs, 'center', true); g.restore();
  return new File([await blobOf(c, 'image/png')], L('Foglio di prova.png', 'Test sheet.png'), { type: 'image/png' });
}

const LOGO_AT = () => [['br', L('In basso a destra', 'Bottom right')], ['bl', L('In basso a sinistra', 'Bottom left')], ['tr', L('In alto a destra', 'Top right')], ['tl', L('In alto a sinistra', 'Top left')], ['c', L('Al centro, leggero', 'Centre, faint')]];
const jsonOf = (k, def) => { try { return JSON.parse(localStorage.getItem(k)) || def; } catch (_) { return def; } };

/** `o.preset`: nome del formato salvato da usare, se c'è. `file.copies`: quante. */
async function printStudio(d, files = [], { preset = '' } = {}) {
  const feats = await features();
  const capsWait = feats.includes('print-caps') ? srv(`/devices/${enc(d.key)}/print-caps?client=${enc(S.me.name)}`).catch(() => null) : Promise.resolve(null);
  const memKey = `lanusb-print:${d.key}`;
  let mem = {}; try { mem = JSON.parse(localStorage.getItem(memKey) || '{}'); } catch (e) { mem = {}; }
  const o = { layout: 'one', fit: 'fill', gap: 2, border: 0, fw: 90, fh: 130, frames: 3, tiles: 2, bri: 100, con: 100, sat: 100, bw: false, cut: true, turn: true, repeat: true, caption: '', scale: 100, dpi: 300, auto: false, logoAt: 'br', logoSize: 22, months: 12, per: 9, pola: 'big', names: false, ...mem, calFrom: nextMonth() };
  o.logo = null;
  o.id = ID_SIZES.find((x) => x[0] === mem.idName) || ID_SIZES[0]; Object.assign(o, { bri: 100, con: 100, sat: 100, bw: false, caption: '' });
  let papers = PAPERS_STD().map(([name, label, w, h]) => ({ name, label, w, h }));
  o.paper = papers[0];
  const photos = []; const direct = []; let page = 0; let sel = null; let sheets = []; let sending = false;
  const sld = (n, t) => `<label>${t} <span class="meta" data-sv="${n}">${o[n]}%</span><input type="range" name="${n}" min="50" max="150" value="${o[n]}"></label>`;
  const done = dialog(`<h3>${L('Stampa foto', 'Print photos')} · ${esc(d.name)}</h3>
    <div class="studio">
      <div class="st-left">
        <label class="drop" id="st-drop"><b>${L('Trascina qui le foto', 'Drop the photos here')}</b><span class="meta">${L('oppure clic per sceglierle, o incolla con Ctrl+V (JPEG, PNG, WebP; anche tante insieme)', 'or click to choose them, or paste with Ctrl+V (JPEG, PNG, WebP; many at once too)')}</span><input type="file" id="st-files" accept="image/*" multiple></label>
        <div class="st-photos" id="st-photos"></div>
        <div class="st-pre" id="st-pre"></div>
        <label class="field">${L('Impaginazione', 'Layout')} <select name="layout">${LAYOUTS().map(([v, l]) => `<option value="${v}">${esc(l)}</option>`).join('')}</select></label>
        <label class="field">${L('Carta', 'Paper')} <select name="paper"></select></label>
        <div id="st-opts" class="fields"></div>
        <label class="field">${L('Qualità', 'Quality')} <select name="dpi"><option value="300">${L('Alta, 300 punti per pollice', 'High, 300 dots per inch')}</option><option value="600">${L('Massima, 600: testi, disegni, stampe piccole', 'Maximum, 600: texts, drawings, small prints')}</option></select></label>
        <details class="more"><summary>${L('Colori', 'Colours')}</summary><label class="chk"><input type="checkbox" name="auto" ${o.auto ? 'checked' : ''}> ${L('Migliora ogni foto da sola (luce, contrasto, dominanti)', 'Improve each photo automatically (light, contrast, colour casts)')}</label><div class="cam-set">${sld('bri', L('Luminosità', 'Brightness'))}${sld('con', L('Contrasto', 'Contrast'))}${sld('sat', L('Saturazione', 'Saturation'))}<label class="chk"><input type="checkbox" name="bw"> ${L('Bianco e nero', 'Black and white')}</label></div><p class="meta">${L('Il profilo colore di ogni foto (Adobe RGB, Display P3…) viene letto e i fogli partono in sRGB: il resto lo fa il driver della stampante.', 'The colour profile of each photo (Adobe RGB, Display P3…) is honoured and the sheets are sent in sRGB: the printer driver does the rest.')}</p></details>
        <details class="more"><summary>${L('Logo o firma', 'Logo or signature')}</summary><div class="st-logo"><label class="btn">${L('Scegli immagine…', 'Choose a picture…')}<input type="file" id="st-logo" accept="image/png,image/webp,image/jpeg,image/svg+xml" hidden></label><button class="btn x" type="button" id="st-logo-x" hidden>${L('Togli', 'Remove')}</button>
          <label class="field">${L('Dove', 'Where')} <select name="logoAt">${LOGO_AT().map(([v, t]) => `<option value="${v}" ${v === o.logoAt ? 'selected' : ''}>${t}</option>`).join('')}</select></label><label>${L('Grandezza', 'Size')} <span class="meta" data-sv="logoSize">${o.logoSize}%</span><input type="range" name="logoSize" min="8" max="60" value="${o.logoSize}"></label></div>
          <p class="meta">${L('Meglio un PNG con lo sfondo trasparente. Resta salvato su questo PC per le prossime stampe.', 'Best a PNG with a transparent background. It stays saved on this PC for the next prints.')}</p></details>
        <details class="more"><summary>${L('Prova e misure della stampante', 'Printer test and sizes')}</summary><p class="meta">${L('Un foglio con colori, grigi, righelli e bordi numerati, sulla carta scelta qui sopra: si vede subito se una testina è sporca, se i colori virano e quanto viene tagliato.', 'A sheet with colours, greys, rulers and numbered edges, on the paper chosen above: it shows at once a dirty head, shifted colours and how much is cut off.')}</p><button class="btn" type="button" id="st-test">${L('Prepara il foglio di prova', 'Prepare the test sheet')}</button>
          <label class="field">${L('Il righello orizzontale misura davvero (mm)', 'The horizontal ruler really measures (mm)')} <input type="number" id="st-ruler" min="5" max="2000" step="0.1"></label><p class="meta" id="st-ruler-msg"></p></details>
      </div>
      <div class="st-right">
        <div class="st-paper"><canvas id="st-view" aria-label="${L('Anteprima del foglio', 'Sheet preview')}"></canvas><p class="st-empty meta" id="st-empty">${L('Qui vedi il foglio come esce dalla stampante', 'Here you see the sheet as it comes out of the printer')}</p></div>
        <div class="st-nav"><button class="btn" type="button" id="st-prev" aria-label="${L('Foglio prima', 'Previous sheet')}">‹</button><span id="st-page" class="meta"></span><button class="btn" type="button" id="st-next" aria-label="${L('Foglio dopo', 'Next sheet')}">›</button></div>
        <p class="meta" id="st-tip">${L('Trascina la foto nel riquadro per spostarla, rotellina per ingrandirla.', 'Drag the photo inside its frame to move it, use the wheel to zoom it.')}</p>
      </div>
    </div>
    <p class="meta" id="st-msg" role="status"></p>
    <div class="dlg-actions"><label class="meta">${L('Copie di ogni foglio', 'Copies of each sheet')} <input type="number" name="copies" min="1" max="99" value="1" style="width:64px"></label><span class="grow"></span><button class="btn" value="" formnovalidate>${L('Annulla', 'Cancel')}</button><button class="btn" type="button" id="st-save">${L('Salva i fogli', 'Save the sheets')}</button><button class="btn p" type="button" id="st-go" disabled>${L('Stampa', 'Print')}</button></div>`, { wide: true, cls: 'dlg-studio' });
  const form = $('#dlg-form'); const view = $('#st-view'); const el = form.elements;
  const msg = (t) => { if ($('#st-msg')) $('#st-msg').textContent = t; };
  const remember = () => localStorage.setItem(memKey, JSON.stringify({ dpi: o.dpi, auto: o.auto, logoAt: o.logoAt, logoSize: o.logoSize, layout: o.layout, fit: o.fit, gap: o.gap, border: o.border, fw: o.fw, fh: o.fh, frames: o.frames, tiles: o.tiles, cut: o.cut, turn: o.turn, repeat: o.repeat, scale: o.scale, months: o.months, per: o.per, pola: o.pola, names: o.names, idName: o.id[0], paperName: o.paper.name || o.paper.label }));
  const fillPapers = (def) => {
    el.paper.innerHTML = papers.map((p, i) => `<option value="${i}">${esc(p.label)}</option>`).join('');
    const want = mem.paperName || def;
    let i = papers.findIndex((p) => (p.name || p.label) === want); if (i < 0) i = papers.findIndex((p) => p.name === def); if (i < 0) i = 0;
    el.paper.value = i; o.paper = papers[i];
  };
  fillPapers();
  el.layout.value = o.layout;
  el.dpi.value = String(o.dpi);
  el.dpi.onchange = () => { o.dpi = +el.dpi.value; };
  capsWait.then((c) => {
    if (!c || !c.known || !c.papers.length || !document.contains(view)) return;
    papers = c.papers.map((p) => ({ name: p.name, w: p.w_mm, h: p.h_mm, label: `${p.name} · ${(p.w_mm / 10).toFixed(1).replace('.', IT ? ',' : '.')} × ${(p.h_mm / 10).toFixed(1).replace('.', IT ? ',' : '.')} cm${p.name === c.default ? L(' (impostata adesso)', ' (set now)') : ''}` }));
    fillPapers(c.default); options(); draw();
  });

  function options() {
    const num = (n, t, min, max, step = 1) => `<label class="field">${t} <input type="number" data-o="${n}" min="${min}" max="${max}" step="${step}" value="${o[n]}"></label>`;
    const chk = (n, t) => `<label class="chk"><input type="checkbox" data-o="${n}" ${o[n] ? 'checked' : ''}> ${t}</label>`;
    const fit = `<label class="field">${L('Nel riquadro', 'In the frame')} <select data-o="fit"><option value="fill" ${o.fit === 'fill' ? 'selected' : ''}>${L('Riempi (ritaglia i bordi)', 'Fill (crops the edges)')}</option><option value="fit" ${o.fit === 'fit' ? 'selected' : ''}>${L('Intera (bordi bianchi)', 'Whole (white borders)')}</option></select></label>`;
    const l = o.layout; let h = '';
    if (l === 'id') h += `<label class="field">${L('Documento', 'Document')} <select data-o="id">${ID_SIZES.map((x) => `<option value="${x[0]}" ${x === o.id ? 'selected' : ''}>${esc(x[1]())}</option>`).join('')}</select></label>`;
    if (l === 'free') h += num('fw', L('Larghezza mm', 'Width mm'), 10, 600, 0.5) + num('fh', L('Altezza mm', 'Height mm'), 10, 900, 0.5);
    if (l === 'strip') h += num('frames', L('Foto per striscia', 'Photos per strip'), 2, 6);
    if (l === 'poster') h += num('tiles', L('Fogli per lato', 'Sheets per side'), 2, 6);
    if (l === 'cal') h += `<label class="field">${L('Dal mese', 'From month')} <input type="month" data-o="calFrom" min="2000-01" max="2100-12" value="${o.calFrom}"></label>` + num('months', L('Quanti mesi', 'How many months'), 1, 24);
    if (l === 'collage') h += num('per', L('Foto per foglio, al massimo', 'Photos per sheet, at most'), 2, 40);
    if (l === 'pola') h += `<label class="field">${L('Formato', 'Size')} <select data-o="pola"><option value="big" ${o.pola === 'big' ? 'selected' : ''}>${L('Grande 88 × 107 mm', 'Large 88 × 107 mm')}</option><option value="mini" ${o.pola === 'mini' ? 'selected' : ''}>${L('Piccolo 54 × 86 mm', 'Small 54 × 86 mm')}</option></select></label>`;
    if (!['id', 'proof', 'poster', 'collage', 'pola'].includes(l)) h += fit;
    if (['one', '2', '4', '6', '9', 'cal', 'collage'].includes(l)) h += num('border', L('Bordo bianco mm', 'White border mm'), 0, 40);
    if (['2', '4', '6', '9', 'free', 'card', 'collage'].includes(l)) h += num('gap', L('Spazio tra le foto mm', 'Space between photos mm'), 0, 20);
    if (['one', 'strip', 'pola'].includes(l)) h += `<label class="field">${L('Scritta', 'Caption')} <input type="text" data-o="caption" maxlength="60" value="${esc(o.caption)}" placeholder="${L('es. data o nome', 'e.g. date or name')}"></label>`;
    if (['id', 'card', 'free'].includes(l)) h += chk('repeat', L('Riempi il foglio con la stessa foto', 'Fill the sheet with the same photo'));
    if (['2', '4', '6', '9', 'free', 'card'].includes(l)) h += chk('turn', L('Gira le foto per riempire meglio', 'Turn the photos to fill better'));
    if (l === 'pola') h += chk('names', L('Scrivi il nome del file invece della scritta', 'Write the file name instead of the caption')) + chk('cut', L('Contorno da ritagliare', 'Outline to cut along'));
    if (['id', 'card', 'free', 'strip'].includes(l)) h += chk('cut', L('Segni di taglio', 'Cut marks'));
    if (['id', 'card', 'free', 'pola'].includes(l)) h += `<label class="field" title="${L('Stampa, misura una foto con il righello: se esce più grande o più piccola scrivi qui la percentuale (es. 102)', 'Print, measure a photo with a ruler: if it comes out larger or smaller write the percentage here (e.g. 102)')}">${L('La stampante ingrandisce del %', 'The printer enlarges to %')} <input type="number" data-o="scale" min="90" max="110" step="0.1" value="${o.scale}"></label>`;
    $('#st-opts').innerHTML = h;
    $('#st-opts').querySelectorAll('[data-o]').forEach((i) => {
      i.oninput = () => {
        const n = i.dataset.o;
        if (n === 'id') o.id = ID_SIZES.find((x) => x[0] === i.value);
        else if (i.type === 'checkbox') o[n] = i.checked;
        else if (i.type === 'number') { const v = parseFloat(i.value); if (!(v >= +i.min && v <= +i.max)) return; o[n] = v; } else o[n] = i.value;
        draw();
      };
    });
  }

  let kpx = 1;
  function draw() {
    if (!document.contains(view)) return;
    sheets = paginate(o, photos).map((s) => scaled(s, ['id', 'card', 'free', 'pola'].includes(o.layout) ? o.scale : 100));
    page = Math.max(0, Math.min(page, sheets.length - 1));
    const s = sheets[page];
    $('#st-empty').hidden = !!s; view.hidden = !s;
    const n = sheets.length + direct.length;
    $('#st-go').disabled = !n || sending || (s && !s.items.length);
    $('#st-page').textContent = s ? L(`Foglio ${page + 1} di ${sheets.length}`, `Sheet ${page + 1} of ${sheets.length}`) + (s.items.length > 1 ? L(` · ${s.items.length} foto`, ` · ${s.items.length} photos`) : '') : '';
    $('#st-prev').disabled = page <= 0; $('#st-next').disabled = page >= sheets.length - 1;
    if (!s) return;
    if (!s.items.length) msg(L('La misura scelta non ci sta su questa carta.', 'The chosen size does not fit on this paper.')); else if (!sending) msg('');
    const box = view.parentElement; const dpr = Math.min(2, devicePixelRatio || 1);
    const fit = Math.min((box.clientWidth - 24) / s.w, 430 / s.h);
    view.style.width = s.w * fit + 'px'; view.style.height = s.h * fit + 'px';
    view.width = Math.round(s.w * fit * dpr); view.height = Math.round(s.h * fit * dpr);
    kpx = fit; drawSheet(view.getContext('2d'), s, o, fit * dpr, (p) => p.small, { guides: true, sel });
  }
  // Foglio di prova: da solo, senza correzioni né logo.
  let testing = false;
  $('#st-test').onclick = async () => {
    const f = await testSheet(d.name, o.paper); if (!document.contains(view)) return;
    photos.splice(0).forEach((p) => p.small.close()); direct.length = 0; sel = null; page = 0; testing = true;
    Object.assign(o, { layout: 'one', fit: 'fill', border: 0, bri: 100, con: 100, sat: 100, bw: false, auto: false, caption: '', logo: null }); el.layout.value = 'one'; el.auto.checked = el.bw.checked = false;
    for (const n of ['bri', 'con', 'sat']) { el[n].value = 100; form.querySelector(`[data-sv="${n}"]`).textContent = '100%'; }
    options(); await add([f]); msg(L('Stampalo, poi misura il righello orizzontale e scrivi il numero qui a sinistra.', 'Print it, then measure the horizontal ruler and write the number on the left.'));
  };
  $('#st-ruler').oninput = (e) => {
    const want = rulerFor(o.paper.w), v = parseFloat(e.target.value), pct = Math.round(v / want * 1000) / 10, ok = pct >= 90 && pct <= 110;
    $('#st-ruler-msg').textContent = !v ? '' : ok ? (Math.abs(pct - 100) < 0.3 ? L('Misura giusta: nessuna correzione.', 'Right size: no correction.') : L(`La stampante stampa al ${num(pct, 1)}%: fototessere e misure precise vengono corrette da adesso.`, `The printer prints at ${num(pct, 1)}%: ID photos and exact sizes are corrected from now on.`)) : L(`Su questa carta il righello è di ${want} mm: controlla la misura e la carta scelta.`, `On this paper the ruler is ${want} mm: check the measure and the chosen paper.`);
    if (!ok) return; o.scale = pct; localStorage.setItem(memKey, JSON.stringify({ ...jsonOf(memKey, {}), scale: pct })); options(); draw();
  };
  const paint = () => { cancelAnimationFrame(paint.r); paint.r = requestAnimationFrame(draw); };

  function thumbs() {
    $('#st-photos').innerHTML = photos.map((p, i) => `<figure class="st-ph ${p === sel ? 'on' : ''}" data-i="${i}"><canvas width="112" height="84"></canvas><figcaption title="${esc(p.name)}">${esc(p.name)}</figcaption><span class="st-n"><button type="button" data-m aria-label="${L('Una in meno', 'One less')}">−</button><b>${p.count}</b><button type="button" data-p aria-label="${L('Una in più', 'One more')}">+</button><button type="button" data-r title="${L('Gira', 'Rotate')}" aria-label="${L('Gira', 'Rotate')}">↻</button><button type="button" data-x title="${L('Togli', 'Remove')}" aria-label="${L('Togli', 'Remove')}">×</button></span></figure>`).join('') + direct.map((f, i) => `<figure class="st-ph"><div class="st-raw">TIFF</div><figcaption title="${esc(f.name)}">${esc(f.name)}</figcaption><span class="st-n"><button type="button" data-dx="${i}" aria-label="${L('Togli', 'Remove')}">×</button></span></figure>`).join('');
    $('#st-photos').querySelectorAll('[data-i]').forEach((f) => {
      const p = photos[f.dataset.i]; const g = f.querySelector('canvas').getContext('2d'); const k = Math.min(112 / p.small.width, 84 / p.small.height); g.drawImage(p.small, (112 - p.small.width * k) / 2, (84 - p.small.height * k) / 2, p.small.width * k, p.small.height * k);
      f.onclick = (e) => {
        const b = e.target.closest('button');
        if (b && b.hasAttribute('data-x')) { p.small.close(); photos.splice(photos.indexOf(p), 1); if (sel === p) sel = null; } else if (b && b.hasAttribute('data-r')) { p.rot = (p.rot + 90) % 360; sel = p; } else if (b) p.count = Math.max(0, Math.min(200, p.count + (b.hasAttribute('data-p') ? 1 : -1)));
        else { sel = p; const at = sheets.findIndex((s) => s.items.some((i) => i.photo === p)); if (at >= 0) page = at; }
        thumbs(); draw();
      };
    });
    $('#st-photos').querySelectorAll('[data-dx]').forEach((b) => { b.onclick = () => { direct.splice(b.dataset.dx, 1); thumbs(); draw(); }; });
  }
  async function add(list) {
    const all = [...list]; let n = 0;
    for (const f of all) {
      if (!document.contains(view)) return;
      msg(L(`Lettura delle foto… ${++n} di ${all.length}`, `Reading the photos… ${n} of ${all.length}`));
      try {
        const b = await createImageBitmap(f); const k = Math.min(1, 1500 / Math.max(b.width, b.height));
        const small = k < 1 ? await createImageBitmap(b, { resizeWidth: Math.round(b.width * k), resizeHeight: Math.round(b.height * k), resizeQuality: 'medium' }) : b;
        photos.push({ file: f, name: f.name || 'foto.jpg', w: b.width, h: b.height, small, count: Math.min(200, f.copies || 1), rot: 0, zoom: 1, dx: 0, dy: 0 });
        if (small !== b) b.close();
      } catch (e) { if (/tiff?$/i.test(f.name) || /tiff/.test(f.type)) direct.push(f); else toast(L(`${f.name}: immagine non leggibile`, `${f.name}: unreadable image`), true); }
      if (n % 4 === 0) { thumbs(); draw(); }
    }
    msg(direct.length ? L('I TIFF si stampano così come sono, uno per foglio.', 'TIFF files are printed as they are, one per sheet.') : '');
    thumbs(); draw();
  }
  // Formati preferiti: impaginazione, carta e opzioni con un nome.
  const KEEP = ['layout', 'fit', 'gap', 'border', 'fw', 'fh', 'frames', 'tiles', 'cut', 'turn', 'repeat', 'scale', 'months', 'per', 'pola', 'names', 'dpi', 'auto', 'caption', 'bri', 'con', 'sat', 'bw'];
  const presets = () => jsonOf('lanusb-print-presets', []);
  function drawPresets(on = '') {
    const l = presets();
    $('#st-pre').innerHTML = l.map((x, i) => `<span class="chip-b${x.name === on ? ' on' : ''}"><button type="button" data-pr="${i}">${esc(x.name)}</button><button type="button" data-prx="${i}" title="${L('Togli questo formato', 'Remove this format')}" aria-label="${L('Togli', 'Remove')} ${esc(x.name)}">×</button></span>`).join('') + `<button type="button" class="chip-n" id="st-pre-add" title="${L('Salva impaginazione, carta e opzioni di adesso con un nome', 'Save the current layout, paper and options with a name')}">＋ ${L('Salva formato', 'Save format')}</button>`;
    $('#st-pre').querySelectorAll('[data-pr]').forEach((b) => { b.onclick = () => {
      const x = l[b.dataset.pr]; for (const k of KEEP) if (k in x) o[k] = x[k];
      o.id = ID_SIZES.find((z) => z[0] === x.idName) || o.id;
      const i = papers.findIndex((q) => (q.name || q.label) === x.paperName);
      if (i >= 0) { el.paper.value = i; o.paper = papers[i]; }
      el.layout.value = o.layout; el.dpi.value = String(o.dpi); el.auto.checked = o.auto; el.bw.checked = o.bw;
      for (const n of ['bri', 'con', 'sat']) { el[n].value = o[n]; form.querySelector(`[data-sv="${n}"]`).textContent = o[n] + '%'; }
      page = 0; options(); draw(); drawPresets(x.name);
      if (i < 0) toast(L(`La carta «${x.paperName}» non c'è su questa stampante: controlla quella scelta`, `This printer does not have the paper “${x.paperName}”: check the chosen one`), true);
    }; });
    $('#st-pre').querySelectorAll('[data-prx]').forEach((b) => { b.onclick = () => { l.splice(b.dataset.prx, 1); localStorage.setItem('lanusb-print-presets', JSON.stringify(l)); drawPresets(); }; });
    $('#st-pre-add').onclick = () => {
      const box = $('#st-pre'); box.innerHTML = `<input type="text" id="st-pre-n" maxlength="30" placeholder="${L('Nome, es. Fototessere DNP', 'Name, e.g. ID photos DNP')}"><button type="button" class="btn p" id="st-pre-ok">${L('Salva', 'Save')}</button>`;
      const n = $('#st-pre-n'); n.focus();
      const ok = () => { const name = n.value.trim(); if (!name) return drawPresets(); const x = { name, idName: o.id[0], paperName: o.paper.name || o.paper.label }; for (const k of KEEP) x[k] = o[k]; localStorage.setItem('lanusb-print-presets', JSON.stringify([...presets().filter((q) => q.name !== name), x].slice(-24))); drawPresets(name); };
      $('#st-pre-ok').onclick = ok; n.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); ok(); } else if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); drawPresets(); } };
    };
  }
  // Logo: rimpicciolito e tenuto su questo PC.
  async function setLogo(src) {
    o.logo = null;
    if (src) { const im = new Image(); im.src = src; try { await im.decode(); o.logo = im; } catch (_) { toast(L('Immagine non leggibile', 'Unreadable image'), true); } }
    if (!document.contains(view)) return;
    $('#st-logo-x').hidden = !o.logo; draw();
  }
  $('#st-logo').onchange = async (e) => {
    const f = e.target.files[0]; e.target.value = ''; if (!f) return;
    const u = URL.createObjectURL(f), im = new Image(); im.src = u;
    try {
      await im.decode(); const W = im.naturalWidth || 800, H = im.naturalHeight || 800, k = /svg/.test(f.type) ? 1200 / Math.max(W, H) : Math.min(1, 1200 / Math.max(W, H)); const c = document.createElement('canvas'); c.width = Math.round(W * k); c.height = Math.round(H * k); c.getContext('2d').drawImage(im, 0, 0, c.width, c.height);
      const src = c.toDataURL('image/png'); try { localStorage.setItem('lanusb-print-logo', src); } catch (_) { toast(L('Logo troppo grande per essere ricordato: vale solo adesso', 'Logo too big to be remembered: it only counts now')); }
      await setLogo(src);
    } catch (_) { toast(L('Immagine non leggibile', 'Unreadable image'), true); }
    URL.revokeObjectURL(u);
  };
  $('#st-logo-x').onclick = () => { localStorage.removeItem('lanusb-print-logo'); setLogo(null); };
  el.logoAt.onchange = () => { o.logoAt = el.logoAt.value; draw(); };
  el.logoSize.oninput = () => { o.logoSize = +el.logoSize.value; form.querySelector('[data-sv="logoSize"]').textContent = o.logoSize + '%'; paint(); };
  el.auto.onchange = () => { o.auto = el.auto.checked; draw(); };
  drawPresets(); if (localStorage.getItem('lanusb-print-logo')) setLogo(localStorage.getItem('lanusb-print-logo'));
  if (preset) capsWait.then(() => {
    if (!document.contains(view)) return;
    const k = (t) => t.toLowerCase().replace(/[^\p{L}\p{N}]/gu, '').replace(/(\d)x(?=\d)/g, '$1'), i = presets().findIndex((x) => k(x.name) === k(preset)), b = i >= 0 && $(`#st-pre [data-pr="${i}"]`);
    if (b) { b.click(); msg(L(`Formato «${preset}» impostato.`, `Format “${preset}” set.`)); } else msg(L(`Ordinate in «${preset}»: scegli carta e impaginazione. Se le salvi con «Salva formato» con questo nome, la prossima volta si impostano da sole.`, `Ordered as “${preset}”: choose paper and layout. If you save them with “Save format” under this name, next time they are set by themselves.`));
  });
  // Foto copiate (Ctrl+C da qualunque programma, anche su un altro PC).
  const paste = (e) => { const f = [...(e.clipboardData ? e.clipboardData.files : [])].filter((x) => /^image\//.test(x.type)); if (f.length) { e.preventDefault(); add(f.map((x, i) => (x.name && x.name !== 'image.png' ? x : new File([x], L('incollata', 'pasted') + (photos.length + i + 1) + '.png', { type: x.type })))); } };
  document.addEventListener('paste', paste);
  $('#st-files').onchange = (e) => { add(e.target.files); e.target.value = ''; };
  const drop = $('#dlg'); const over = (e) => { e.preventDefault(); $('#st-drop').classList.toggle('over', e.type === 'dragover'); };
  drop.ondragover = over; drop.ondragleave = over; drop.ondrop = (e) => { over(e); if (e.dataTransfer) add(e.dataTransfer.files); };
  el.layout.onchange = () => { o.layout = el.layout.value; page = 0; options(); draw(); };
  el.paper.onchange = () => { o.paper = papers[el.paper.value]; draw(); };
  for (const n of ['bri', 'con', 'sat']) el[n].oninput = () => { o[n] = +el[n].value; form.querySelector(`[data-sv="${n}"]`).textContent = o[n] + '%'; paint(); };
  el.bw.onchange = () => { o.bw = el.bw.checked; draw(); };
  $('#st-prev').onclick = () => { page--; draw(); }; $('#st-next').onclick = () => { page++; draw(); };
  // Spostare e ingrandire la foto dentro il suo riquadro.
  const hit = (e) => { const r = view.getBoundingClientRect(); const x = (e.clientX - r.left) / kpx, y = (e.clientY - r.top) / kpx; const s = sheets[page]; return s && s.items.find(({ slot: q }) => x >= q.x && x <= q.x + q.w && y >= q.y && y <= q.y + q.h); };
  let drag = null;
  view.onpointerdown = (e) => { const h = hit(e); if (!h) return; if (sel !== h.photo) { sel = h.photo; thumbs(); } drag = { h, x: e.clientX, y: e.clientY, dx: sel.dx, dy: sel.dy }; view.setPointerCapture(e.pointerId); draw(); };
  view.onpointermove = (e) => {
    if (!drag || (o.fit === 'fit' && !['collage', 'pola'].includes(o.layout))) return; const { h } = drag; const n = h.part ? h.part[2] : 1; const p = h.photo;
    const pr = ratio(p); const W = h.slot.w * n, H = h.slot.h * n; const z = pr > W / H ? H : W / pr; // altezza della foto che riempie
    const ox = Math.max(0.01, (z * pr * p.zoom - W) / 2), oy = Math.max(0.01, (z * p.zoom - H) / 2); const lim = (v) => Math.max(-1, Math.min(1, v));
    p.dx = lim(drag.dx + (e.clientX - drag.x) / kpx / ox); p.dy = lim(drag.dy + (e.clientY - drag.y) / kpx / oy); paint();
  };
  view.onpointerup = view.onpointercancel = () => { drag = null; };
  view.onwheel = (e) => { const h = hit(e); if (!h) return; e.preventDefault(); sel = h.photo; sel.zoom = Math.max(1, Math.min(6, sel.zoom * Math.exp(-e.deltaY * 0.0015))); paint(); };

  // Fogli veri a 300 o 600 dpi: una foto intera in memoria alla volta (o poche).
  async function render(i, cache) {
    const s = sheets[i]; let k = (+o.dpi || 300) / 25.4;
    // Un poster a 600 dpi non sta in un canvas: si resta sotto i 120 megapixel.
    k = Math.min(k, 16000 / Math.max(s.w, s.h), Math.sqrt(120e6 / (s.w * s.h)));
    const c = document.createElement('canvas'); c.width = Math.round(s.w * k); c.height = Math.round(s.h * k);
    const need = new Set(s.items.map((x) => x.photo));
    for (const [p, b] of cache) if (!need.has(p)) { b.close(); cache.delete(p); }
    for (const p of need) if (!cache.has(p)) {
      // Molte foto sul foglio: bastano i pixel che si stampano.
      const slot = s.items.find((x) => x.photo === p); const px = Math.max(...s.items.filter((x) => x.photo === p).flatMap((x) => [x.slot.w, x.slot.h])) * k * p.zoom * (slot.part ? slot.part[2] : 1) * 1.6;
      const f = Math.min(1, px / Math.min(p.w, p.h)); const b = await createImageBitmap(p.file);
      if (f < 0.7) { cache.set(p, await createImageBitmap(b, { resizeWidth: Math.round(b.width * f), resizeHeight: Math.round(b.height * f), resizeQuality: 'high' })); b.close(); } else cache.set(p, b);
    }
    drawSheet(c.getContext('2d'), s, o, k, (p) => cache.get(p));
    return new Promise((ok, no) => c.toBlob((b) => (b ? ok(b) : no(new Error(L('foglio non creato', 'sheet not created')))), 'image/jpeg', +o.dpi > 300 ? 1 : 0.97));
  }
  const title = (i) => { const s = sheets[i]; const base = fixName((s.items[0] ? s.items[0].photo.name : 'foto').replace(/\.[^.]+$/, '')); return s.at ? `${L('calendario', 'calendar')}-${s.at.getFullYear()}-${String(s.at.getMonth() + 1).padStart(2, '0')}.jpg` : `${base}${sheets.length > 1 ? `-${i + 1}` : ''}.jpg`; };
  $('#st-save').onclick = async () => {
    const cache = new Map();
    try { for (let i = 0; i < sheets.length; i++) { msg(L(`Foglio ${i + 1} di ${sheets.length}…`, `Sheet ${i + 1} of ${sheets.length}…`)); const u = URL.createObjectURL(await render(i, cache)); downloadUrl(u, title(i)); setTimeout(() => URL.revokeObjectURL(u), 60000); } msg(L('Fogli salvati nella cartella Download', 'Sheets saved in the Downloads folder')); } catch (e) { msg(e.message); }
    cache.forEach((b) => b.close());
  };
  let result = false;
  $('#st-go').onclick = async () => {
    if (sending) return; sending = true; $('#st-go').disabled = true; if (!testing) remember();
    const copies = Math.max(1, Math.min(99, +el.copies.value || 1)); const cache = new Map(); const total = sheets.length + direct.length; let n = 0;
    const send = (blob, name, fit) => srv(`/devices/${enc(d.key)}/print?client=${enc(S.me.name)}&name=${enc(name)}&settings=${enc(JSON.stringify({ copies, media: o.paper.name || null, fit }))}`, { method: 'POST', body: blob, headers: { 'content-type': 'application/octet-stream' } });
    try {
      for (let i = 0; i < sheets.length; i++) { msg(L(`Invio del foglio ${++n} di ${total}…`, `Sending sheet ${n} of ${total}…`)); const b = await render(i, cache); if (!document.contains(view) || !$('#dlg').open) throw new Error(L('invio interrotto', 'sending stopped')); await send(b, title(i), 'fill'); }
      for (const f of direct) { msg(L(`Invio del foglio ${++n} di ${total}…`, `Sending sheet ${n} of ${total}…`)); await send(f, fixName(f.name), o.fit); }
      result = true; toast(total === 1 ? L('Foto in coda di stampa', 'Photo queued for printing') : L(`${total} fogli in coda di stampa`, `${total} sheets queued for printing`)); closeDialog('ok');
    } catch (e) { sending = false; msg(L('Non inviata: ', 'Not sent: ') + e.message + (n > 1 ? L(` (i primi ${n - 1} fogli sono già in coda)`, ` (the first ${n - 1} sheets are already queued)`) : '')); $('#st-go').disabled = false; }
    cache.forEach((b) => b.close());
  };
  options(); draw();
  if (files.length) add(files);
  await done;
  document.removeEventListener('paste', paste);
  const fs = document.getElementById('st-filters'); if (fs) fs.remove();
  drop.ondragover = drop.ondragleave = drop.ondrop = null;
  photos.forEach((p) => p.small.close());
  if (result) location.hash = '#/attivita';
}
