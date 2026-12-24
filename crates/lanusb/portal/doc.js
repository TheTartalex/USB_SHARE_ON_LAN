// LanUSB: documenti con la fotocamera del telefono. Foto al foglio, angoli
// trovati da soli (si correggono col dito), pagina raddrizzata e un PDF.
// Tutto nel telefono: al server arriva solo il documento finito.
'use strict';

const DOC_LOOKS = () => [['doc', T('Documento', 'Document')], ['bw', T('Bianco e nero', 'Black & white')], ['photo', T('Come sono', 'As they are')]];
const docCanvas = (w, h) => { const c = document.createElement('canvas'); c.width = w; c.height = h; return c; };

/** Foto del file, girata nel verso giusto e non più grande di `max`. */
async function docLoad(file, max) {
  const b = await createImageBitmap(file), k = Math.min(1, max / Math.max(b.width, b.height)), c = docCanvas(Math.round(b.width * k), Math.round(b.height * k));
  c.getContext('2d', { willReadFrequently: true }).drawImage(b, 0, 0, c.width, c.height); if (b.close) b.close();
  return c;
}

/** Angoli del foglio (0–1, in senso orario da in alto a sinistra), o `null`:
 *  la macchia chiara più grande, se ha davvero la forma di un foglio. */
function docCorners(src) {
  const W = 200, H = Math.max(20, Math.round(W * src.height / src.width)), c = docCanvas(W, H), g = c.getContext('2d', { willReadFrequently: true }); g.filter = 'blur(1px)'; g.drawImage(src, 0, 0, W, H);
  const d = g.getImageData(0, 0, W, H).data, n = W * H, v = new Uint8Array(n), hist = new Uint32Array(256);
  // Il minimo dei tre colori: un foglio bianco si stacca anche da un tavolo chiaro ma colorato.
  for (let i = 0; i < n; i++) { v[i] = Math.min(d[i * 4], d[i * 4 + 1], d[i * 4 + 2]); hist[v[i]]++; }
  let sum = 0; for (let i = 0; i < 256; i++) sum += i * hist[i];
  let wB = 0, sB = 0, best = -1, cut = 128; for (let i = 0; i < 256; i++) { wB += hist[i]; if (!wB) continue; const wF = n - wB; if (!wF) break; sB += i * hist[i]; const m = sB / wB - (sum - sB) / wF, q = wB * wF * m * m; if (q > best) { best = q; cut = i; } }
  const seen = new Uint8Array(n), st = new Int32Array(n); let top = null;
  for (let s = 0; s < n; s++) {
    if (seen[s] || v[s] <= cut) continue;
    let k = 0, area = 0, p = [[1e9], [-1e9], [-1e9], [1e9]]; st[k++] = s; seen[s] = 1;
    while (k) {
      const i = st[--k], x = i % W, y = (i / W) | 0; area++;
      if (x + y < p[0][0]) p[0] = [x + y, x, y]; if (x - y > p[1][0]) p[1] = [x - y, x, y]; if (x + y > p[2][0]) p[2] = [x + y, x, y]; if (x - y < p[3][0]) p[3] = [x - y, x, y];
      if (x && !seen[i - 1] && v[i - 1] > cut) { seen[i - 1] = 1; st[k++] = i - 1; } if (x < W - 1 && !seen[i + 1] && v[i + 1] > cut) { seen[i + 1] = 1; st[k++] = i + 1; }
      if (y && !seen[i - W] && v[i - W] > cut) { seen[i - W] = 1; st[k++] = i - W; } if (y < H - 1 && !seen[i + W] && v[i + W] > cut) { seen[i + W] = 1; st[k++] = i + W; }
    }
    if (!top || area > top.area) top = { area, p: p.map((q) => [q[1], q[2]]) };
  }
  if (!top) return null;
  const q = top.p, quad = Math.abs(q.reduce((a, b, i) => { const c2 = q[(i + 1) % 4]; return a + b[0] * c2[1] - c2[0] * b[1]; }, 0)) / 2;
  // Le scritte bucano la macchia: basta che ne riempia tre quarti.
  if (quad < n * 0.15 || top.area / quad < 0.72 || top.area / quad > 1.15) return null;
  return q.map(([x, y], i) => [Math.min(1, Math.max(0, (x + (i === 1 || i === 2 ? 1 : 0)) / W)), Math.min(1, Math.max(0, (y + (i > 1 ? 1 : 0)) / H))]);
}

/** Il quadrilatero `q` di `src` raddrizzato; se è quasi un A4 diventa un A4. */
function docWarp(src, q) {
  const mid = [0, 1].map((k) => (q[0][k] + q[1][k] + q[2][k] + q[3][k]) / 4), whole = q.every(([x, y]) => (x === 0 || x === 1) && (y === 0 || y === 1)), inn = whole ? 1 : 0.988;
  // Un filo più dentro: sul bordo non deve restare il tavolo.
  const P = q.map(([x, y]) => [(mid[0] + (x - mid[0]) * inn) * (src.width - 1), (mid[1] + (y - mid[1]) * inn) * (src.height - 1)]), len = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);
  let w = (len(P[0], P[1]) + len(P[3], P[2])) / 2, h = (len(P[0], P[3]) + len(P[1], P[2])) / 2; if (w < 20 || h < 20) return null;
  const r = Math.max(w, h) / Math.min(w, h); if (r > 1.2 && r < 1.65) { if (h >= w) h = w * Math.SQRT2; else w = h * Math.SQRT2; }
  const k = Math.min(1, 2339 / Math.max(w, h)); w = Math.round(w * k); h = Math.round(h * k);
  const [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] = P, dx1 = x1 - x2, dx2 = x3 - x2, sx = x0 - x1 + x2 - x3, dy1 = y1 - y2, dy2 = y3 - y2, sy = y0 - y1 + y2 - y3, den = dx1 * dy2 - dx2 * dy1; if (!den) return null;
  const g = (sx * dy2 - dx2 * sy) / den, f = (dx1 * sy - sx * dy1) / den, a = x1 - x0 + g * x1, b = x3 - x0 + f * x3, d = y1 - y0 + g * y1, e = y3 - y0 + f * y3;
  const sw = src.width, sh = src.height, s = src.getContext('2d').getImageData(0, 0, sw, sh).data, c = docCanvas(w, h), cx = c.getContext('2d', { willReadFrequently: true }), out = cx.createImageData(w, h), o = out.data;
  for (let y = 0, j = 0; y < h; y++) {
    const v = (y + 0.5) / h;
    for (let x = 0; x < w; x++, j += 4) {
      const u = (x + 0.5) / w, z = 1 / (g * u + f * v + 1), px = Math.min(sw - 1.001, Math.max(0, (a * u + b * v + x0) * z)), py = Math.min(sh - 1.001, Math.max(0, (d * u + e * v + y0) * z)), ix = px | 0, iy = py | 0, fx = px - ix, fy = py - iy, i = (iy * sw + ix) * 4, m = i + sw * 4;
      for (let t = 0; t < 3; t++) o[j + t] = (s[i + t] * (1 - fx) + s[i + 4 + t] * fx) * (1 - fy) + (s[m + t] * (1 - fx) + s[m + 4 + t] * fx) * fy;
      o[j + 3] = 255;
    }
  }
  cx.putImageData(out, 0, 0); return c;
}

/** Toglie ombre e ingiallito: ogni zona si misura con la carta che ha intorno. */
function docClean(src, look) {
  const w = src.width, h = src.height, c = docCanvas(w, h), g = c.getContext('2d', { willReadFrequently: true }); g.drawImage(src, 0, 0); if (look === 'photo') return c;
  const im = g.getImageData(0, 0, w, h), d = im.data, N = 40, gw = Math.max(2, Math.ceil(w / Math.max(w, h) * N)), gh = Math.max(2, Math.ceil(h / Math.max(w, h) * N)), bg = [0, 1, 2].map(() => new Float32Array(gw * gh));
  // Per ogni riquadro, il valore sotto cui sta l'85% dei pixel: la carta.
  for (let y = 0; y < gh; y++) for (let x = 0; x < gw; x++) for (let t = 0; t < 3; t++) {
    const hi = new Uint32Array(256); let n = 0; for (let yy = (y * h / gh) | 0; yy < ((y + 1) * h / gh | 0); yy += 3) for (let xx = (x * w / gw) | 0; xx < ((x + 1) * w / gw | 0); xx += 3) { hi[d[(yy * w + xx) * 4 + t]]++; n++; }
    let s = 0, v = 255; for (let i = 0; i < 256; i++) { s += hi[i]; if (s >= n * 0.85) { v = i; break; } } bg[t][y * gw + x] = Math.max(40, v);
  }
  // Dove c'è una figura scura la carta non si vede: si prende dai vicini. Un'ombra
  // invece cala piano, e resta com'è.
  for (const m of bg) for (let k = 0; k < 6; k++) { const p = m.slice(); for (let y = 0; y < gh; y++) for (let x = 0; x < gw; x++) { let s = 0, n = 0, top = 0; for (let j = -1; j < 2; j++) for (let i = -1; i < 2; i++) { const a = x + i, b = y + j; if (a >= 0 && b >= 0 && a < gw && b < gh) { const q = p[b * gw + a]; s += q; n++; if (q > top) top = q; } } const v = p[y * gw + x]; m[y * gw + x] = v < top * 0.62 ? top * 0.92 : k === 5 ? (v + s / n) / 2 : v; } }
  const lo = look === 'bw' ? 0.45 : 0.18, hi = look === 'bw' ? 0.82 : 0.93, lut = new Uint8ClampedArray(1100); for (let i = 0; i < 1100; i++) lut[i] = Math.max(0, Math.min(1, (i / 1000 - lo) / (hi - lo))) * 255;
  for (let y = 0, i = 0; y < h; y++) {
    const gy = Math.min(gh - 1.001, Math.max(0, (y + 0.5) * gh / h - 0.5)), y0 = gy | 0, fy = gy - y0;
    for (let x = 0; x < w; x++, i += 4) {
      const gx = Math.min(gw - 1.001, Math.max(0, (x + 0.5) * gw / w - 0.5)), x0 = gx | 0, fx = gx - x0, p = y0 * gw + x0, v = [0, 0, 0];
      for (let t = 0; t < 3; t++) { const m = bg[t]; v[t] = d[i + t] / ((m[p] * (1 - fx) + m[p + 1] * fx) * (1 - fy) + (m[p + gw] * (1 - fx) + m[p + gw + 1] * fx) * fy); }
      if (look === 'bw') { const l = lut[Math.min(1099, (v[0] * 0.3 + v[1] * 0.59 + v[2] * 0.11) * 1000 | 0)]; d[i] = d[i + 1] = d[i + 2] = l; } else for (let t = 0; t < 3; t++) d[i + t] = lut[Math.min(1099, v[t] * 1000 | 0)];
    }
  }
  g.putImageData(im, 0, 0); return c;
}

/** PDF con una pagina per foto; i fogli in proporzione A4 sono A4 precisi. */
function docPdf(pages) {
  const te = new TextEncoder(), parts = [], at = [0]; let len = 0; const put = (x) => { const b = typeof x === 'string' ? te.encode(x) : x, o = len; parts.push(b); len += b.length; return o; };
  put('%PDF-1.4\n'); put(new Uint8Array([37, 0xe2, 0xe3, 0xcf, 0xd3, 10])); at[1] = put('1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n');
  at[2] = put(`2 0 obj\n<< /Type /Pages /Count ${pages.length} /Kids [ ${pages.map((_, i) => `${3 + i * 3} 0 R`).join(' ')} ] >>\nendobj\n`);
  pages.forEach((p, i) => {
    const n = 3 + i * 3, k = 841.89 / Math.max(p.w, p.h), W = (p.w * k).toFixed(2), H = (p.h * k).toFixed(2), c = `q ${W} 0 0 ${H} 0 0 cm /I Do Q`;
    at[n] = put(`${n} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${W} ${H}] /Resources << /XObject << /I ${n + 1} 0 R >> >> /Contents ${n + 2} 0 R >>\nendobj\n`);
    at[n + 1] = put(`${n + 1} 0 obj\n<< /Type /XObject /Subtype /Image /Width ${p.w} /Height ${p.h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length ${p.jpeg.length} >>\nstream\n`); put(p.jpeg); put('\nendstream\nendobj\n');
    at[n + 2] = put(`${n + 2} 0 obj\n<< /Length ${c.length} >>\nstream\n${c}\nendstream\nendobj\n`);
  });
  const x = put(`xref\n0 ${at.length}\n0000000000 65535 f \n`); at.slice(1).forEach((o) => put(String(o).padStart(10, '0') + ' 00000 n \n')); put(`trailer\n<< /Size ${at.length} /Root 1 0 R >>\nstartxref\n${x}\n%%EOF\n`);
  return new Blob(parts, { type: 'application/pdf' });
}

/** Sistema gli angoli sulla foto: dà la pagina raddrizzata, o `null`. */
function docEdit(src) {
  return new Promise((done) => {
    const v = document.createElement('div'); v.className = 'docv'; v.setAttribute('role', 'dialog'); v.setAttribute('aria-label', T('Angoli del foglio', 'Sheet corners'));
    let q = docCorners(src), sel = -1; const found = !!q, all = [[0, 0], [1, 0], [1, 1], [0, 1]]; q = q || all.map(([x, y]) => [x ? 0.94 : 0.06, y ? 0.94 : 0.06]);
    v.innerHTML = `<p class="hint">${found ? T('Trascina gli angoli se non sono giusti', 'Drag the corners if they are off') : T('Trascina gli angoli sul foglio', 'Drag the corners onto the sheet')}</p><div class="pic"><canvas></canvas></div><div class="ctl"><button class="btn" data-no>${T('Rifai', 'Retake')}</button><button class="btn" data-all>${T('Tutta la foto', 'Whole photo')}</button><button class="btn primary" data-ok>${T('Va bene', 'Looks good')}</button></div>`;
    document.body.append(v); const c = v.querySelector('canvas'), g = c.getContext('2d'); let R = null;
    const paint = () => {
      const box = v.querySelector('.pic').getBoundingClientRect(), dpr = window.devicePixelRatio || 1, m = 18, k = Math.min((box.width - 2 * m) / src.width, (box.height - 2 * m) / src.height), w = src.width * k, h = src.height * k;
      c.width = box.width * dpr; c.height = box.height * dpr; g.setTransform(dpr, 0, 0, dpr, 0, 0); R = { x: (box.width - w) / 2, y: (box.height - h) / 2, w, h, k };
      g.drawImage(src, R.x, R.y, w, h); const p = q.map(([x, y]) => [R.x + x * w, R.y + y * h]);
      g.fillStyle = 'rgba(0,0,0,.45)'; g.beginPath(); g.rect(R.x, R.y, w, h); p.forEach(([x, y], i) => (i ? g.lineTo(x, y) : g.moveTo(x, y))); g.closePath(); g.fill('evenodd');
      g.strokeStyle = '#4CC2FF'; g.lineWidth = 2.5; g.beginPath(); p.forEach(([x, y], i) => (i ? g.lineTo(x, y) : g.moveTo(x, y))); g.closePath(); g.stroke();
      p.forEach(([x, y], i) => { g.beginPath(); g.arc(x, y, i === sel ? 7 : 12, 0, 7); g.fillStyle = i === sel ? '#4CC2FF' : '#fff'; g.fill(); g.stroke(); });
      // La lente, dalla parte opposta al dito.
      if (sel >= 0) { const r = 56, [x, y] = p[sel], lx = x > box.width / 2 ? r + 10 : box.width - r - 10, ly = r + 10; g.save(); g.beginPath(); g.arc(lx, ly, r, 0, 7); g.fillStyle = '#000'; g.fill(); g.clip(); const z = 2.6; g.drawImage(src, lx - (x - R.x) * z, ly - (y - R.y) * z, w * z, h * z); g.strokeStyle = '#4CC2FF'; g.lineWidth = 2; g.beginPath(); g.moveTo(lx - 14, ly); g.lineTo(lx + 14, ly); g.moveTo(lx, ly - 14); g.lineTo(lx, ly + 14); g.stroke(); g.restore(); g.strokeStyle = '#fff'; g.lineWidth = 2; g.beginPath(); g.arc(lx, ly, r, 0, 7); g.stroke(); }
    };
    let off = [0, 0];
    c.onpointerdown = (e) => { const b = c.getBoundingClientRect(), x = e.clientX - b.left, y = e.clientY - b.top; let best = 60; q.forEach(([a, d], i) => { const px = R.x + a * R.w, py = R.y + d * R.h, l = Math.hypot(px - x, py - y); if (l < best) { best = l; sel = i; off = [px - x, py - y]; } }); if (sel >= 0) { c.setPointerCapture(e.pointerId); e.preventDefault(); paint(); } };
    c.onpointermove = (e) => { if (sel < 0) return; const b = c.getBoundingClientRect(), lim = (n) => Math.min(1, Math.max(0, n)); q[sel] = [lim((e.clientX - b.left + off[0] - R.x) / R.w), lim((e.clientY - b.top + off[1] - R.y) / R.h)]; paint(); };
    c.onpointerup = c.onpointercancel = () => { sel = -1; paint(); };
    // Il tasto «indietro» del telefono annulla questa foto.
    let out = null; const end = () => { removeEventListener('resize', paint); removeEventListener('popstate', end); v.remove(); done(out); };
    history.pushState(1, ''); addEventListener('popstate', end); addEventListener('resize', paint);
    v.querySelector('[data-no]').onclick = () => history.back(); v.querySelector('[data-all]').onclick = () => { q = all.map((x) => [...x]); paint(); };
    v.querySelector('[data-ok]').onclick = (e) => { e.target.disabled = true; v.querySelector('.hint').textContent = T('Raddrizzo la pagina…', 'Straightening the page…'); setTimeout(() => { out = docWarp(src, q); if (!out) toast(T('Così il foglio non si può raddrizzare', 'The sheet cannot be straightened like this')); history.back(); }, 40); };
    paint(); v.querySelector('[data-ok]').focus();
  });
}

/** Il riquadro in «Invia»: pagine già fatte, aspetto e invio. */
function docBox(host) {
  const d = (state.doc = state.doc || { pages: [], look: 'doc' });
  const take = (t, cls) => `<label class="btn ${cls}">${t}<input type="file" accept="image/*" capture="environment" hidden></label>`;
  const draw = () => {
    const n = d.pages.length;
    host.innerHTML = `<h2>${T('Scansiona un documento', 'Scan a document')}</h2><div class="card stack">${n ? `<div class="docp">${d.pages.map((p, i) => `<div><img src="${p.url}" alt="${T('Pagina', 'Page')} ${i + 1}"><button class="btn small" data-rot="${i}" aria-label="${T('Gira la pagina', 'Rotate the page')} ${i + 1}">↻</button><button class="btn small" data-del="${i}" aria-label="${T('Togli la pagina', 'Remove the page')} ${i + 1}">✕</button></div>`).join('')}</div>
      <div class="seg" role="radiogroup" aria-label="${T('Aspetto', 'Look')}">${DOC_LOOKS().map(([k, t]) => `<button role="radio" data-look="${k}" class="${k === d.look ? 'sel' : ''}" aria-checked="${k === d.look}">${t}</button>`).join('')}</div>
      ${take(T('Aggiungi una pagina', 'Add a page'), 'block')}<button class="btn primary block" id="doc-go">${T(`Manda il PDF (${n} ${n === 1 ? 'pagina' : 'pagine'})`, `Send the PDF (${n} ${n === 1 ? 'page' : 'pages'})`)}</button>${state.mail && state.mail.printers.length ? `<button class="btn block" id="doc-print">${T('Stampa le pagine', 'Print the pages')}</button>` : ''}`
      : `<p class="muted small">${T('Fotografa il foglio: lo raddrizza, toglie le ombre e ne fa un PDF.', 'Take a photo of the sheet: it is straightened, shadows are removed, and it becomes a PDF.')}</p>${take(T('Fotografa un foglio', 'Photograph a sheet'), 'block')}`}</div>`;
    const f = host.querySelector('input[type=file]'); f.onchange = async () => {
      const file = f.files[0]; f.value = ''; if (!file) return;
      try { const flat = await docEdit(await docLoad(file, 3000)); if (flat) { d.pages.push(await page(flat)); draw(); } } catch (_) { toast(T('Questa foto non si legge', 'This photo cannot be read')); }
    };
    host.querySelectorAll('[data-del]').forEach((b) => (b.onclick = () => { const [p] = d.pages.splice(+b.dataset.del, 1); URL.revokeObjectURL(p.url); draw(); }));
    host.querySelectorAll('[data-rot]').forEach((b) => (b.onclick = async () => { b.disabled = true; const i = +b.dataset.rot, s = await docLoad(d.pages[i].raw, 9999), c = docCanvas(s.height, s.width), g = c.getContext('2d', { willReadFrequently: true }); g.translate(c.width, 0); g.rotate(Math.PI / 2); g.drawImage(s, 0, 0); URL.revokeObjectURL(d.pages[i].url); d.pages[i] = await page(c); draw(); }));
    host.querySelectorAll('[data-look]').forEach((b) => (b.onclick = async () => { host.querySelectorAll('button').forEach((x) => (x.disabled = true)); d.look = b.dataset.look; for (let i = 0; i < d.pages.length; i++) { const s = await docLoad(d.pages[i].raw, 9999); URL.revokeObjectURL(d.pages[i].url); d.pages[i] = await page(s, d.pages[i].raw); } draw(); }));
    // Fotocopia: ogni pagina intera sul foglio, dalla stampante scelta in «Stampa foto».
    const pr = host.querySelector('#doc-print'); if (pr) pr.onclick = () => {
      const o = state.print || {}, p = state.mail.printers.find((x) => x.key === o.key) || state.mail.printers[0], copies = o.copies || 1;
      if (!confirm(T(`Stampare ${n === 1 ? 'la pagina' : `le ${n} pagine`} su ${p.name}${copies > 1 ? `, ${copies} copie` : ''}?`, `Print ${n === 1 ? 'the page' : `the ${n} pages`} on ${p.name}${copies > 1 ? `, ${copies} copies` : ''}?`))) return;
      printPhotos(d.pages.map((x, i) => new File([x.blob], `${T('Documento', 'Document')}-${i + 1}.jpg`, { type: 'image/jpeg' })), { key: p.key, copies, whole: true }); $('#printbox').scrollIntoView({ block: 'nearest' });
    };
    if (n) host.querySelector('#doc-go').onclick = async (e) => {
      e.target.disabled = true; const list = []; for (const p of d.pages) list.push({ w: p.w, h: p.h, jpeg: new Uint8Array(await p.blob.arrayBuffer()) });
      const t = new Date(), z = (x) => String(x).padStart(2, '0'), file = new File([docPdf(list)], `${T('Documento', 'Document')} ${t.getFullYear()}-${z(t.getMonth() + 1)}-${z(t.getDate())} ${z(t.getHours())}.${z(t.getMinutes())}.pdf`, { type: 'application/pdf' });
      // Senza un PC scelto va nella cartella comune: lo trovano tutti.
      const to = [...(state.to || [])]; if (to.length) await mailFiles([file], to); else { try { await sendFile(file, () => {}); toast(T('È in «Condivisi», nei file del server', 'It is in “Shared”, among the server files')); } catch (x) { e.target.disabled = false; return toast(x.message); } }
      d.pages.forEach((p) => URL.revokeObjectURL(p.url)); d.pages = []; if (host.isConnected) draw();
    };
  };
  /** Pagina pronta: si tiene quella raddrizzata, per cambiare aspetto dopo. */
  const page = async (flat, raw) => {
    const jpg = (c, k) => new Promise((ok, no) => c.toBlob((b) => (b ? ok(b) : no(new Error('jpeg'))), 'image/jpeg', k)), c = docClean(flat, d.look), blob = await jpg(c, 0.82);
    return { w: c.width, h: c.height, raw: raw || (await jpg(flat, 0.93)), blob, url: URL.createObjectURL(blob) };
  };
  draw();
}
