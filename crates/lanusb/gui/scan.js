// LanUSB: «Scansiona…». Profili, anteprima con ritaglio, tutti i fogli
// dell'alimentatore, pagine raccolte in un PDF solo e fotocopia su una
// stampante del server. PDF e correzioni si fanno su questo PC.
'use strict';

const SCAN_PROFILES = () => [
  { id: 'foto', name: L('Foto', 'Photo'), s: { source: 'flatbed', dpi: 600, color: 'color', format: 'jpeg' } },
  { id: 'doc', name: L('Documento', 'Document'), s: { source: 'flatbed', dpi: 200, color: 'color', format: 'jpeg', look: 'doc' } },
  { id: 'feed', name: L('Fogli dall’alimentatore', 'Sheets from the feeder'), s: { source: 'feeder', dpi: 200, color: 'color', format: 'jpeg', skip_blank: true, look: 'doc' } },
  { id: 'film', name: L('Diapositive e pellicole', 'Slides and film'), s: { source: 'transparency', dpi: 2400, color: 'color', format: 'tiff', deep: true } },
  { id: 'arch', name: L('Archivio (TIFF)', 'Archive (TIFF)'), s: { source: 'flatbed', dpi: 600, color: 'color', format: 'tiff', deep: true } },
];
const canvasOf = (w, h) => { const c = document.createElement('canvas'); c.width = w; c.height = h; return c; };
const blobOf = (c, type = 'image/jpeg', q = 0.88) => new Promise((ok, no) => c.toBlob((b) => (b ? ok(b) : no(new Error(L('immagine non creata', 'image not created')))), type, q));

// Larghezza, altezza e canali di un JPEG (come jpeg_info sul server).
function jpegInfo(b) {
  if (b[0] !== 0xff || b[1] !== 0xd8) return null;
  for (let i = 2; i + 9 < b.length;) {
    if (b[i] !== 0xff) return null;
    if (b[i + 1] === 0xff) { i++; continue; }
    const m = b[i + 1], len = b[i + 2] * 256 + b[i + 3];
    if (m >= 0xc0 && m <= 0xcf && ![0xc4, 0xc8, 0xcc].includes(m)) return { h: b[i + 5] * 256 + b[i + 6], w: b[i + 7] * 256 + b[i + 8], n: b[i + 9] };
    i += 2 + len;
  }
  return null;
}

// PDF: una pagina per immagine. `pages`: { jpeg } oppure { bits (Uint8Array
// già compressa), w, h }, con `dpi` e `rot` (0, 90, 180, 270).
function makePdf(pages, title) {
  const te = new TextEncoder(); const parts = []; let len = 0; const at = [0];
  const put = (x) => { const b = typeof x === 'string' ? te.encode(x) : x; parts.push(b); const o = len; len += b.length; return o; };
  // Titolo in UTF-16: gli accenti restano giusti.
  const hex = 'FEFF' + [...title].flatMap((c) => [...Array(c.length).keys()].map((i) => c.charCodeAt(i).toString(16).padStart(4, '0'))).join('').toUpperCase();
  put('%PDF-1.4\n'); put(new Uint8Array([37, 0xe2, 0xe3, 0xcf, 0xd3, 10]));
  at[1] = put('1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n');
  at[2] = put(`2 0 obj\n<< /Type /Pages /Count ${pages.length} /Kids [ ${pages.map((_, i) => `${4 + i * 3} 0 R`).join(' ')} ] >>\nendobj\n`);
  at[3] = put(`3 0 obj\n<< /Title <${hex}> /Producer (LanUSB) >>\nendobj\n`);
  pages.forEach((p, i) => {
    const n = 4 + i * 3; const f = p.jpeg ? jpegInfo(p.jpeg) : { w: p.w, h: p.h }; const pt = (v) => (v * 72 / p.dpi).toFixed(2);
    at[n] = put(`${n} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${pt(f.w)} ${pt(f.h)}] /Rotate ${p.rot || 0} /Resources << /XObject << /I ${n + 1} 0 R >> >> /Contents ${n + 2} 0 R >>\nendobj\n`);
    const data = p.jpeg || p.bits;
    at[n + 1] = put(`${n + 1} 0 obj\n<< /Type /XObject /Subtype /Image /Width ${f.w} /Height ${f.h} ${p.jpeg ? `/ColorSpace /${f.n === 1 ? 'DeviceGray' : f.n === 4 ? 'DeviceCMYK' : 'DeviceRGB'} /BitsPerComponent 8 /Filter /DCTDecode` : '/ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /FlateDecode'} /Length ${data.length} >>\nstream\n`);
    put(data); put('\nendstream\nendobj\n');
    const c = `q ${pt(f.w)} 0 0 ${pt(f.h)} 0 0 cm /I Do Q`;
    at[n + 2] = put(`${n + 2} 0 obj\n<< /Length ${c.length} >>\nstream\n${c}\nendstream\nendobj\n`);
  });
  const x = put(`xref\n0 ${at.length}\n0000000000 65535 f \n`);
  at.slice(1).forEach((o) => put(String(o).padStart(10, '0') + ' 00000 n \n'));
  put(`trailer\n<< /Size ${at.length} /Root 1 0 R /Info 3 0 R >>\nstartxref\n${x}\n%%EOF\n`);
  return new Blob(parts, { type: 'application/pdf' });
}

// Istogramma della luminosità a passo largo.
function lumStats(d) {
  const h = new Uint32Array(256); let n = 0;
  for (let i = 0; i < d.length; i += 4 * 7) { h[(d[i] * 77 + d[i + 1] * 150 + d[i + 2] * 29) >> 8]++; n++; }
  const at = (f) => { let c = 0; for (let v = 0; v < 256; v++) { c += h[v]; if (c >= n * f) return v; } return 255; };
  return { at };
}

// Aspetto delle pagine: 'doc' carta bianca e testo scuro, 'bw' bianco e nero vero.
async function pageLook(blob, look) {
  const b = await createImageBitmap(blob); const c = canvasOf(b.width, b.height); const g = c.getContext('2d', { willReadFrequently: true }); g.drawImage(b, 0, 0); b.close();
  const w = c.width, h = c.height; const im = g.getImageData(0, 0, w, h), d = im.data;
  if (look === 'doc') {
    const s = lumStats(d); const hi = Math.max(120, s.at(0.6) - 6), lo = Math.min(hi - 60, s.at(0.01)); const t = new Uint8ClampedArray(256);
    for (let v = 0; v < 256; v++) t[v] = 255 * Math.pow(Math.max(0, Math.min(1, (v - lo) / (hi - lo))), 1.15);
    for (let i = 0; i < d.length; i += 4) { d[i] = t[d[i]]; d[i + 1] = t[d[i + 1]]; d[i + 2] = t[d[i + 2]]; }
    g.putImageData(im, 0, 0);
    return { canvas: c };
  }
  // Soglia locale (media della zona): regge ombre e carta ingiallita.
  const Y = new Uint8Array(w * h); for (let i = 0, j = 0; i < Y.length; i++, j += 4) Y[i] = (d[j] * 77 + d[j + 1] * 150 + d[j + 2] * 29) >> 8;
  const r = Math.max(8, Math.round(w / 60)); const col = new Uint32Array(w); const stride = (w + 7) >> 3; const bits = new Uint8Array(stride * h);
  const rowY = (y) => Math.max(0, Math.min(h - 1, y)) * w;
  for (let y = -r; y < r; y++) { const o = rowY(y); for (let x = 0; x < w; x++) col[x] += Y[o + x]; }
  for (let y = 0; y < h; y++) {
    const add = rowY(y + r), sub = rowY(y - r - 1); if (y >= 0) for (let x = 0; x < w; x++) col[x] += Y[add + x] - (y > 0 ? Y[sub + x] : 0);
    let sum = 0; const cx = (x) => col[Math.max(0, Math.min(w - 1, x))]; for (let x = -r; x <= r; x++) sum += cx(x);
    const k = (2 * r + 1) * (2 * r + (y > 0 ? 1 : 1));
    for (let x = 0; x < w; x++) {
      const white = Y[y * w + x] > sum / k * 0.86 || Y[y * w + x] > 225; if (white) bits[y * stride + (x >> 3)] |= 128 >> (x & 7);
      const v = white ? 255 : 0; const j = (y * w + x) * 4; d[j] = d[j + 1] = d[j + 2] = v;
      sum += cx(x + r + 1) - cx(x - r);
    }
  }
  g.putImageData(im, 0, 0);
  return { canvas: c, bits, w, h };
}
const deflate = async (b) => new Uint8Array(await new Response(new Blob([b]).stream().pipeThrough(new CompressionStream('deflate'))).arrayBuffer());

// Riquadro dell'originale sul vetro: lo sfondo è il colore dei bordi.
function findOriginal(im) {
  const k = Math.min(1, 260 / im.width); const w = Math.round(im.width * k), h = Math.round(im.height * k); const c = canvasOf(w, h); const g = c.getContext('2d', { willReadFrequently: true }); g.drawImage(im, 0, 0, w, h);
  const d = g.getImageData(0, 0, w, h).data; const edge = [[], [], []];
  for (let x = 1; x < w - 1; x++) for (const y of [1, h - 2]) for (let q = 0; q < 3; q++) edge[q].push(d[(y * w + x) * 4 + q]);
  for (let y = 1; y < h - 1; y++) for (let q = 0; q < 3; q++) edge[q].push(d[(y * w + w - 2) * 4 + q]);
  const bg = edge.map((a) => a.sort((p, q) => p - q)[a.length >> 1]); const cols = new Uint32Array(w), rows = new Uint32Array(h);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) { const i = (y * w + x) * 4; if (Math.max(Math.abs(d[i] - bg[0]), Math.abs(d[i + 1] - bg[1]), Math.abs(d[i + 2] - bg[2])) > 26) { cols[x]++; rows[y]++; } }
  const span = (a, min) => { let s = a.findIndex((v) => v > min), e = a.length - 1; while (e > s && a[e] <= min) e--; return s < 0 ? null : [s, e + 1]; };
  const X = span(cols, h * 0.012), Y = span(rows, w * 0.012);
  if (!X || !Y || X[1] - X[0] < w * 0.04 || Y[1] - Y[0] < h * 0.03) return null;
  const m = 1.5; return { x: Math.max(0, X[0] - m) / w, y: Math.max(0, Y[0] - m) / h, w: Math.min(w, X[1] - X[0] + 2 * m) / w, h: Math.min(h, Y[1] - Y[0] + 2 * m) / h };
}

async function scanDialog(d) {
  const feats = await features(); const canSplit = feats.includes('scan-split'); const all = feats.includes('feeder-all');
  const devs = S.devices || []; const printers = devs.filter((x) => x.online && isShared(x) && servicesOf(x).includes('print'));
  const own = () => { try { return JSON.parse(localStorage.getItem('lanusb-scan-profiles') || '[]'); } catch (e) { return []; } };
  const last = (() => { try { return JSON.parse(localStorage.getItem(`lanusb-scan:${d.key}`) || 'null'); } catch (e) { return null; } })();
  const caps = canSplit ? srv(`/devices/${enc(d.key)}/scan-caps?client=${enc(S.me.name)}`, { fresh: true }).catch(() => null) : Promise.resolve(null);
  let C = null; let area = null; let glass = null; let job = null; let closed = false; const pages = []; let drag = null; let from = -1;
  const opt = (name, list, sel) => `<select name="${name}">${list.map(([v, l]) => `<option value="${v}" ${v === sel ? 'selected' : ''}>${esc(l)}</option>`).join('')}</select>`;
  const done = dialog(`<h3>${L('Scansione', 'Scan')} · ${esc(d.name)}</h3>
    <div class="studio scan">
      <div class="st-left">
        <div class="chips" id="sc-prof" role="group" aria-label="${L('Profili', 'Profiles')}"></div>
        <div class="fields">
          <label class="field">${L('Originale', 'Original')} ${opt('source', [['flatbed', L('Piano (foto, documenti)', 'Flatbed (photos, documents)')], ['feeder', L('Alimentatore', 'Feeder')], ['transparency', L('Pellicola / diapositive', 'Film / slides')]], 'flatbed')}</label>
          <label class="field">${L('Risoluzione', 'Resolution')} ${opt('dpi', [75, 150, 200, 300, 600, 1200, 2400].map((x) => [String(x), x + ' dpi']), '300')}</label>
          <label class="field">${L('Colore', 'Colour')} ${opt('color', [['color', L('Colori', 'Colour')], ['gray', L('Grigi', 'Greyscale')], ['black_white', L('Bianco e nero', 'Black and white')]], 'color')}</label>
          <label class="field">${L('Formato', 'Format')} ${opt('format', [['jpeg', 'JPEG'], ['tiff', 'TIFF'], ['png', 'PNG'], ['pdf', 'PDF']], 'jpeg')}</label>
        </div>
        ${canSplit ? `<label class="check" id="sc-split"><input type="checkbox" name="split"> ${L('Più foto sul vetro: salvale separate e raddrizzate', 'Several photos on the glass: save them separately, straightened')}</label>
        <p class="meta" id="sc-tip" hidden>${L('Lascia almeno mezzo centimetro tra una foto e l’altra. Se hanno il bordo bianco, appoggia sopra un foglio scuro.', 'Leave at least half a centimetre between photos. If they have a white border, lay a dark sheet on top.')}</p>
        <label class="check" id="sc-deep" hidden><input type="checkbox" name="deep"> ${L('16 bit per colore (TIFF e PNG, file più grandi)', '16 bits per colour (TIFF and PNG, larger files)')}</label>` : ''}
        <label class="check" id="sc-duplex" hidden><input type="checkbox" name="duplex"> ${L('Fronte e retro', 'Both sides')}</label>
        <label class="check" id="sc-blank" hidden><input type="checkbox" name="skip_blank"> ${L('Scarta le pagine bianche', 'Skip blank pages')}</label>
        <label class="check"><input type="checkbox" name="autosave" checked> ${L('Salva subito ogni scansione nella cartella Download', 'Save each scan to the Downloads folder right away')}</label>
        <p class="meta" id="sc-caps">${canSplit ? L('Chiedo allo scanner le sue risoluzioni…', 'Asking the scanner for its resolutions…') : ''}</p>
        <div class="btns"><button class="btn" type="button" id="sc-save-prof">${L('Salva come profilo…', 'Save as profile…')}</button></div>
      </div>
      <div class="st-right">
        <div class="glass" id="sc-glass"><canvas id="sc-view" aria-label="${L('Vetro dello scanner: trascina per scegliere la zona', 'Scanner glass: drag to choose the area')}"></canvas><p class="meta" id="sc-hint">${L('Premi «Anteprima» per vedere il vetro e scegliere la zona da scansionare.', 'Press “Preview” to see the glass and choose the area to scan.')}</p><span class="beam" hidden></span></div>
        <div class="st-nav"><button class="btn" type="button" id="sc-prev">${L('Anteprima', 'Preview')}</button><button class="btn" type="button" id="sc-auto" hidden>${L('Trova l’originale', 'Find the original')}</button><button class="btn" type="button" id="sc-whole" hidden>${L('Tutto il vetro', 'Whole glass')}</button><span class="meta" id="sc-area"></span></div>
      </div>
    </div>
    <div id="sc-pages"></div>
    <p class="meta" id="sc-msg" role="status"></p>
    <div class="dlg-actions"><button class="btn" value="">${L('Chiudi', 'Close')}</button><button class="btn" type="button" id="sc-cancel" hidden>${L('Annulla la scansione', 'Cancel the scan')}</button><button class="btn p" type="button" id="sc-go">${L('Scansiona', 'Scan')}</button></div>`, { wide: true, cls: 'dlg-studio' });
  const form = $('#dlg-form'), el = form.elements, view = $('#sc-view'); const alive = () => !closed && document.contains(view) && $('#dlg').open;
  const msg = (t) => { if (alive()) $('#sc-msg').textContent = t; };

  // ---- profili
  function profiles() {
    const mine = own();
    $('#sc-prof').innerHTML = [...SCAN_PROFILES(), ...mine].filter((p) => !C || !C.known || !C.sources.length || C.sources.includes(p.s.source)).map((p) => `<button type="button" class="chip" data-p="${esc(p.id)}">${esc(p.name)}${p.mine ? `<i data-del="${esc(p.id)}" title="${L('Elimina il profilo', 'Delete the profile')}">×</i>` : ''}</button>`).join('');
    $('#sc-prof').querySelectorAll('[data-p]').forEach((b) => { b.onclick = (e) => {
      if (e.target.dataset.del) { localStorage.setItem('lanusb-scan-profiles', JSON.stringify(mine.filter((x) => x.id !== e.target.dataset.del))); profiles(); return; }
      apply([...SCAN_PROFILES(), ...mine].find((x) => x.id === b.dataset.p).s); $('#sc-prof').querySelectorAll('.chip').forEach((x) => x.classList.toggle('on', x === b));
    }; });
  }
  const setSel = (s, v) => { const o = [...s.options]; if (o.some((x) => x.value === String(v))) s.value = v; else if (s.name === 'dpi' && o.length) s.value = o.reduce((a, b) => (Math.abs(b.value - v) < Math.abs(a.value - v) ? b : a)).value; };
  let look = 'orig';
  function apply(s) {
    for (const n of ['source', 'dpi', 'color', 'format']) if (s[n] !== undefined) setSel(el[n], s[n]);
    for (const n of ['split', 'deep', 'duplex', 'skip_blank']) if (el[n]) el[n].checked = !!s[n];
    look = s.look || 'orig'; sync();
    if (s.deep && el.deep && !$('#sc-deep').hidden) el.deep.checked = true;
    drawPages();
  }
  const current = () => ({ source: el.source.value, dpi: +el.dpi.value, color: el.color.value, format: el.format.value, split: !!(el.split && el.split.checked), deep: !!(el.deep && el.deep.checked), duplex: el.duplex.checked, skip_blank: el.skip_blank.checked, look });
  $('#sc-save-prof').onclick = async () => { const name = ((await typed(L('Nome del profilo', 'Profile name'), '')) || '').trim().slice(0, 40); if (!name) return; localStorage.setItem('lanusb-scan-profiles', JSON.stringify([...own().filter((x) => x.name !== name), { id: 'p' + Date.now(), name, mine: true, s: current() }])); profiles(); };
  function sync() {
    const flat = el.source.value === 'flatbed', feed = el.source.value === 'feeder';
    if (el.split) {
      const can = flat && el.color.value !== 'black_white'; el.split.disabled = !can; if (!can) el.split.checked = false; $('#sc-tip').hidden = !el.split.checked;
      const deep = C && C.deep && ['tiff', 'png'].includes(el.format.value) && el.color.value !== 'black_white'; $('#sc-deep').hidden = !deep; if (!deep) el.deep.checked = false;
    }
    $('#sc-duplex').hidden = !(feed && all && (!C || !C.known || C.duplex)); if (!feed) el.duplex.checked = false;
    $('#sc-blank').hidden = !(feed && all); if (!feed) el.skip_blank.checked = false;
    $('#sc-prev').disabled = feed || !!job; if (feed && area) { area = null; } drawGlass();
  }
  form.addEventListener('change', sync);
  caps.then((c) => {
    if (!alive()) return; C = c;
    const note = $('#sc-caps');
    if (!c || !c.known) { if (canSplit) note.textContent = L('Lo scanner non ha detto che cosa sa fare: risoluzioni solite.', 'The scanner did not say what it can do: usual resolutions.'); profiles(); sync(); return; }
    const was = +el.dpi.value; el.dpi.innerHTML = c.resolutions.map((r) => `<option value="${r}">${r} dpi</option>`).join(''); setSel(el.dpi, was);
    if (c.sources.length) [...el.source.options].forEach((o) => { if (!c.sources.includes(o.value)) o.remove(); });
    note.textContent = L(`Scanner: fino a ${c.resolutions[c.resolutions.length - 1]} dpi, vetro ${Math.round(c.width_mm / 10)} × ${Math.round(c.height_mm / 10)} cm.`, `Scanner: up to ${c.resolutions[c.resolutions.length - 1]} dpi, glass ${Math.round(c.width_mm / 10)} × ${Math.round(c.height_mm / 10)} cm.`);
    profiles(); if (last) apply(last); else sync();
  });

  // ---- vetro: anteprima e zona
  const bed = () => (C && C.width_mm ? [C.width_mm, C.height_mm] : [215.9, 297]);
  function drawGlass() {
    if (!alive()) return; const [W, H] = bed(); const box = $('#sc-glass'); const k = Math.min((box.clientWidth - 20) / W, 400 / H); const dpr = Math.min(2, devicePixelRatio || 1);
    view.style.width = W * k + 'px'; view.style.height = H * k + 'px'; view.width = W * k * dpr; view.height = H * k * dpr; const g = view.getContext('2d'); g.scale(k * dpr, k * dpr);
    g.fillStyle = '#fbfbf8'; g.fillRect(0, 0, W, H); if (glass) g.drawImage(glass, 0, 0, W, H);
    $('#sc-hint').hidden = !!glass; $('#sc-auto').hidden = !glass; $('#sc-whole').hidden = !area;
    if (area) {
      g.fillStyle = 'rgba(0,0,0,.45)'; g.beginPath(); g.rect(0, 0, W, H); g.rect(area.x, area.y, area.w, area.h); g.fill('evenodd');
      g.strokeStyle = '#0a84ff'; g.lineWidth = 0.7; g.strokeRect(area.x, area.y, area.w, area.h); g.fillStyle = '#0a84ff';
      for (const [x, y] of corners()) { g.beginPath(); g.arc(x, y, 1.9, 0, 7); g.fill(); }
      const px = (v) => Math.round(v / 25.4 * el.dpi.value); $('#sc-area').textContent = `${area.w.toFixed(0)} × ${area.h.toFixed(0)} mm · ${px(area.w)} × ${px(area.h)} pixel`;
    } else $('#sc-area').textContent = '';
  }
  const corners = () => [[area.x, area.y], [area.x + area.w, area.y], [area.x + area.w, area.y + area.h], [area.x, area.y + area.h]];
  const pos = (e) => { const r = view.getBoundingClientRect(); const [W, H] = bed(); return [Math.max(0, Math.min(W, (e.clientX - r.left) / r.width * W)), Math.max(0, Math.min(H, (e.clientY - r.top) / r.height * H))]; };
  view.onpointerdown = (e) => {
    if (el.source.value === 'feeder') return; const p = pos(e); view.setPointerCapture(e.pointerId);
    const c = area ? corners().findIndex(([x, y]) => Math.hypot(x - p[0], y - p[1]) < 6) : -1;
    if (c >= 0) { const o = corners()[(c + 2) % 4]; drag = { o }; } else if (area && p[0] > area.x && p[0] < area.x + area.w && p[1] > area.y && p[1] < area.y + area.h) drag = { move: [p[0] - area.x, p[1] - area.y] }; else drag = { o: p, fresh: true };
  };
  view.onpointermove = (e) => {
    if (!drag) return; const p = pos(e); const [W, H] = bed();
    if (drag.move) { area.x = Math.max(0, Math.min(W - area.w, p[0] - drag.move[0])); area.y = Math.max(0, Math.min(H - area.h, p[1] - drag.move[1])); } else area = { x: Math.min(drag.o[0], p[0]), y: Math.min(drag.o[1], p[1]), w: Math.abs(p[0] - drag.o[0]), h: Math.abs(p[1] - drag.o[1]) };
    drawGlass();
  };
  view.onpointerup = view.onpointercancel = () => { if (area && (area.w < 5 || area.h < 5)) area = null; drag = null; drawGlass(); };
  $('#sc-whole').onclick = () => { area = null; drawGlass(); };
  const auto = () => { const r = glass && findOriginal(glass); const [W, H] = bed(); area = r ? { x: r.x * W, y: r.y * H, w: Math.min(W - r.x * W, r.w * W), h: Math.min(H - r.y * H, r.h * H) } : null; drawGlass(); return !!r; };
  $('#sc-auto').onclick = () => { if (!auto()) msg(L('Non trovo l’originale: trascina sul vetro per scegliere la zona.', 'I cannot find the original: drag on the glass to choose the area.')); };

  // ---- un lavoro dallo scanner, seguito fino alla fine
  async function run(settings) {
    const t0 = Date.now(); let asked = false; let moved = false;
    const v = await srv(`/devices/${enc(d.key)}/scan`, { method: 'POST', json: { client: S.me.name, settings } });
    job = v.id; $('#sc-go').disabled = true; $('#sc-prev').disabled = true; $('#sc-cancel').hidden = false;
    try {
      for (;;) {
        const j = await srv(`/jobs/${job}`, { fresh: true });
        if (!alive()) return null;
        if (j.state === 'done') return j;
        if (j.state === 'failed' || j.state === 'cancelled') throw new Error(j.error || L('scansione annullata', 'scan cancelled'));
        if (j.needs_confirm && !moved) {
          // Nessuna attesa: l'originale è quello appena messo. Dopo una coda
          // sul vetro potrebbe esserci quello di un altro: si chiede.
          if (Date.now() - t0 < 20000 || asked) { moved = true; await srv(`/jobs/${job}/confirm`, { method: 'POST' }).catch(() => {}); } else {
            msg(L('Tocca a te: metti l’originale sul vetro.', 'Your turn: place the original on the glass.'));
            const b = document.createElement('button'); b.className = 'btn p'; b.type = 'button'; b.textContent = L('Originale posizionato', 'Original placed'); $('#sc-msg').append(' ', b);
            await new Promise((ok) => { b.onclick = () => { asked = true; ok(); }; const t = setInterval(async () => { const k = await srv(`/jobs/${job}`, { fresh: true }).catch(() => null); if (!alive() || !k || !k.needs_confirm) { clearInterval(t); ok(); } }, 1500); });
            continue;
          }
        }
        $('#sc-glass').classList.toggle('scanning', j.state === 'running'); $('.beam').hidden = j.state !== 'running';
        msg(j.state === 'queued' ? L(`In coda${j.position ? `: sei il numero ${j.position}` : ''}…`, `Queued${j.position ? `: you are number ${j.position}` : ''}…`) : L(`Scansione in corso… ${Math.round((Date.now() - t0) / 1000)} s`, `Scanning… ${Math.round((Date.now() - t0) / 1000)} s`));
        await new Promise((r) => setTimeout(r, 400));
      }
    } finally {
      job = null; if (alive()) { $('#sc-go').disabled = false; $('#sc-cancel').hidden = true; $('#sc-glass').classList.remove('scanning'); $('.beam').hidden = true; sync(); }
    }
  }
  $('#sc-cancel').onclick = () => { if (job) srv(`/jobs/${job}`, { method: 'DELETE' }).catch((e) => msg(e.message)); };
  const bodyOf = (c, preview = false) => ({ source: c.source, dpi: c.dpi, color: c.color, bit_depth: c.color === 'black_white' ? 1 : c.deep ? 16 : 8, area: area && !preview && c.source !== 'feeder' && !c.split ? { x_mm: area.x, y_mm: area.y, w_mm: area.w, h_mm: area.h } : null, format: c.format, preview, split: c.split && !preview, duplex: c.duplex, skip_blank: c.skip_blank });
  $('#sc-prev').onclick = async () => {
    try {
      const j = await run(bodyOf({ ...current(), split: false, format: 'jpeg', deep: false, color: 'color' }, true)); if (!j) return;
      const r = await fetch(`/api/p/s/jobs/${enc(j.id)}/result?client=${enc(S.me.name)}`); if (!r.ok) throw new Error(L('anteprima non arrivata', 'preview did not arrive'));
      glass = await createImageBitmap(await r.blob()); auto(); msg(area ? L('Zona trovata: spostala o cambiala trascinando gli angoli.', 'Area found: move it or change it by dragging the corners.') : L('Trascina sul vetro per scegliere la zona, o scansiona tutto.', 'Drag on the glass to choose the area, or scan everything.'));
    } catch (e) { msg(e.message); }
  };
  $('#sc-go').onclick = async () => {
    const c = current(); localStorage.setItem(`lanusb-scan:${d.key}`, JSON.stringify(c));
    try {
      const j = await run(bodyOf(c)); if (!j) return;
      const n = Math.max(1, (j.files || []).length); const t = new Date();
      for (let i = 1; i <= n; i++) {
        msg(L(`Ricevo ${n > 1 ? `il file ${i} di ${n}` : 'il file'}…`, `Receiving ${n > 1 ? L(`il file ${i} di ${n}`, `file ${i} of ${n}`) : L('il file', 'the file')}…`));
        const r = await fetch(`/api/p/s/jobs/${enc(j.id)}/result/${i}?client=${enc(S.me.name)}`); if (!r.ok) throw new Error(L('file non arrivato: lo trovi in «Attività e code»', 'file did not arrive: find it in “Activity and queues”'));
        const blob = await r.blob(); if (!alive()) return; const ext = { jpeg: 'jpg', tiff: 'tif', png: 'png', pdf: 'pdf' }[c.format];
        const p = { blob, url: URL.createObjectURL(blob), dpi: c.dpi, rot: 0, name: `${L('scansione', 'scan')} ${t.toLocaleString(LOC).replace(/[/:]/g, '-').replace(',', '')}${n > 1 ? ' ' + i : ''}.${ext}`, view: ['jpeg', 'png'].includes(c.format), ext };
        pages.push(p); if (el.autosave.checked) downloadUrl(p.url, p.name);
      }
      msg(n > 1 ? L(`${n} file pronti`, `${n} files ready`) + (el.autosave.checked ? L(', salvati in Download', ', saved in Downloads') : '') : L('Scansione pronta', 'Scan ready') + (el.autosave.checked ? L(' e salvata in Download. Metti il prossimo originale e premi di nuovo «Scansiona» per aggiungerlo.', ' and saved in Downloads. Place the next original and press “Scan” again to add it.') : ''));
      drawPages();
    } catch (e) { msg(e.message); }
  };

  // ---- pagine raccolte
  const usable = () => pages.filter((p) => p.view);
  function drawPages() {
    const box = $('#sc-pages'); if (!box) return; const n = usable().length;
    if (!pages.length) { box.innerHTML = ''; return; }
    box.innerHTML = `<div class="pg-head"><b>${L(`Scansioni (${pages.length})`, `Scans (${pages.length})`)}</b>
      <label class="meta">${L('Aspetto', 'Look')} <select id="pg-look"><option value="orig">${L('Come sono', 'As they are')}</option><option value="doc">${L('Documento: carta bianca', 'Document: white paper')}</option><option value="bw">${L('Bianco e nero (PDF leggero)', 'Black and white (small PDF)')}</option></select></label>
      <span class="grow"></span>${n ? `<button class="btn p" type="button" id="pg-pdf">${L(`Crea PDF (${n} ${n === 1 ? 'pagina' : 'pagine'})`, `Create PDF (${n} page${n === 1 ? '' : 's'})`)}</button>` : ''}
      ${n && printers.length ? `<button class="btn" type="button" id="pg-print" title="${L('Come una fotocopiatrice: dallo scanner alla stampante', 'Like a copier: from the scanner to the printer')}">${L('Fotocopia…', 'Copy…')}</button>` : ''}<button class="btn" type="button" id="pg-clear">${L('Svuota', 'Clear')}</button></div>
      <div class="shots">${pages.map((p, i) => `<figure class="shot pg" draggable="true" data-i="${i}">${p.view ? `<img src="${p.url}" alt="${esc(p.name)}" style="transform:rotate(${p.rot}deg)" draggable="false">` : `<div class="st-raw">${p.ext.toUpperCase()}</div>`}<figcaption><b>${i + 1}</b>${p.view ? `<button type="button" class="lnk" data-r title="${L('Gira', 'Rotate')}">↻</button>` : ''}<button type="button" class="lnk" data-s>${L('Salva', 'Save')}</button><button type="button" class="lnk" data-x title="${L('Togli', 'Remove')}">×</button></figcaption></figure>`).join('')}</div>`;
    $('#pg-look').value = look; $('#pg-look').onchange = (e) => { look = e.target.value; };
    $('#pg-clear').onclick = () => { pages.splice(0).forEach((p) => URL.revokeObjectURL(p.url)); drawPages(); };
    if ($('#pg-pdf')) $('#pg-pdf').onclick = pdf; if ($('#pg-print')) $('#pg-print').onclick = copy;
    box.querySelectorAll('.pg').forEach((f) => {
      const i = +f.dataset.i, p = pages[i];
      f.onclick = (e) => { const b = e.target.closest('button'); if (!b) return; if (b.hasAttribute('data-x')) { URL.revokeObjectURL(p.url); pages.splice(i, 1); drawPages(); } else if (b.hasAttribute('data-r')) { p.rot = (p.rot + 90) % 360; f.querySelector('img').style.transform = `rotate(${p.rot}deg)`; } else saveOne(p); };
      f.ondragstart = () => { from = i; }; f.ondragover = (e) => { e.preventDefault(); f.classList.add('into'); }; f.ondragleave = () => f.classList.remove('into');
      f.ondrop = (e) => { e.preventDefault(); if (from >= 0 && from !== i) { const [x] = pages.splice(from, 1); pages.splice(i, 0, x); } from = -1; drawPages(); };
    });
  }
  async function turned(p, c) { if (!p.rot && !c) return p.blob; let src = c; if (!src) { const b = await createImageBitmap(p.blob); src = b; } const s = p.rot % 180 ? [src.height, src.width] : [src.width, src.height]; const o = canvasOf(...s); const g = o.getContext('2d'); g.translate(s[0] / 2, s[1] / 2); g.rotate(p.rot * Math.PI / 180); g.drawImage(src, -src.width / 2, -src.height / 2); return blobOf(o, 'image/jpeg', 0.93); }
  async function saveOne(p) { try { const b = p.rot ? await turned(p) : p.blob; const u = URL.createObjectURL(b); downloadUrl(u, p.rot ? p.name.replace(/\.[^.]+$/, '.jpg') : p.name); setTimeout(() => URL.revokeObjectURL(u), 60000); } catch (e) { msg(e.message); } }
  async function pdf() {
    const list = usable(); $('#pg-pdf').disabled = true;
    try {
      const out = [];
      for (const [i, p] of list.entries()) {
        msg(L(`PDF: pagina ${i + 1} di ${list.length}…`, `PDF: page ${i + 1} of ${list.length}…`));
        if (look === 'bw') { const r = await pageLook(p.blob, 'bw'); out.push({ bits: await deflate(r.bits), w: r.w, h: r.h, dpi: p.dpi, rot: p.rot }); } else {
          const b = look === 'doc' ? await blobOf((await pageLook(p.blob, 'doc')).canvas, 'image/jpeg', 0.82) : p.ext === 'jpg' ? p.blob : await turned({ ...p, rot: 0 }, await createImageBitmap(p.blob));
          out.push({ jpeg: new Uint8Array(await b.arrayBuffer()), dpi: p.dpi, rot: p.rot });
        }
      }
      const name = fixName(((await typed(L('Nome del PDF', 'PDF name'), list[0].name.replace(/\.[^.]+$/, ''))) || '').trim()); if (!name) { msg(''); return; }
      const file = makePdf(out, name); const u = URL.createObjectURL(file); downloadUrl(u, name + '.pdf'); setTimeout(() => URL.revokeObjectURL(u), 60000); msg(L(`PDF salvato in Download: ${list.length} pagine, ${size(file.size)}`, `PDF saved in Downloads: ${list.length} pages, ${size(file.size)}`));
    } catch (e) { msg(L('PDF non creato: ', 'PDF not created: ') + e.message); } finally { if ($('#pg-pdf')) $('#pg-pdf').disabled = false; }
  }
  let next = null;
  async function copy() {
    try {
      const files = []; for (const p of usable()) files.push(new File([await turned(p, look === 'orig' ? null : (await pageLook(p.blob, look)).canvas)], p.name.replace(/\.[^.]+$/, '.jpg'), { type: 'image/jpeg' }));
      let to = printers[0];
      if (printers.length > 1) { const n = parseInt((await typed(L('Su quale stampante?\n', 'Which printer?\n') + printers.map((x, i) => `${i + 1}. ${x.name}`).join('\n'), '1')), 10); to = printers[n - 1]; if (!to) return; }
      next = () => printStudio(to, files); closeDialog('copy');
    } catch (e) { msg(e.message); }
  }
  profiles(); if (last && !canSplit) apply(last); sync(); requestAnimationFrame(drawGlass);
  await done; closed = true;
  const kept = job; if (kept) toast(L('La scansione continua: la trovi in «Attività e code».', 'The scan goes on: find it in “Activity and queues”.'));
  pages.forEach((p) => URL.revokeObjectURL(p.url)); if (glass) glass.close();
  form.removeEventListener('change', sync);
  if (next) return next();
}
