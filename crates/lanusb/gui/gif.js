// LanUSB · GIF animata fatta sul posto: 256 colori comuni a tutti i
// fotogrammi (taglio mediano) e compressione LZW. Nessuna libreria.
'use strict';

/** `frames`: [{ canvas, ms }] tutti della stessa misura. Restituisce un Blob. */
async function makeGif(frames) {
  const w = frames[0].canvas.width, h = frames[0].canvas.height, pause = () => new Promise((ok) => setTimeout(ok));
  const px = frames.map((f) => f.canvas.getContext('2d', { willReadFrequently: true }).getImageData(0, 0, w, h).data);
  // Colori presenti, a 5 bit per canale, con quante volte compaiono.
  const seen = new Uint32Array(32768); const step = Math.max(1, Math.floor(frames.length * w * h / 400000)) * 4;
  for (const d of px) for (let i = 0; i < d.length; i += step) seen[(d[i] >> 3) << 10 | (d[i + 1] >> 3) << 5 | d[i + 2] >> 3]++;
  const cols = []; for (let i = 0; i < 32768; i++) if (seen[i]) cols.push([i >> 10, i >> 5 & 31, i & 31, seen[i]]);
  const span = (b) => { let best = [0, 0]; for (let c = 0; c < 3; c++) { let lo = 31, hi = 0; for (const x of b) { if (x[c] < lo) lo = x[c]; if (x[c] > hi) hi = x[c]; } if (hi - lo > best[0]) best = [hi - lo, c]; } return best; };
  const boxes = [{ l: cols, s: span(cols), n: cols.reduce((a, x) => a + x[3], 0) }];
  while (boxes.length < 256) {
    let at = -1, top = 0; boxes.forEach((b, i) => { const v = b.s[0] * Math.sqrt(b.n); if (b.l.length > 1 && v > top) { top = v; at = i; } });
    if (at < 0) break;
    const b = boxes[at], c = b.s[1]; b.l.sort((x, y) => x[c] - y[c]); let k = 0, n = 0; while (k < b.l.length - 2 && n + b.l[k][3] < b.n / 2) n += b.l[k++][3];
    const p = [b.l.slice(0, k + 1), b.l.slice(k + 1)].map((l) => ({ l, s: span(l), n: l.reduce((a, x) => a + x[3], 0) })); boxes.splice(at, 1, ...p);
  }
  const pal = new Uint8Array(768), wide = (v) => v * 255 / 31;
  boxes.forEach((b, i) => { for (let c = 0; c < 3; c++) pal[i * 3 + c] = Math.round(wide(b.l.reduce((a, x) => a + x[c] * x[3], 0) / b.n)); });
  const near = new Int16Array(32768).fill(-1);
  const find = (q) => { const r = wide(q >> 10), g = wide(q >> 5 & 31), b = wide(q & 31); let best = 0, d = 1e9; for (let i = 0; i < boxes.length; i++) { const x = pal[i * 3] - r, y = pal[i * 3 + 1] - g, z = pal[i * 3 + 2] - b, v = 2 * x * x + 4 * y * y + 3 * z * z; if (v < d) { d = v; best = i; } } return (near[q] = best); };
  const out = []; const put = (...b) => out.push(new Uint8Array(b)), le = (n) => [n & 255, n >> 8];
  put(71, 73, 70, 56, 57, 97, ...le(w), ...le(h), 0xf7, 0, 0); out.push(pal); put(0x21, 0xff, 11, 78, 69, 84, 83, 67, 65, 80, 69, 50, 46, 48, 3, 1, 0, 0, 0);
  // Una trama fine 4 × 4 nasconde i gradini dei colori.
  const bayer = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5].map((v) => v / 2 - 3.75);
  for (let f = 0; f < px.length; f++) {
    const d = px[f], idx = new Uint8Array(w * h);
    for (let i = 0, j = 0; j < idx.length; i += 4, j++) { const t = bayer[(Math.floor(j / w) & 3) << 2 | (j % w) & 3], lim = (v) => (v < 0 ? 0 : v > 255 ? 31 : v >> 3), q = lim(d[i] + t) << 10 | lim(d[i + 1] + t) << 5 | lim(d[i + 2] + t); idx[j] = near[q] < 0 ? find(q) : near[q]; }
    put(0x21, 0xf9, 4, 4, ...le(Math.max(2, Math.round(frames[f].ms / 10))), 0, 0, 0x2c, 0, 0, 0, 0, ...le(w), ...le(h), 0, 8); out.push(lzw(idx)); await pause();
  }
  put(0x3b);
  return new Blob(out, { type: 'image/gif' });
}

/** LZW a 8 bit, già diviso in blocchi da 255 byte e chiuso da uno 0. */
function lzw(idx) {
  const buf = []; let bits = 0, n = 0, size = 9, next = 258, dict = new Map(); const emit = (c) => { bits |= c << n; n += size; while (n >= 8) { buf.push(bits & 255); bits >>>= 8; n -= 8; } };
  emit(256); let cur = idx[0];
  for (let i = 1; i < idx.length; i++) {
    const key = cur << 8 | idx[i], got = dict.get(key);
    if (got !== undefined) { cur = got; continue; }
    emit(cur);
    if (next < 4096) { dict.set(key, next++); if (next > 1 << size && size < 12) size++; } else { emit(256); dict = new Map(); next = 258; size = 9; }
    cur = idx[i];
  }
  emit(cur); emit(257); if (n) buf.push(bits & 255);
  const res = new Uint8Array(buf.length + Math.ceil(buf.length / 255) + 1); let o = 0;
  for (let i = 0; i < buf.length; i += 255) { const b = buf.slice(i, i + 255); res[o++] = b.length; res.set(b, o); o += b.length; }
  return res;
}
