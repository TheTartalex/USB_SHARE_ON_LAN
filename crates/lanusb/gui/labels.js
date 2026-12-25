// LanUSB · Etichette: testo, codici a barre e QR, anche in serie da una
// tabella. Le barre cadono sempre su punti interi della stampante.
'use strict';

const LABEL_SIZES = () => [['62x29', '62 × 29 mm'], ['57x32', '57 × 32 mm'], ['50x30', '50 × 30 mm'], ['40x30', '40 × 30 mm'], ['89x36', '89 × 36 mm'], ['100x150', L('100 × 150 mm (spedizioni)', '100 × 150 mm (shipping)')], ['x', L('Altra misura…', 'Other size…')]];
// Fogli A4 di etichette adesive: colonne, righe, misura, primo angolo, passo.
const LABEL_SHEETS = () => [['', L('Una per volta (stampante di etichette)', 'One at a time (label printer)')],
  ['a24', L('Foglio A4, 24 da 70 × 37', 'A4 sheet, 24 of 70 × 37'), 3, 8, 70, 37, 0, 0.5, 70, 37], ['a21', L('Foglio A4, 21 da 63,5 × 38,1', 'A4 sheet, 21 of 63.5 × 38.1'), 3, 7, 63.5, 38.1, 7.2, 15.15, 66, 38.1],
  ['a14', L('Foglio A4, 14 da 99,1 × 38,1', 'A4 sheet, 14 of 99.1 × 38.1'), 2, 7, 99.1, 38.1, 4.65, 15.15, 101.6, 38.1], ['a65', L('Foglio A4, 65 da 38,1 × 21,2', 'A4 sheet, 65 of 38.1 × 21.2'), 5, 13, 38.1, 21.2, 4.75, 10.7, 40.6, 21.2]];

// ------------------------------------------------------------ codici a barre

const C128 = '212222222122222221121223121322131222122213122312132212221213221312231212112232122132122231113222123122123221223211221132221231213212223112312131311222321122321221312212322112322211212123212321232121111323131123131321112313132113132311211313231113231311112133112331132131113123113321133121313121211331231131213113213311213131311123311321331121312113312311332111314111221411431111111224111422121124121421141122141221112214112412122114122411142112142211241211221114413111241112134111111242121142121241114212124112124211411212421112421211212141214121412121111143111341131141114113114311411113411311113141114131311141411131211412211214211232'.match(/.{6}/g).concat('2331112');
/** Moduli (stringa di 0 e 1) di un Code 128; `null` se non si può scrivere. */
function code128(s) {
  if (!s || /[^\x20-\x7e]/.test(s)) return null;
  const v = []; let set = '', i = 0;
  const run = (p) => { let n = 0; while (/\d/.test(s[p + n] || '')) n++; return n; };
  while (i < s.length) {
    const n = run(i);
    // Le cifre a coppie occupano metà: conviene da 4 in su ai lati, 6 in mezzo.
    if (set !== 'C' && n >= 2 && (n === s.length || n >= (i === 0 || i + n === s.length ? 4 : 6))) {
      if (n % 2 && set === '') { v.push(104, s.charCodeAt(i) - 32); set = 'B'; i++; }
      else if (n % 2) { v.push(s.charCodeAt(i) - 32); i++; }
      v.push(set === '' ? 105 : 99); set = 'C';
    } else if (set !== 'C' && set !== 'B') { v.push(104); set = 'B'; }
    if (set === 'C') { if (run(i) >= 2) { v.push(+s.substr(i, 2)); i += 2; continue; } v.push(100); set = 'B'; }
    v.push(s.charCodeAt(i++) - 32);
  }
  v.push(v.reduce((a, x, k) => a + x * Math.max(1, k), 0) % 103, 106);
  return v.map((x) => [...C128[x]].map((w, k) => (k % 2 ? '0' : '1').repeat(+w)).join('')).join('');
}
/** EAN-13 o EAN-8; la cifra di controllo si aggiunge o si verifica. */
function ean(s) {
  s = s.replace(/[\s-]/g, ''); if (!/^\d+$/.test(s)) return null;
  const chk = (d) => (10 - [...d].reverse().reduce((a, x, i) => a + +x * (i % 2 ? 1 : 3), 0) % 10) % 10;
  if (s.length === 12 || s.length === 7) s += chk(s);
  if ((s.length !== 13 && s.length !== 8) || +s.slice(-1) !== chk(s.slice(0, -1))) return null;
  const A = ['0001101', '0011001', '0010011', '0111101', '0100011', '0110001', '0101111', '0111011', '0110111', '0001011'], inv = (x) => x.replace(/./g, (c) => 1 - c), rev = (x) => [...x].reverse().join('');
  const eight = s.length === 8, par = eight ? 'AAAA' : 'A' + ['AAAAA', 'ABABB', 'ABBAB', 'ABBBA', 'BAABB', 'BBAAB', 'BBBAA', 'BABAB', 'BABBA', 'BBABA'][s[0]], d = eight ? s : s.slice(1), h = d.length / 2;
  const bits = '101' + [...d.slice(0, h)].map((c, i) => (par[i] === 'A' ? A[c] : rev(inv(A[c])))).join('') + '01010' + [...d.slice(h)].map((c) => inv(A[c])).join('') + '101';
  return { bits, text: eight ? s : `${s[0]} ${s.slice(1, 7)} ${s.slice(7)}` };
}

// ------------------------------------------------------------ tabella

/** Righe di una tabella incollata (Excel, CSV): prima riga i nomi. */
function labelTable(txt) {
  const first = txt.split(/\r?\n/, 1)[0] || '', sep = first.includes('\t') ? '\t' : (first.match(/;/g) || []).length >= (first.match(/,/g) || []).length && first.includes(';') ? ';' : first.includes(',') ? ',' : '\t';
  const rows = [[]]; let cell = '', q = false;
  for (let i = 0; i < txt.length; i++) {
    const c = txt[i];
    if (q) { if (c === '"' && txt[i + 1] === '"') { cell += '"'; i++; } else if (c === '"') q = false; else cell += c; }
    else if (c === '"' && !cell) q = true; else if (c === sep) { rows[rows.length - 1].push(cell); cell = ''; }
    else if (c === '\n') { rows[rows.length - 1].push(cell); cell = ''; rows.push([]); } else if (c !== '\r') cell += c;
  }
  rows[rows.length - 1].push(cell);
  const r = rows.map((x) => x.map((v) => v.trim())).filter((x) => x.some(Boolean));
  return { names: (r[0] || []).map((n) => n.toLowerCase()), rows: r.slice(1) };
}
/** Riempie i segnaposto: {colonna}, {n}, {n:4}, {data}. */
function labelFill(t, names, row, n) {
  return t.replace(/\{([^{}]+)\}/g, (m, k) => { const [a, w] = k.trim().toLowerCase().split(':'); if (a === 'n') return String(n).padStart(Math.min(12, +w || 0), '0'); if (['data', 'date', 'datum', 'fecha'].includes(a)) return new Date().toLocaleDateString(LOC); const i = names.indexOf(k.trim().toLowerCase()); return i >= 0 ? row[i] || '' : m; });
}

async function pageLabels(main, arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  S.devices = await srv('/devices').then((r) => r.devices || r); if (!alive()) return;
  const prs = S.devices.filter((d) => d.online && isShared(d) && servicesOf(d).includes('print'));
  const c = { printer: '', media: '', size: '62x29', w: 62, h: 29, sheet: '', text: L('{nome}\n{prezzo}', '{name}\n{price}'), code: 'qr', value: L('{codice}', '{code}'), show: true, border: false, align: 'left', dpi: 300, serie: 'table', table: L('nome\tprezzo\tcodice\nCornice noce 20x30\t€ 18,90\tCOR-2030\nAlbum 30 foto\t€ 24,50\tALB-0030\nStampa 30x40\t€ 12,00\tSTA-3040', 'name\tprice\tcode\nWalnut frame 8x12\t€ 18.90\tFRA-2030\nAlbum, 30 photos\t€ 24.50\tALB-0030\n12x16 print\t€ 12.00\tPRI-3040'), from: 1, count: 10, copies: 1, skip: 0, ...jsonOf('lanusb-labels', {}) };
  if (arg && prs.some((d) => d.key === arg)) c.printer = arg; if (!prs.some((d) => d.key === c.printer)) c.printer = (prs[0] || {}).key || '';
  const opt = (l, v) => l.map(([k, t]) => `<option value="${esc(k)}" ${String(k) === String(v) ? 'selected' : ''}>${esc(t)}</option>`).join('');
  const chk = (n, t) => `<label class="chk"><input type="checkbox" name="${n}" ${c[n] ? 'checked' : ''}> ${t}</label>`, num = (n, t, a, b, s = 1) => `<label class="field">${t} <input type="number" name="${n}" min="${a}" max="${b}" step="${s}" value="${c[n]}"></label>`;
  main.innerHTML = `<div class="head"><div><h1>${L('Etichette', 'Labels')}</h1><p class="sub">${L('Prezzi, scaffali, spedizioni: testo, codici a barre e QR, una per una o tutte insieme da una tabella.', 'Prices, shelves, shipping: text, barcodes and QR codes, one by one or all together from a table.')}</p></div>
    <div class="actions"><button class="btn" type="button" id="la-pdf">${L('Salva in PDF', 'Save as PDF')}</button><button class="btn p" type="button" id="la-go" ${prs.length ? '' : 'disabled'}>${L('Stampa', 'Print')}</button></div></div>
    <form class="booth-f" id="la-f"><section class="card">
      <h2>${L('Etichetta', 'Label')}</h2><div class="fields">
        <label class="field">${L('Su cosa', 'On what')} <select name="sheet">${opt(LABEL_SHEETS(), c.sheet)}</select></label>
        <label class="field" data-one>${L('Misura', 'Size')} <select name="size">${opt(LABEL_SIZES(), c.size)}</select></label><span data-x>${num('w', L('Larghezza mm', 'Width mm'), 10, 300, 0.5)}</span><span data-x>${num('h', L('Altezza mm', 'Height mm'), 8, 420, 0.5)}</span>
        <span data-sh>${num('skip', L('Etichette già usate sul primo foglio', 'Labels already used on the first sheet'), 0, 64)}</span></div>
      <label class="field">${L('Testo (la prima riga è più grande)', 'Text (the first line is bigger)')} <textarea name="text" rows="3">${esc(c.text)}</textarea></label>
      <div class="fields"><label class="field">${L('Codice', 'Code')} <select name="code">${opt([['', L('Nessuno', 'None')], ['qr', 'QR'], ['128', L('Code 128 (lettere e numeri)', 'Code 128 (letters and digits)')], ['ean', 'EAN-13 / EAN-8']], c.code)}</select></label>
        <label class="field" data-code>${L('Contenuto del codice', 'Code content')} <input type="text" name="value" value="${esc(c.value)}"></label>
        <label class="field">${L('Allineamento', 'Alignment')} <select name="align">${opt([['left', L('A sinistra', 'Left')], ['center', L('Al centro', 'Centre')]], c.align)}</select></label></div>
      <span data-code>${chk('show', L('Scrivi anche il codice in chiaro', 'Also write the code in plain text'))}</span>${chk('border', L('Bordo sottile', 'Thin border'))}
      <h2>${L('Quante', 'How many')}</h2>
      <div class="seg la-seg" role="radiogroup" aria-label="${L('Quante', 'How many')}">${[['table', L('Da una tabella', 'From a table')], ['count', L('Numerate', 'Numbered')]].map(([v, t]) => `<label><input type="radio" name="serie" value="${v}" ${c.serie === v ? 'checked' : ''}><span>${t}</span></label>`).join('')}</div>
      <div data-table><label class="field">${L('Incolla da Excel o trascina qui un CSV: la prima riga dà i nomi da usare tra graffe', 'Paste from Excel or drop a CSV here: the first row gives the names to use in braces')} <textarea name="table" rows="6" spellcheck="false" wrap="off">${esc(c.table)}</textarea></label><p class="meta" id="la-names"></p></div>
      <div class="fields" data-count>${num('from', L('Da', 'From'), 0, 99999999)}${num('count', L('Quante', 'How many'), 1, 2000)}</div>
      <div class="fields">${num('copies', L('Copie di ognuna', 'Copies of each'), 1, 500)}
        <label class="field">${L('Stampante', 'Printer')} <select name="printer">${prs.length ? opt(prs.map((d) => [d.key, d.name]), c.printer) : `<option value="">${L('nessuna condivisa', 'none shared')}</option>`}</select></label>
        <label class="field">${L('Carta', 'Paper')} <select name="media"></select></label><label class="field">${L('Punti per pollice', 'Dots per inch')} <select name="dpi">${opt([[203, L('203 (termiche)', '203 (thermal)')], [300, '300'], [600, '600']], c.dpi)}</select></label></div>
      <p class="meta" id="la-tip"></p></section>
      <section class="card booth-p"><h2>${L('Anteprima', 'Preview')}</h2><div id="la-prev"></div><div class="la-pg"><button type="button" class="btn" id="la-back" aria-label="${L('Precedente', 'Previous')}">‹</button><span class="meta" id="la-page"></span><button type="button" class="btn" id="la-next" aria-label="${L('Successiva', 'Next')}">›</button></div><p class="bad" id="la-err" role="status"></p></section></form>`;
  const form = $('#la-f'), el = form.elements; const qr = new Map(); let page = 0, busy = false, turn = 0;
  const sheet = () => LABEL_SHEETS().find((s) => s[0] === c.sheet) || LABEL_SHEETS()[0];
  const dims = () => { const s = sheet(); if (s[0]) return [s[4], s[5]]; if (c.size === 'x') return [+c.w || 62, +c.h || 29]; return c.size.split('x').map(Number); };
  /** Tutte le etichette: { lines, code }. */
  function items() {
    const out = [], one = (names, row, n) => { let k = c.copies; const q = names.findIndex((x) => ['copie', 'copies', 'kopien', 'copias', 'cópias', 'kopieën', 'kopie', 'qta', 'qtà', 'quantità', 'qty', 'quantity', 'anzahl', 'menge', 'quantité', 'cantidad', 'quantidade', 'aantal', 'ilość'].includes(x)); if (q >= 0 && row[q] !== undefined && row[q] !== '') k = Math.max(0, Math.min(500, parseInt(row[q], 10) || 0)) * c.copies; const it = { lines: labelFill(c.text, names, row, n).split('\n').map((x) => x.trimEnd()), code: c.code ? labelFill(c.value, names, row, n).trim() : '', k }; if (k) out.push(it); };
    if (c.serie === 'count') for (let i = 0; i < Math.min(2000, c.count); i++) one([], [], +c.from + i);
    else { const t = labelTable(c.table); t.rows.slice(0, 5000).forEach((r, i) => one(t.names, r, i + 1)); }
    return out;
  }
  async function needQr(list) {
    const miss = [...new Set(list.map((x) => x.code).filter((x) => x && !qr.has(x)))]; if (c.code !== 'qr') return;
    for (let i = 0; i < miss.length; i += 200) { const part = miss.slice(i, i + 200); const r = await call('/api/qr', { method: 'POST', json: part }); part.forEach((t, j) => qr.set(t, r[j])); }
  }
  /** Disegna un'etichetta in un riquadro di punti interi. Restituisce l'errore, se c'è. */
  function draw(g, it, x, y, W, H, k) {
    const m = Math.round(Math.min(W, H) * 0.06), F = '"Segoe UI", system-ui, sans-serif'; let err = '';
    g.save(); g.beginPath(); g.rect(x, y, W, H); g.clip(); g.fillStyle = '#000'; g.imageSmoothingEnabled = false;
    if (c.border) { g.lineWidth = Math.max(1, Math.round(k * 0.2)); g.strokeStyle = '#000'; g.strokeRect(x + g.lineWidth / 2 + 1, y + g.lineWidth / 2 + 1, W - g.lineWidth - 2, H - g.lineWidth - 2); }
    let bx = x + m, by = y + m, bw = W - 2 * m, bh = H - 2 * m; const lines = it.lines.some((l) => l) ? it.lines : [];
    const plain = (t, cx, cy, w, h) => { const f = (z) => `${z}px ui-monospace, Consolas, monospace`; g.font = f(h); g.font = f(Math.floor(h * Math.min(1, w / Math.max(1, g.measureText(t).width)))); g.textAlign = 'center'; g.textBaseline = 'bottom'; g.fillText(t, cx, cy); };
    if (c.code === 'qr' && it.code) {
      const q = qr.get(it.code);
      if (!q) err = L(`Troppo lungo per un QR: ${it.code.slice(0, 40)}…`, `Too long for a QR code: ${it.code.slice(0, 40)}…`);
      else {
        const side = lines.length && bw > bh * 1.25, th = c.show ? Math.round(Math.min(bh, bw) * 0.13) : 0, room = side || !lines.length ? Math.min(bh - th, bw) : Math.min(bw, bh * 0.62 - th);
        // Due moduli di margine bianco: il resto lo dà il bordo dell'etichetta.
        const z = Math.floor(room / (q.n + 2)); if (z < 1) err = L('Etichetta troppo piccola per questo QR', 'Label too small for this QR code'); const s = z * q.n, ox = Math.round(side || (lines.length && c.align === 'left' && !(bh > bw)) ? bx + z : x + (W - s) / 2), oy = Math.round(side || !lines.length ? y + (H - s - th) / 2 : y + H - m - th - s);
        for (let j = 0; j < q.n; j++) for (let i = 0; i < q.n; i++) if (q.bits[j * q.n + i] === '1') g.fillRect(ox + i * z, oy + j * z, z, z);
        if (th) plain(it.code, ox + s / 2, oy + s + th, s, Math.round(th * 0.8));
        if (side) { bx = ox + s + z * 2; bw = x + W - m - bx; } else bh = oy - by - z;
      }
    } else if (c.code && it.code) {
      const e = c.code === 'ean' ? ean(it.code) : null, bits = c.code === 'ean' ? e && e.bits : code128(it.code);
      if (!bits) err = c.code === 'ean' ? L(`Non è un EAN valido: ${it.code}`, `Not a valid EAN: ${it.code}`) : L(`Code 128 accetta solo lettere senza accenti, numeri e segni: ${it.code}`, `Code 128 only takes unaccented letters, digits and signs: ${it.code}`);
      else {
        const quiet = 20, z = Math.min(Math.floor(W / (bits.length + quiet)), Math.max(2, Math.round(k * 0.5)));
        if (z < 1 || z / k < 0.16) err = L(`Codice troppo lungo per questa etichetta: ${it.code}`, `Code too long for this label: ${it.code}`);
        const zz = Math.max(1, z), w = bits.length * zz, h = Math.round(lines.length ? bh * 0.42 : bh * (c.show ? 0.8 : 1)), th = c.show ? Math.round(Math.min(bh * 0.15, k * 3.6)) : 0, ox = Math.round(x + (W - w) / 2), oy = Math.round(y + H - m - th - h);
        for (let i = 0; i < bits.length; i++) if (bits[i] === '1') g.fillRect(ox + i * zz, oy, zz, h);
        if (th) plain(e ? e.text : it.code, x + W / 2, y + H - m * 0.6, bw, Math.round(th * 0.95));
        bh = oy - by - Math.round(k * 0.8);
      }
    }
    if (lines.length && bw > 4 && bh > 4) {
      const wt = lines.map((_, i) => (i ? 1 : 1.35)), unit = Math.min(bh / wt.reduce((p, q) => p + q * 1.18, 0), k * 9), font = (z, i) => `${i ? 400 : 700} ${z}px ${F}`;
      // Prima le misure vere, poi il blocco al centro dello spazio.
      const zs = lines.map((t, i) => { const z = unit * wt[i]; g.font = font(z, i); return Math.max(4, z * Math.min(1, bw / Math.max(1, g.measureText(t).width))); });
      let ty = by + Math.max(0, (bh - zs.reduce((p, q) => p + q * 1.18, 0)) / 2); g.textAlign = c.align; g.textBaseline = 'top';
      lines.forEach((t, i) => { g.font = font(zs[i], i); g.fillText(t, c.align === 'center' ? bx + bw / 2 : bx, ty); ty += zs[i] * 1.18; });
    }
    g.restore(); return err;
  }
  /** Pagine: gruppi di etichette, con quante copie della pagina. */
  function pages(list) {
    const s = sheet(); if (!s[0]) return list.map((it) => ({ its: [it], k: it.k }));
    const per = s[2] * s[3], flat = Array(Math.max(0, Math.min(per - 1, +c.skip || 0))).fill(null).concat(list.flatMap((it) => Array(it.k).fill(it))), out = []; if (flat.every((x) => !x)) return out;
    for (let i = 0; i < flat.length; i += per) out.push({ its: flat.slice(i, i + per), k: 1 }); return out;
  }
  function render(p, dpi) {
    const s = sheet(), k = dpi / 25.4, [lw, lh] = dims(), cv = canvasOf(Math.round((s[0] ? 210 : lw) * k), Math.round((s[0] ? 297 : lh) * k)), g = cv.getContext('2d'); g.fillStyle = '#fff'; g.fillRect(0, 0, cv.width, cv.height); let err = '';
    p.its.forEach((it, i) => { if (!it) return; const e = s[0] ? draw(g, it, Math.round((s[6] + (i % s[2]) * s[8]) * k), Math.round((s[7] + Math.floor(i / s[2]) * s[9]) * k), Math.round(lw * k), Math.round(lh * k), k) : draw(g, it, 0, 0, cv.width, cv.height, k); err = err || e; });
    return { cv, err };
  }
  let list = [], pg = [];
  async function show() {
    const me = ++turn; form.querySelectorAll('[data-one]').forEach((x) => (x.hidden = !!c.sheet)); form.querySelectorAll('[data-x]').forEach((x) => (x.hidden = !!c.sheet || c.size !== 'x')); form.querySelectorAll('[data-sh]').forEach((x) => (x.hidden = !c.sheet)); form.querySelectorAll('[data-code]').forEach((x) => (x.hidden = !c.code)); form.querySelectorAll('[data-table]').forEach((x) => (x.hidden = c.serie !== 'table')); form.querySelectorAll('[data-count]').forEach((x) => (x.hidden = c.serie !== 'count'));
    const t = labelTable(c.table); $('#la-names').innerHTML = `${t.names.filter(Boolean).map((n) => `<code>{${esc(n)}}</code>`).join(' ')} ${L('e sempre', 'and always')} <code>{n:4}</code> <code>{${L('data', 'date')}}</code>. ${L('Una colonna «copie» dice quante stamparne.', 'A “copies” column says how many to print.')}`;
    list = items(); pg = pages(list); page = Math.max(0, Math.min(page, pg.length - 1)); const p = pg[page]; const tot = list.reduce((a, x) => a + x.k, 0);
    $('#la-page').textContent = pg.length ? `${page + 1} / ${pg.length}` : ''; $('#la-back').disabled = page <= 0; $('#la-next').disabled = page >= pg.length - 1; $('#la-go').disabled = busy || !pg.length || !c.printer; $('#la-pdf').disabled = busy || !pg.length;
    $('#la-tip').textContent = pg.length ? L(`${num0(tot)} etichette${c.sheet ? ` su ${num0(pg.length)} fogli` : ''}.`, `${num0(tot)} labels${c.sheet ? ` on ${num0(pg.length)} sheets` : ''}.`) + (c.sheet ? L(' Stampa in dimensioni reali, senza adattare alla pagina.', ' Print at actual size, without fitting to the page.') : '') : L('Nessuna etichetta: aggiungi righe alla tabella.', 'No labels: add rows to the table.');
    if (!p) { $('#la-prev').innerHTML = ''; $('#la-err').textContent = ''; return; }
    try { await needQr(p.its.filter(Boolean)); } catch (e) { if (alive()) $('#la-err').textContent = e.message; return; }
    if (me !== turn || !alive()) return; const r = render(p, +c.dpi); r.cv.className = 'la-cv'; $('#la-prev').replaceChildren(r.cv); $('#la-err').textContent = r.err;
  }
  const num0 = (n) => n.toLocaleString(LOC);
  /** Tutte le pagine, con la prima riga sbagliata segnalata prima di stampare. */
  async function check() { await needQr(list); if (c.code) for (let i = 0; i < pg.length; i++) { const { err } = render(pg[i], +c.dpi); if (err) { page = i; await show(); throw new Error(err); } if (i % 20 === 19) await new Promise((ok) => setTimeout(ok)); } }
  async function work(btn, f) { if (busy) return; busy = true; const t = btn.textContent; btn.disabled = true; try { await f((x) => { btn.textContent = x; }); } catch (e) { toast(e.message, true); } busy = false; if (!alive()) return; btn.textContent = t; show(); }
  $('#la-go').onclick = (e) => work(e.target, async (say) => {
    await check(); const tot = pg.length; if (tot > 60 && !(await sure(L(`Sono ${num0(tot)} stampe separate: vanno in coda una dopo l'altra. Procedere?`, `That is ${num0(tot)} separate prints, queued one after the other. Go ahead?`)))) return;
    for (let i = 0; i < tot; i++) {
      if (!alive()) return; say(`${i + 1} / ${tot}…`); const b = await blobOf(render(pg[i], +c.dpi).cv, 'image/png');
      await srv(`/devices/${enc(c.printer)}/print?client=${enc(S.me.name)}&name=${enc(`${L('etichette', 'labels')}-${i + 1}.png`)}&settings=${enc(JSON.stringify({ copies: pg[i].k, media: c.media || null, fit: 'fit' }))}`, { method: 'POST', body: b, headers: { 'content-type': 'application/octet-stream' } }).catch((x) => { throw new Error(x.message + (i ? L(` (le prime ${i} sono già in coda)`, ` (the first ${i} are already queued)`) : '')); });
    }
    toast(L('Etichette in coda di stampa', 'Labels queued for printing'));
  });
  $('#la-pdf').onclick = (e) => work(e.target, async (say) => {
    await check(); const out = []; for (let i = 0; i < pg.length; i++) { say(`${i + 1} / ${pg.length}…`); const { cv } = render(pg[i], +c.dpi), d = cv.getContext('2d').getImageData(0, 0, cv.width, cv.height).data, st = Math.ceil(cv.width / 8), bits = new Uint8Array(st * cv.height).fill(255); for (let y = 0; y < cv.height; y++) for (let x = 0; x < cv.width; x++) if (d[(y * cv.width + x) * 4] < 128) bits[y * st + (x >> 3)] &= ~(128 >> (x & 7)); const pgx = { bits: await deflate(bits), w: cv.width, h: cv.height, dpi: +c.dpi }; for (let k = 0; k < Math.min(pg[i].k, 500); k++) out.push(pgx); }
    const u = URL.createObjectURL(makePdf(out, L('Etichette', 'Labels'))); downloadUrl(u, L('etichette.pdf', 'labels.pdf')); setTimeout(() => URL.revokeObjectURL(u), 60000);
  });
  $('#la-back').onclick = () => { page--; show(); }; $('#la-next').onclick = () => { page++; show(); };
  form.onsubmit = (e) => e.preventDefault(); let wait = 0;
  form.oninput = (e) => { const n = e.target.name; if (!n) return; if (e.target.type === 'number') { const v = +e.target.value; if (!e.target.value || v < +e.target.min || v > +e.target.max) return; c[n] = v; } else c[n] = e.target.type === 'checkbox' ? e.target.checked : e.target.value; try { localStorage.setItem('lanusb-labels', JSON.stringify(c)); } catch (_) { /* tabella enorme: vale solo adesso */ } if (n === 'printer') { c.media = ''; caps(); } clearTimeout(wait); wait = setTimeout(show, e.target.tagName === 'TEXTAREA' ? 180 : 0); };
  const ta = el.table; ta.ondragover = (e) => e.preventDefault(); ta.ondrop = async (e) => { const f = e.dataTransfer.files[0]; if (!f) return; e.preventDefault(); const b = new Uint8Array(await f.arrayBuffer()); let t; try { t = new TextDecoder('utf-8', { fatal: true }).decode(b); } catch (_) { t = new TextDecoder('windows-1252').decode(b); } ta.value = t.replace(/^\ufeff/, ''); ta.dispatchEvent(new Event('input', { bubbles: true })); };
  async function caps() {
    const base = [['', L('Quella impostata sulla stampante', 'The one set on the printer')]]; el.media.innerHTML = opt(base, ''); const me = c.printer; if (!me || !(await features()).includes('print-caps')) return;
    const r = await srv(`/devices/${enc(me)}/print-caps?client=${enc(S.me.name)}`).catch(() => null); if (!alive() || me !== c.printer || !r || !r.known) return; el.media.innerHTML = opt([...base, ...r.papers.map((p) => [p.name, `${p.name} · ${Math.round(p.w_mm)} × ${Math.round(p.h_mm)} mm`])], c.media); c.media = el.media.value;
  }
  caps(); await show();
}
