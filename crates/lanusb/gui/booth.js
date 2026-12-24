// LanUSB · Cabina foto: webcam, conto alla rovescia, striscia e stampa.
// I fogli li compone la stessa impaginazione di «Stampa foto…» (studio.js).
'use strict';

const BOOTH_KINDS = () => [
  ['strip3', L('Strisce 5 × 15, 3 foto', '2 × 6 in strips, 3 photos'), 3, { layout: 'strip', frames: 3 }],
  ['strip4', L('Strisce 5 × 15, 4 foto', '2 × 6 in strips, 4 photos'), 4, { layout: 'strip', frames: 4 }],
  ['four', L('4 foto su un foglio', '4 photos on one sheet'), 4, { layout: '4', gap: 4, border: 5, footer: 11 }],
  ['one', L('Una foto a tutto foglio', 'One photo, full sheet'), 1, { layout: 'one' }],
];
const BOOTH_LOOKS = () => [['', L('Naturale', 'Natural'), {}], ['vivid', L('Vivace', 'Vivid'), { sat: 128, con: 108, bri: 102 }], ['soft', L('Morbido', 'Soft'), { sat: 82, con: 92, bri: 107 }], ['bw', L('Bianco e nero', 'Black and white'), { bw: true, con: 112, bri: 103 }]];
const BOOTH_BG = () => [['#ffffff', L('Bianco', 'White')], ['#111111', L('Nero', 'Black')], ['#f6e7d8', L('Crema', 'Cream')], ['#f7c9d4', L('Rosa', 'Pink')], ['#bcd9f2', L('Celeste', 'Light blue')], ['#7a1f2b', L('Bordeaux', 'Burgundy')]];
const inkOn = (c) => { const n = parseInt(c.slice(1), 16); return (n >> 16) * 0.3 + ((n >> 8) & 255) * 0.59 + (n & 255) * 0.11 > 140 ? '#222' : '#fff'; };

async function pageBooth(main, arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  S.devices = await srv('/devices').then((r) => r.devices || r); if (!alive()) return;
  const has = (s) => S.devices.filter((d) => d.online && isShared(d) && servicesOf(d).includes(s));
  const cams = has('video'), prs = has('print');
  const c = { cam: '', printer: '', kind: 'strip3', look: '', bg: '#ffffff', secs: 3, text: '', date: true, logo: false, copies: 1, auto: false, save: true, share: false, qr: false, sound: true, mirror: true, paper: '', ...jsonOf('lanusb-booth', {}) };
  if (arg && cams.some((d) => d.key === arg)) c.cam = arg;
  if (!cams.some((d) => d.key === c.cam)) c.cam = (cams[0] || {}).key || '';
  if (!prs.some((d) => d.key === c.printer) && c.printer !== '-') c.printer = (prs[0] || {}).key || '-';
  const g = (await features()).includes('guests') ? await srv('/guests', { fresh: true }).catch(() => null) : null, canQr = !!(g && g.enabled && g.bases.length); if (!alive()) return;
  const gbase = canQr ? (g.bases.includes(localStorage.getItem('lanusb-gbase')) ? localStorage.getItem('lanusb-gbase') : g.bases[0]) : '';
  const opt = (l, v) => l.map(([k, t]) => `<option value="${esc(k)}" ${String(k) === String(v) ? 'selected' : ''}>${esc(t)}</option>`).join('');
  const chk = (n, t) => `<label class="chk"><input type="checkbox" name="${n}" ${c[n] ? 'checked' : ''}> ${t}</label>`;
  main.innerHTML = `<div class="head"><div><h1>${L('Cabina foto', 'Photo booth')}</h1><p class="sub">${L('Conto alla rovescia, scatti, striscia e stampa: chi è davanti alla webcam fa tutto con un tocco.', 'Countdown, shots, strip and print: whoever is in front of the webcam does it all with one touch.')}</p></div>
    <div class="actions"><button class="btn p" type="button" id="bo-go" ${cams.length ? '' : 'disabled'}>${L('Apri la cabina', 'Open the booth')}</button></div></div>
    ${cams.length ? '' : `<div class="notice">${L('Serve una webcam condivisa in AutoShare.', 'A webcam shared with AutoShare is needed.')}</div>`}
    <form class="booth-f" id="bo-f"><section class="card">
      <h2>${L('Foto', 'Photos')}</h2><div class="fields">
      <label class="field">Webcam <select name="cam">${opt(cams.map((d) => [d.key, d.name]), c.cam)}</select></label>
      <label class="field">${L('Cosa si stampa', 'What gets printed')} <select name="kind">${opt(BOOTH_KINDS(), c.kind)}</select></label>
      <label class="field">${L('Conto alla rovescia', 'Countdown')} <select name="secs">${opt([3, 5, 8, 10].map((n) => [n, `${n} ${L('secondi', 'seconds')}`]), c.secs)}</select></label>
      <label class="field">${L('Colori', 'Colours')} <select name="look">${opt(BOOTH_LOOKS(), c.look)}</select></label></div>
      <h2>${L('Grafica', 'Design')}</h2><div class="fields">
      <label class="field">${L('Scritta', 'Text')} <input type="text" name="text" maxlength="60" value="${esc(c.text)}" placeholder="${L('es. Festa di Natale', 'e.g. Christmas party')}"></label>
      <div class="field">${L('Sfondo', 'Background')} <span class="swatches">${BOOTH_BG().map(([v, t]) => `<label title="${t}"><input type="radio" name="bg" value="${v}" ${v === c.bg ? 'checked' : ''} aria-label="${t}"><i style="background:${v}"></i></label>`).join('')}</span></div></div>
      ${chk('date', L('Aggiungi la data', 'Add the date'))}${localStorage.getItem('lanusb-print-logo') ? chk('logo', L('Aggiungi il logo di «Stampa foto»', 'Add the “Print photos” logo')) : ''}
      <h2>${L('Stampa', 'Print')}</h2><div class="fields">
      <label class="field">${L('Stampante', 'Printer')} <select name="printer">${opt([...prs.map((d) => [d.key, d.name]), ['-', L('Nessuna, salva soltanto', 'None, only save')]], c.printer)}</select></label>
      <label class="field">${L('Carta', 'Paper')} <select name="paper"></select></label>
      <label class="field">${L('Copie', 'Copies')} <input type="number" name="copies" min="1" max="20" value="${c.copies}"></label></div>
      ${chk('auto', L('Stampa da sola, senza chiedere conferma', 'Print by itself, without asking'))}${chk('save', L('Salva foto e fogli su questo PC (Download)', 'Save photos and sheets on this PC (Downloads)'))}${chk('share', L('Metti i fogli nei file in comune, così si prendono dai telefoni autorizzati', 'Put the sheets in the common files, so authorised phones can get them'))}${canQr ? chk('qr', L('Alla fine mostra un QR: chi è in posa si scarica le foto sul telefono (per un giorno)', 'Show a QR code at the end: people download their photos to the phone (for one day)')) : ''}
      ${chk('mirror', L('Mostra la webcam allo specchio (la foto resta dritta)', 'Show the webcam mirrored (the photo is not)'))}${chk('sound', L('Suoni', 'Sounds'))}
      <p class="meta" id="bo-tip"></p></section>
      <section class="card booth-p"><h2>${L('Anteprima', 'Preview')}</h2><div id="bo-prev"></div></section></form>`;
  const form = $('#bo-f'), el = form.elements;
  let papers = PAPERS_STD().map(([name, label, w, h]) => ({ name, label, w, h }));
  const kind = () => BOOTH_KINDS().find((k) => k[0] === c.kind) || BOOTH_KINDS()[0];
  const paper = () => papers.find((p) => (p.name || p.label) === c.paper) || papers[0];
  const when = () => new Date().toLocaleDateString(IT ? 'it-IT' : 'en-GB', { day: 'numeric', month: 'long', year: 'numeric' });
  const logo = new Image(); let logoOk = false;
  if (localStorage.getItem('lanusb-print-logo')) { logo.src = localStorage.getItem('lanusb-print-logo'); logo.decode().then(() => { logoOk = true; prev(); }).catch(() => {}); }
  const across = () => { const p = paper(); return kind()[0] === 'four' ? { ...p, w: Math.max(p.w, p.h), h: Math.min(p.w, p.h) } : p; };
  const sheetOpts = () => ({ fit: 'fill', gap: 2, border: 0, bri: 100, con: 100, sat: 100, bw: false, cut: false, turn: false, auto: false, logoAt: 'br', logoSize: 22, dpi: 300, paper: across(), ...kind()[3], ...(kind()[0] === 'four' && !c.text.trim() && !c.date ? { footer: 0 } : {}), ...(BOOTH_LOOKS().find((l) => l[0] === c.look) || [0, 0, {}])[2],
    caption: [c.text.trim(), c.date ? when() : ''].filter(Boolean).join(kind()[3].layout === 'strip' ? '\n' : ' · '), logo: c.logo && logoOk ? logo : null, bg: c.bg, ink: inkOn(c.bg) });
  /** Il foglio pronto, `k` pixel per mm. */
  function compose(shots, k, o = sheetOpts()) {
    const photos = shots.map((b, i) => ({ name: `${i + 1}`, w: b.width, h: b.height, rot: 0, zoom: 1, dx: 0, dy: 0, count: 1, small: b, bmp: b }));
    const s = paginate(o, photos)[0], cv = canvasOf(Math.round(s.w * k), Math.round(s.h * k)); drawSheet(cv.getContext('2d'), s, o, k, (p) => p.bmp); return cv;
  }
  /** Proporzioni del riquadro: di là dal bordo la foto viene tagliata. */
  const frame = () => { const s = layoutSheet(sheetOpts()).slots[0]; const r = s.w / s.h; return kind()[0] === 'one' && r < 1 ? 1 / r : r; };
  // Sagome al posto delle foto finché non ci sono.
  const dummy = [0, 1, 2, 3].map((i) => { const x = canvasOf(640, 360), g = x.getContext('2d'), h = [205, 265, 25, 150][i]; const gr = g.createLinearGradient(0, 0, 640, 360); gr.addColorStop(0, `hsl(${h} 45% 78%)`); gr.addColorStop(1, `hsl(${h + 30} 45% 62%)`); g.fillStyle = gr; g.fillRect(0, 0, 640, 360); g.fillStyle = 'rgba(255,255,255,.82)'; for (const dx of [[-62], [62], [-62, 62], [0]][i]) { g.beginPath(); g.arc(320 + dx, 160, 46, 0, 7); g.fill(); g.beginPath(); g.ellipse(320 + dx, 340, 88, 112, 0, 0, 7); g.fill(); } return x; });
  function prev() { if (!alive()) return; const cv = compose(dummy.slice(0, kind()[2]), 3.2); const b = $('#bo-prev'); b.innerHTML = ''; b.append(cv);
    $('#bo-tip').innerHTML = kind()[3].layout === 'strip' && layoutSheet(sheetOpts()).strips > 1 ? L(`Escono ${layoutSheet(sheetOpts()).strips} strisce uguali affiancate. Sulle DNP e simili il taglio a metà si accende nelle preferenze del driver (2 inch cut), da «Impostazioni della stampante» sulla scheda del dispositivo.`, `${layoutSheet(sheetOpts()).strips} identical strips come out side by side. On DNP and similar printers the middle cut is turned on in the driver preferences (2 inch cut), from “Printer settings” on the device card.`) : ''; }
  let capsFor = '';
  async function caps() {
    capsFor = c.printer; papers = PAPERS_STD().map(([name, label, w, h]) => ({ name, label, w, h }));
    const fill = (def) => { if (!c.paper || !papers.some((p) => (p.name || p.label) === c.paper)) { const p = papers.find((x) => x.name && x.name === def) || papers[0]; c.paper = p.name || p.label; } el.paper.innerHTML = opt(papers.map((p) => [p.name || p.label, p.label]), c.paper); prev(); };
    fill();
    if (c.printer === '-' || !(await features()).includes('print-caps')) return;
    const r = await srv(`/devices/${enc(c.printer)}/print-caps?client=${enc(S.me.name)}`).catch(() => null);
    if (!alive() || capsFor !== c.printer || !r || !r.known || !r.papers.length) return;
    const cm = (v) => (v / 10).toFixed(1).replace('.', IT ? ',' : '.'); papers = r.papers.map((p) => ({ name: p.name, w: p.w_mm, h: p.h_mm, label: `${p.name} · ${cm(p.w_mm)} × ${cm(p.h_mm)} cm` })); c.paper = jsonOf('lanusb-booth', {}).paper || ''; fill(r.default);
  }
  form.onsubmit = (e) => e.preventDefault();
  form.oninput = (e) => { const n = e.target.name; if (!n) return; c[n] = e.target.type === 'checkbox' ? e.target.checked : ['secs', 'copies'].includes(n) ? Math.max(1, +e.target.value || 1) : e.target.value; localStorage.setItem('lanusb-booth', JSON.stringify(c)); if (n === 'printer') caps(); else prev(); };
  $('#bo-go').onclick = () => boothRun({ c, cam: cams.find((d) => d.key === c.cam), printer: prs.find((d) => d.key === c.printer), shots: kind()[2], compose, frame, paper, gbase: c.qr ? gbase : '' });
  caps();
}

/** La cabina a tutto schermo. Si esce con Esc. */
async function boothRun({ c, cam, printer, shots: N, compose, frame, paper, gbase }) {
  const root = document.createElement('div'); root.className = 'booth'; root.tabIndex = -1;
  root.innerHTML = `<div class="bo-live ${c.mirror ? 'mir' : ''}"><canvas></canvas><div class="bo-crop"></div></div><div class="bo-count" aria-live="assertive"></div><div class="bo-flash"></div>
    <ol class="bo-th">${'<li></li>'.repeat(N)}</ol>
    <div class="bo-msg"></div>
    <div class="bo-start"><button type="button" class="bo-big">${L('Tocca per iniziare', 'Touch to start')}</button><small>${N > 1 ? L(`${N} scatti, ${c.secs} secondi l'uno dall'altro`, `${N} shots, ${c.secs} seconds apart`) : L(`uno scatto, dopo ${c.secs} secondi`, `one shot, after ${c.secs} seconds`)}</small></div>
    <div class="bo-end" hidden><div class="bo-sheet"></div><div class="bo-r"><div class="bo-b"></div><div class="bo-qr" hidden></div></div></div><button type="button" class="bo-x" title="${L('Chiudi (Esc)', 'Close (Esc)')}" aria-label="${L('Chiudi', 'Close')}">✕</button>`;
  document.body.append(root); root.focus();
  root.requestFullscreen && root.requestFullscreen().catch(() => {});
  let lock = null; if (navigator.wakeLock) navigator.wakeLock.request('screen').then((l) => { lock = l; if (closed) l.release(); }).catch(() => {});
  const $q = (s) => root.querySelector(s), cv = $q('canvas'), msg = (t) => { $q('.bo-msg').textContent = t; };
  let closed = false, busy = false, live = false, timers = [], ac = null, n = 0;
  const sleep = (ms) => new Promise((ok) => timers.push(setTimeout(ok, ms)));
  const base = `/api/p/s/devices/${enc(cam.key)}`, q = `client=${enc(S.me.name)}`;
  const crop = () => { const r = frame(), b = $q('.bo-crop'), W = cv.clientWidth, H = cv.clientHeight; if (!W || !cv.width) return; const v = Math.min(W / cv.width, H / cv.height), vw = cv.width * v, vh = cv.height * v, w = Math.min(vw, vh * r), h = w / r; Object.assign(b.style, { width: w + 'px', height: h + 'px' }); };
  const stop = videoPlayer(cv, { stream: (accept, sid) => `${base}/video?${q}&sid=${sid}${accept.length ? '&accept=' + accept.join(',') : ''}`, feedback: `${base}/video/feedback?${q}` }, { reconnect: true, quality: () => null, onLive: () => { live = true; msg(''); setTimeout(crop, 200); }, onInfo: crop, onError: (m) => { live = false; msg(m); } });
  const beep = (f, ms) => { if (!c.sound) return; try { ac = ac || new AudioContext(); const o = ac.createOscillator(), g = ac.createGain(); o.frequency.value = f; g.gain.setValueAtTime(0.16, ac.currentTime); g.gain.exponentialRampToValueAtTime(0.001, ac.currentTime + ms / 1000); o.connect(g).connect(ac.destination); o.start(); o.stop(ac.currentTime + ms / 1000); } catch (_) { /* senza audio */ } };
  function close() { if (closed) return; closed = true; timers.forEach(clearTimeout); stop(); if (lock) lock.release(); if (ac) ac.close(); removeEventListener('resize', crop); document.removeEventListener('keydown', key, true); document.removeEventListener('fullscreenchange', fsc); removeEventListener('hashchange', close); if (document.fullscreenElement) document.exitFullscreen().catch(() => {}); root.remove(); }
  const key = (e) => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(); } else if ((e.key === ' ' || e.key === 'Enter') && !busy && !$q('.bo-start').hidden) { e.preventDefault(); e.stopPropagation(); go(); } else e.stopPropagation(); };
  let wasFull = false; const fsc = () => { if (document.fullscreenElement) wasFull = true; else if (wasFull) close(); setTimeout(crop, 100); };
  document.addEventListener('keydown', key, true); document.addEventListener('fullscreenchange', fsc); addEventListener('resize', crop); addEventListener('hashchange', close);
  $q('.bo-x').onclick = close;
  // Subito quello che si vede; se il server risponde in tempo, la foto alla
  // risoluzione vera della webcam.
  async function shoot() {
    const now = createImageBitmap(cv);
    const big = Promise.race([fetch(`${base}/snapshot?${q}`, { credentials: 'same-origin' }).then((r) => (r.ok ? r.blob() : null)).then((b) => b && createImageBitmap(b)), new Promise((ok) => setTimeout(ok, 2500))]).catch(() => null);
    const a = await now; return { quick: a, best: big.then((b) => (b && b.width > a.width ? b : a)) };
  }
  async function go() {
    if (busy || !live) return; busy = true; n++;
    const got = []; $q('.bo-start').hidden = true; $q('.bo-end').hidden = true; $q('.bo-qr').hidden = true; root.querySelectorAll('.bo-th li').forEach((l) => { l.innerHTML = ''; l.className = ''; });
    try {
      for (let i = 0; i < N; i++) {
        root.querySelectorAll('.bo-th li')[i].className = 'now';
        for (let s = c.secs; s > 0; s--) { const b = $q('.bo-count'); b.innerHTML = `<b>${s}</b>`; beep(s === 1 ? 990 : 660, 120); await sleep(1000); if (closed) return; }
        $q('.bo-count').innerHTML = ''; root.classList.remove('flash'); void root.offsetWidth; root.classList.add('flash'); beep(1500, 60);
        const x = await shoot(); got.push(x); if (closed) return;
        const t = canvasOf(320, Math.round(320 * x.quick.height / x.quick.width)); t.getContext('2d').drawImage(x.quick, 0, 0, t.width, t.height); const li = root.querySelectorAll('.bo-th li')[i]; li.append(t); li.className = 'ok';
        await sleep(i + 1 < N ? 700 : 500); if (closed) return;
      }
      msg(L('Un attimo…', 'One moment…'));
      const shots = await Promise.all(got.map((x) => x.best)); if (closed) return;
      const sheet = compose(shots, 300 / 25.4), blob = await blobOf(sheet, 'image/jpeg', 0.97), stamp = new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-'), name = `${L('cabina', 'booth')}-${stamp}.jpg`;
      const singles = []; if (c.save || gbase) for (let i = 0; i < shots.length; i++) { const p = canvasOf(shots[i].width, shots[i].height); p.getContext('2d').drawImage(shots[i], 0, 0); singles.push({ name: name.replace('.jpg', `-${i + 1}.jpg`), b: await blobOf(p, 'image/jpeg', 0.95) }); }
      if (closed) return;
      if (c.save) { const dl = (b, m) => { const u = URL.createObjectURL(b); downloadUrl(u, m); setTimeout(() => URL.revokeObjectURL(u), 60000); }; dl(blob, name); singles.forEach((f) => dl(f.b, f.name)); }
      if (c.share) srv(`/m/files/${enc(name)}?offset=0&total=${blob.size}`, { method: 'PUT', body: blob, headers: { 'content-type': 'application/octet-stream' } }).catch((e) => msg(L('Non copiata nei file in comune: ', 'Not copied to the common files: ') + e.message));
      msg(''); end(sheet, blob, name); if (gbase) takeHome([{ name, b: blob }, ...singles], n);
    } catch (e) { if (!closed) { msg(e.message); await sleep(4000); again(); } } finally { got.forEach((x) => { x.best.then((b) => { b.close(); if (b !== x.quick) x.quick.close(); }).catch(() => {}); }); }
  }
  /** Un collegamento solo per questo giro di scatti, che scade da solo. */
  async function takeHome(files, me) {
    const box = $q('.bo-qr'), here = () => !closed && n === me && busy; box.hidden = false; box.innerHTML = `<p>${L('Preparo le foto per il telefono…', 'Getting the photos ready for your phone…')}</p>`;
    let l = null;
    try {
      l = await srv('/guests', { method: 'POST', json: { kind: 'give', title: c.text.trim() || L('Cabina foto', 'Photo booth'), hours: 24, download: true, choose: false, booth: true, client: S.me.name } });
      await giveFiles(l.id, files.map((f) => ({ name: f.name, get: () => f.b })), () => {});
      const [q] = await call('/api/qr', { method: 'POST', json: [`${gbase}/c/${l.id}`] });
      if (here()) box.innerHTML = `${qrSvg(q)}<p><b>${L('Portati via le foto', 'Take the photos home')}</b><br>${L('Inquadra il codice con il telefono, collegato a questo Wi‑Fi.', 'Scan the code with your phone, on this Wi‑Fi.')}</p>`;
    } catch (e) { if (l) srv('/guests/' + l.id, { method: 'DELETE' }).catch(() => {}); if (here()) box.innerHTML = `<p>${esc(L('Niente QR: ', 'No QR code: ') + e.message)}</p>`; }
  }
  /** Il tempo di inquadrare il QR, poi avanti il prossimo. */
  const linger = (b, text, short) => { const me = n; b.innerHTML = `<p class="bo-ok">${text}</p>${gbase || !printer ? `<button type="button" class="bo-big">${L('Un\'altra', 'Another one')}</button>` : ''}`; const x = b.querySelector('button'); if (x) x.onclick = again; sleep(gbase ? 45000 : short).then(() => { if (n === me && busy) again(); }); };
  function again() { if (closed) return; busy = false; msg(''); $q('.bo-end').hidden = true; $q('.bo-qr').hidden = true; $q('.bo-start').hidden = false; root.querySelectorAll('.bo-th li').forEach((l) => { l.innerHTML = ''; l.className = ''; }); }
  async function print(blob, name, copies) {
    const b = $q('.bo-b'); b.innerHTML = `<p>${L('Invio alla stampante…', 'Sending to the printer…')}</p>`;
    try {
      await srv(`/devices/${enc(printer.key)}/print?client=${enc(S.me.name)}&name=${enc(name)}&settings=${enc(JSON.stringify({ copies, media: paper().name || null, fit: 'fill' }))}`, { method: 'POST', body: blob, headers: { 'content-type': 'application/octet-stream' } });
      beep(880, 200); linger(b, L('In stampa! Ritirala tra poco.', 'Printing! Pick it up in a moment.'), 5000);
    } catch (e) { linger(b, esc(L('Non stampata: ', 'Not printed: ') + e.message), 7000); }
  }
  function end(sheet, blob, name) {
    const box = $q('.bo-sheet'); box.innerHTML = ''; box.append(sheet); $q('.bo-end').hidden = false; const b = $q('.bo-b');
    if (!printer) return linger(b, c.save || c.share ? L('Salvata!', 'Saved!') : L('Fatto!', 'Done!'), 20000);
    if (c.auto) return print(blob, name, c.copies);
    let k = c.copies, left = 60; const draw = () => { b.innerHTML = `<div class="bo-n"><button type="button" data-k="-1" aria-label="${L('Una copia in meno', 'One copy less')}">−</button><b>${k} ${k === 1 ? L('copia', 'copy') : L('copie', 'copies')}</b><button type="button" data-k="1" aria-label="${L('Una copia in più', 'One copy more')}">+</button></div><button type="button" class="bo-big" id="bo-print">${L('Stampa', 'Print')}</button><button type="button" class="bo-again">${L('Rifai', 'Again')}</button><small>${L(`si chiude da sola tra ${left} s`, `closes by itself in ${left} s`)}</small>`;
      b.querySelectorAll('[data-k]').forEach((x) => (x.onclick = () => { k = Math.max(1, Math.min(Math.max(c.copies, 10), k + +x.dataset.k)); left = 60; draw(); })); b.querySelector('#bo-print').onclick = () => { left = -1; print(blob, name, k); }; b.querySelector('.bo-again').onclick = () => { left = -1; again(); }; };
    draw(); (async () => { while (left > 0) { await sleep(1000); if (closed || left < 0) return; left--; const s = b.querySelector('small'); if (s) s.textContent = L(`si chiude da sola tra ${left} s`, `closes by itself in ${left} s`); } if (left === 0) again(); })();
  }
  $q('.bo-start').onclick = go; msg(L('Accensione della webcam…', 'Starting the webcam…'));
}
