// LanUSB · interfaccia grafica. Parla solo con il server locale di
// `lanusb gui`, che gira le richieste al principale con l'accesso della
// postazione.
'use strict';

const S = { me: { name: '', id: '' }, local: false, current: null, known: [], devices: [], uses: [], connecting: null, viewer: null, timer: null, renderSeq: 0 };

// ------------------------------------------------------------ utilità

const $ = (s, r = document) => r.querySelector(s);
const esc = (v) => String(v ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const enc = encodeURIComponent;

async function call(path, opts = {}) {
  const o = { credentials: 'same-origin', ...opts, headers: { ...(opts.headers || {}) } };
  if (o.json !== undefined) {
    o.body = JSON.stringify(o.json);
    o.headers['content-type'] = 'application/json';
    delete o.json;
  }
  const r = await fetch(path, o);
  if (!r.ok) {
    let m = '';
    try { m = (await r.json()).error; } catch (_) { m = r.statusText; }
    throw new Error(m || `errore ${r.status}`);
  }
  const ct = r.headers.get('content-type') || '';
  if (ct.includes('json')) return r.json();
  return r;
}
const srv = (p, o) => call('/api/p/s' + p, o);
const loc = (p, o) => call('/api/p/local' + p, o);

function toast(msg, bad = false) {
  const t = document.createElement('div');
  t.className = 'toast' + (bad ? ' bad' : '');
  t.textContent = msg;
  $('#toasts').append(t);
  setTimeout(() => t.remove(), bad ? 8000 : 4000);
}

async function act(fn, ok) {
  try {
    const r = await fn();
    if (ok) toast(ok);
    return r;
  } catch (e) {
    toast(e.message, true);
    return null;
  }
}

const KIND = { printer: 'Stampante', scanner: 'Scanner', webcam: 'Webcam', still_camera: 'Fotocamera', storage: 'Memoria', audio: 'Audio', input: 'Mouse/tastiera', other: 'Dispositivo' };
const MODE = { physical: ['USB fisico', 'purple'], auto_share: ['AutoShare', 'blue'], disabled: ['Non condiviso', ''] };
const ICONS = {
  printer: '<path d="M7 8V3h10v5M6 17H4v-7a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v7h-2M7 14h10v7H7z"/>',
  scanner: '<rect x="3" y="9" width="18" height="10" rx="2"/><path d="M3 13h18M7 9l2-4h6l2 4"/>',
  webcam: '<circle cx="12" cy="10" r="6"/><circle cx="12" cy="10" r="2"/><path d="M8 21h8M12 16v5"/>',
  still_camera: '<path d="M4 8h3l2-3h6l2 3h3v11H4z"/><circle cx="12" cy="13" r="3.5"/>',
  storage: '<rect x="6" y="3" width="12" height="18" rx="2"/><path d="M10 7h4"/>',
  other: '<path d="M12 3v12M9 6l3-3 3 3M7 12v3a5 5 0 0 0 10 0v-3"/>',
};
const icon = (k) => `<svg viewBox="0 0 24 24">${ICONS[k] || ICONS.other}</svg>`;
const dur = (ms) => { const s = Math.round((ms || 0) / 1000); return s < 60 ? `${s} s` : s < 3600 ? `${Math.floor(s / 60)} min` : `${Math.floor(s / 3600)} h ${Math.floor((s % 3600) / 60)} min`; };

// ------------------------------------------------------------ dialoghi

function dialog(html, { wide = false, onOpen } = {}) {
  const d = $('#dlg');
  d.className = wide ? 'wide' : '';
  $('#dlg-form').innerHTML = html;
  return new Promise((resolve) => {
    const done = (v) => { d.removeEventListener('close', onClose); resolve(v); };
    const onClose = () => done(d.returnValue || '');
    d.addEventListener('close', onClose);
    d.returnValue = '';
    d.showModal();
    onOpen && onOpen(d);
  });
}
const closeDialog = (v = '') => { const d = $('#dlg'); if (d.open) d.close(v); };
const formData = () => Object.fromEntries(new FormData($('#dlg-form')).entries());

// ------------------------------------------------------------ stato e collegamento

async function loadState() {
  const st = await call('/api/state');
  S.me = st.me; S.local = st.local_server; S.current = st.current; S.known = st.known || []; S.version = st.version;
  document.body.classList.toggle('local', S.local);
  $('#me').textContent = `· ${S.me.name}${S.local ? ' (principale)' : ''}`;
  paintConn();
  return st;
}

function paintConn(err) {
  const c = $('#conn');
  if (S.current) {
    c.className = 'pill conn ok';
    c.textContent = `${S.current.name} · ${S.current.addr}`;
  } else {
    c.className = 'pill conn ' + (err ? 'bad' : '');
    c.textContent = err ? 'Principale non raggiungibile' : 'Nessun principale';
  }
}

async function ensureConnected(server) {
  if (S.current && !server) return true;
  if (S.connecting) return S.connecting;
  S.connecting = (async () => {
    try {
      S.current = await call('/api/connect', { method: 'POST', json: { server: server || null } });
      paintConn();
      return true;
    } catch (e) {
      S.current = null;
      paintConn(true);
      S.lastError = e.message;
      return false;
    } finally {
      S.connecting = null;
    }
  })();
  return S.connecting;
}

function needServer(main) {
  // Il messaggio del servizio è pensato per la riga di comando: qui si abbina con i pulsanti.
  const why = (S.lastError || 'Questa postazione non è ancora collegata a un PC principale.').replace(/\s*Abbinala con:.*$/s, '').replace(/^./, (c) => c.toUpperCase());
  main.innerHTML = `<div class="head"><div><h1>Nessun principale</h1><p class="sub">${esc(why)}</p></div></div>
    <div class="actions"><a class="btn p" href="#/principali">Cerca e abbina un principale</a><button class="btn" type="button" id="retry">Riprova</button></div>`;
  $('#retry').onclick = () => route();
}

// ------------------------------------------------------------ navigazione

const PAGES = { dispositivi: pageDevices, programmi: pageApps, app: pageViewer, attivita: pageActivity, principali: pageServers, postazioni: pageClients, aggiornamenti: pageUpdates };

function parseHash() {
  const h = location.hash.replace(/^#\/?/, '');
  const [path, query] = h.split('?');
  const parts = path.split('/').filter(Boolean);
  return { page: parts[0] || 'dispositivi', arg: parts.slice(1).map(decodeURIComponent).join('/'), q: new URLSearchParams(query || '') };
}

async function route() {
  clearInterval(S.timer);
  S.timer = null;
  if (S.viewer) { S.viewer.close(); S.viewer = null; }
  document.body.classList.remove('fullscreen');
  const { page, arg, q } = parseHash();
  const server = q.get('server');
  if (server) {
    // Aperta da un'icona per un principale preciso.
    await ensureConnected(server);
    history.replaceState(null, '', '#/' + page + (arg ? '/' + enc(arg) : ''));
  }
  document.querySelectorAll('.nav a').forEach((a) => a.classList.toggle('sel', a.dataset.r === (page === 'app' ? 'programmi' : page)));
  const main = $('#view');
  const seq = ++S.renderSeq;
  main.innerHTML = '<p class="meta">Caricamento…</p>';
  const fn = PAGES[page] || pageDevices;
  try {
    await fn(main, arg, () => seq === S.renderSeq);
  } catch (e) {
    main.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  }
}

function every(msecs, fn) {
  clearInterval(S.timer);
  S.timer = setInterval(fn, msecs);
}

// ------------------------------------------------------------ dispositivi

async function refreshUses() {
  try { S.uses = await call('/api/uses'); } catch (_) { S.uses = []; }
}

async function pageDevices(main, _arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  main.innerHTML = `<div class="head"><div><h1>Dispositivi</h1><p class="sub" id="dev-sub"></p></div><button class="btn" type="button" id="dev-refresh">Aggiorna</button></div><div class="grid" id="devs"></div>`;
  $('#dev-refresh').onclick = () => draw();
  const own = S.current && S.current.id === S.me.id;
  async function draw() {
    let devs;
    try {
      [devs] = await Promise.all([srv('/devices'), refreshUses()]);
    } catch (e) {
      if (!alive()) return;
      $('#devs').innerHTML = `<div class="empty">${esc(e.message)}</div>`;
      return;
    }
    if (!alive()) return;
    S.devices = devs;
    const shown = devs.filter((d) => own || d.mode !== 'disabled');
    $('#dev-sub').textContent = `${shown.length} dispositivi su ${S.current.name}` + (own ? ' (questo PC)' : '');
    if (!shown.length) {
      $('#devs').innerHTML = '<div class="empty">Nessun dispositivo condiviso su questo principale.</div>';
      return;
    }
    $('#devs').innerHTML = shown.map((d) => deviceCard(d, own)).join('');
    $('#devs').querySelectorAll('[data-act]').forEach((b) => (b.onclick = () => deviceAction(b.dataset.act, b.dataset.key)));
    $('#devs').querySelectorAll('select[data-mode]').forEach((s) => (s.onchange = () => setMode(s.dataset.mode, s.value)));
  }
  await draw();
  every(2500, () => { if (!document.hidden && !$('#dlg').open) draw(); });
}

function deviceCard(d, own) {
  const st = d.state || {};
  const holder = st.holder && st.holder.client;
  const mine = holder && holder === S.me.name;
  const queue = st.queue || [];
  const use = S.uses.find((u) => u.key === d.key);
  const using = use && use.running;
  const [modeLabel, modeCls] = MODE[d.mode] || [d.mode, ''];
  const pills = [`<span class="pill ${modeCls}">${esc(modeLabel)}</span>`];
  let text = '';
  const btn = [];
  if (!d.online) pills.push('<span class="pill bad">Scollegato dal principale</span>');
  if (d.mode === 'physical') {
    if (holder) pills.push(`<span class="pill ${mine ? 'ok' : 'bad'}">${mine ? 'Collegato a questo PC' : 'In uso da ' + esc(holder)}</span>`);
    else pills.push('<span class="pill ok">Libero</span>');
    const myPos = queue.findIndex((w) => w.client === S.me.name);
    if (holder && !mine) text = myPos >= 0 ? `Sei <b>${myPos + 1}° in coda</b>: passa a te appena ${esc(holder)} ha finito.` : `In uso da ${esc(holder)} da ${dur((st.holder.held_for || 0) * 1000)}` + (st.holder.busy ? ` · ${esc(st.holder.busy)}` : '');
    else if (mine) text = 'Usalo come se fosse collegato qui. Rilascialo quando hai finito: passa da solo a chi aspetta.';
    else text = 'Pronto: si collega a questo PC come un dispositivo USB.';
    if (queue.length) text += `<br><span class="meta">In coda: ${queue.map((w) => esc(w.client)).join(', ')}</span>`;
    if (using) btn.push(`<button class="btn" type="button" data-act="release" data-key="${esc(d.key)}">Rilascia</button>`);
    else {
      btn.push(`<button class="btn p" type="button" data-act="use" data-key="${esc(d.key)}">Usa su questo PC</button>`);
      if (holder && !mine) btn.push(`<button class="btn" type="button" data-act="urgent" data-key="${esc(d.key)}">Urgente</button>`);
    }
  } else if (d.mode === 'auto_share') {
    if (d.kind === 'scanner') {
      text = 'Scansioni dalla coda condivisa: ognuno al suo turno, senza prendere lo scanner.';
      btn.push(`<button class="btn p" type="button" data-act="scan" data-key="${esc(d.key)}">Scansiona…</button>`);
    } else if (d.kind === 'printer') {
      text = 'Stampa dalla coda condivisa del principale.' + (d.printer_queue ? `<br><span class="meta">Coda: ${esc(d.printer_queue)}</span>` : '');
      btn.push(`<button class="btn p" type="button" data-act="print" data-key="${esc(d.key)}">Stampa foto…</button>`);
    } else if (d.kind === 'webcam') {
      text = 'Video condiviso: più postazioni possono guardarlo insieme.';
      btn.push(`<button class="btn p" type="button" data-act="watch" data-key="${esc(d.key)}">Guarda</button>`);
    } else {
      text = 'Condiviso dal principale.';
    }
    btn.push(`<button class="btn" type="button" data-act="borrow" data-key="${esc(d.key)}" title="Prende il dispositivo intero in USB fisico (manutenzione)">Prestito USB</button>`);
    if (using) btn.splice(0, btn.length, `<button class="btn" type="button" data-act="release" data-key="${esc(d.key)}">Restituisci</button>`);
  } else {
    text = 'Non condiviso.';
  }
  if (use && use.log && use.log.length) text += `<div class="log">${esc(use.log.slice(-2).join('\n'))}</div>`;
  const modeSel = own
    ? `<label class="meta">Modalità <select data-mode="${esc(d.key)}">${Object.entries(MODE).map(([k, [l]]) => `<option value="${k}" ${k === d.mode ? 'selected' : ''}>${l}</option>`).join('')}</select></label>`
    : '';
  return `<div class="card ${using || mine ? 'hl' : ''} ${d.mode === 'disabled' || !d.online ? 'off' : ''}">
    <div class="row"><div class="ico ${esc(d.kind)}">${icon(d.kind)}</div>
      <div style="flex:1;min-width:0"><div class="name" title="${esc(d.name)}">${esc(d.name)}</div><div class="meta">${esc(KIND[d.kind] || d.kind)} · USB ${esc(d.busid)}</div></div></div>
    <div class="pills">${pills.join('')}</div>
    <div class="text">${text}</div>
    ${modeSel}
    <div class="actions">${btn.join('')}</div></div>`;
}

async function setMode(key, mode) {
  await act(async () => {
    const s = await srv(`/devices/${enc(key)}/settings`);
    s.mode = mode;
    await srv(`/devices/${enc(key)}/settings`, { method: 'PUT', json: s });
  }, 'Modalità cambiata');
}

async function deviceAction(a, key) {
  const d = S.devices.find((x) => x.key === key) || { name: key };
  if (a === 'use' || a === 'urgent' || a === 'borrow') {
    if (a === 'borrow' && !confirm(`Prendere ${d.name} intero su questo PC? Le altre postazioni non potranno usarlo finché non lo restituisci.`)) return;
    await act(() => call(`/api/use/${enc(key)}`, { method: 'POST', json: { name: d.name, urgent: a === 'urgent', borrow: a === 'borrow' } }), `Richiesta di ${d.name} inviata`);
  } else if (a === 'release') {
    await act(() => call(`/api/use/${enc(key)}`, { method: 'DELETE' }), `${d.name} rilasciato`);
  } else if (a === 'scan') return scanDialog(d);
  else if (a === 'print') return printDialog(d);
  else if (a === 'watch') return webcamDialog(d);
  route();
}

async function scanDialog(d) {
  const opt = (name, list, sel) => `<select name="${name}">${list.map(([v, l]) => `<option value="${v}" ${v === sel ? 'selected' : ''}>${l}</option>`).join('')}</select>`;
  const v = await dialog(`<h3>Scansione · ${esc(d.name)}</h3>
    <div class="fields">
      <label class="field">Originale ${opt('source', [['flatbed', 'Piano (foto, documenti)'], ['transparency', 'Pellicola / diapositive'], ['feeder', 'Alimentatore']], 'flatbed')}</label>
      <label class="field">Risoluzione ${opt('dpi', [['150', '150 dpi'], ['300', '300 dpi'], ['600', '600 dpi'], ['1200', '1200 dpi'], ['2400', '2400 dpi']], '300')}</label>
      <label class="field">Colore ${opt('color', [['color', 'Colori'], ['gray', 'Grigi'], ['black_white', 'Bianco e nero']], 'color')}</label>
      <label class="field">Formato ${opt('format', [['jpeg', 'JPEG'], ['tiff', 'TIFF'], ['png', 'PNG'], ['pdf', 'PDF']], 'jpeg')}</label>
    </div>
    <label class="check"><input type="checkbox" name="preview"> Anteprima veloce (bassa risoluzione, passa davanti)</label>
    <p class="meta">Quando tocca a te LanUSB chiede di posizionare l'originale; poi trovi il file in «Attività e code».</p>
    <div class="dlg-actions"><button class="btn" value="">Annulla</button><button class="btn p" value="ok">Metti in coda</button></div>`);
  if (v !== 'ok') return;
  const f = formData();
  const settings = { source: f.source, dpi: +f.dpi, color: f.color, bit_depth: f.color === 'black_white' ? 1 : 8, area: null, format: f.format, preview: !!f.preview };
  const r = await act(() => srv(`/devices/${enc(d.key)}/scan`, { method: 'POST', json: { client: S.me.name, settings } }), 'Scansione in coda');
  if (r) location.hash = '#/attivita';
}

async function printDialog(d) {
  const v = await dialog(`<h3>Stampa · ${esc(d.name)}</h3>
    <label class="field">Foto (JPEG, PNG, TIFF) <input type="file" name="file" accept="image/*" required></label>
    <div class="fields"><label class="field">Copie <input type="number" name="copies" min="1" max="99" value="1"></label></div>
    <div class="dlg-actions"><button class="btn" value="" formnovalidate>Annulla</button><button class="btn p" value="ok">Stampa</button></div>`);
  if (v !== 'ok') return;
  const file = $('#dlg-form').file.files[0];
  if (!file) return;
  const copies = Math.max(1, +$('#dlg-form').copies.value || 1);
  const q = `?client=${enc(S.me.name)}&name=${enc(file.name)}&settings=${enc(JSON.stringify({ copies }))}`;
  const r = await act(() => srv(`/devices/${enc(d.key)}/print${q}`, { method: 'POST', body: file, headers: { 'content-type': 'application/octet-stream' } }), `${file.name} in coda di stampa`);
  if (r) location.hash = '#/attivita';
}

async function webcamDialog(d) {
  const src = `/api/p/s/devices/${enc(d.key)}/video?client=${enc(S.me.name)}`;
  await dialog(`<h3>${esc(d.name)}</h3>
    <img class="cam" id="cam" alt="Video della webcam" src="${src}">
    <p class="meta" id="cam-msg">Collegamento al video…</p>
    <div class="dlg-actions"><a class="btn" href="/api/p/s/devices/${enc(d.key)}/snapshot?client=${enc(S.me.name)}" download="${esc(d.name)}.jpg">Scatta foto</a><button class="btn p" value="">Chiudi</button></div>`, {
    wide: true,
    onOpen: () => {
      const img = $('#cam');
      img.onload = () => ($('#cam-msg').textContent = 'Dal vivo dal principale');
      img.onerror = () => ($('#cam-msg').textContent = 'Video non disponibile: la webcam è collegata e libera sul principale?');
    },
  });
  // Chiudendo si smette di guardare (il principale ferma la cattura).
  const img = $('#cam');
  if (img) img.src = 'about:blank';
}

// ------------------------------------------------------------ programmi

async function pageApps(main, _arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  const apps = await srv(`/apps?client=${enc(S.me.name)}`);
  if (!alive()) return;
  main.innerHTML = `<div class="head"><div><h1>Programmi</h1><p class="sub">Programmi di ${esc(S.current.name)} da usare da qui: la finestra arriva su questo PC, mouse e tastiera tornano al principale.</p></div></div>
    ${apps.length ? '<div class="grid">' + apps.map((a) => `<div class="card"><div class="row"><div class="ico">${a.has_icon ? `<img alt="" src="/api/p/s/apps/${enc(a.id)}/icon">` : icon('other')}</div>
      <div style="flex:1;min-width:0"><div class="name">${esc(a.name)}</div><div class="meta">per ${esc(a.device_name)}</div></div></div>
      <div class="actions"><a class="btn p" href="#/app/${enc(a.id)}">Apri</a></div></div>`).join('') + '</div>'
      : '<div class="empty">Il principale non offre programmi a questa postazione. Si aggiungono nelle impostazioni del dispositivo sul principale.</div>'}`;
}

// ------------------------------------------------------------ App remota dal vivo

async function pageViewer(main, id) {
  if (!(await ensureConnected())) return needServer(main);
  main.innerHTML = `<div class="viewer">
    <div class="vbar"><span class="title" id="v-title">Apertura…</span><span class="pill" id="v-ctl"></span><span class="meta hide-fs" id="v-who"></span>
      <button class="btn" type="button" id="v-take">Prendi il comando</button>
      <button class="btn" type="button" id="v-full" title="Schermo intero (Esc per uscire)">Schermo intero</button>
      <a class="btn hide-fs" href="#/programmi">Chiudi</a></div>
    <div class="stage" id="v-stage" tabindex="0"><canvas id="v-canvas" width="640" height="400"></canvas><div class="msg" id="v-msg">Collegamento al principale…</div></div></div>`;
  S.viewer = new Viewer(id);
}

class Viewer {
  constructor(id) {
    this.id = id;
    this.state = null;
    this.closed = false;
    this.canvas = $('#v-canvas');
    this.ctx = this.canvas.getContext('2d');
    this.stage = $('#v-stage');
    this.pending = null;
    this.drawing = false;
    this.lastMove = 0;
    this.moveTimer = null;
    this.connect();
    this.bind();
  }

  connect() {
    const proto = location.protocol === 'https:' ? 'wss' : 'ws';
    this.ws = new WebSocket(`${proto}://${location.host}/ws/s/apps/${enc(this.id)}/view?client=${enc(S.me.name)}`);
    this.ws.binaryType = 'blob';
    this.ws.onmessage = (e) => (typeof e.data === 'string' ? this.onState(JSON.parse(e.data)) : this.onFrame(e.data));
    this.ws.onclose = () => {
      if (this.closed) return;
      this.msg('Collegamento interrotto: nuovo tentativo…');
      setTimeout(() => !this.closed && this.connect(), 2000);
    };
  }

  close() {
    this.closed = true;
    try { this.ws.close(); } catch (_) {}
    window.removeEventListener('keydown', this.onKey, true);
    window.removeEventListener('keyup', this.onKey, true);
    document.removeEventListener('fullscreenchange', this.onFs);
    if (this.ro) this.ro.disconnect();
  }

  send(m) {
    if (this.ws && this.ws.readyState === 1) this.ws.send(JSON.stringify(m));
  }

  msg(t) { const m = $('#v-msg'); if (m) m.textContent = t; }

  // La finestra si mostra intera: pixel veri se c'è posto, altrimenti rimpicciolita.
  fit() {
    const W = (this.state && this.state.w) || this.canvas.width;
    const H = (this.state && this.state.h) || this.canvas.height;
    if (this.canvas.width !== W || this.canvas.height !== H) { this.canvas.width = W; this.canvas.height = H; }
    const dpr = window.devicePixelRatio || 1;
    const s = Math.min(this.stage.clientWidth / (W / dpr), this.stage.clientHeight / (H / dpr), 1);
    this.canvas.style.width = `${Math.floor((W / dpr) * s)}px`;
    this.canvas.style.height = `${Math.floor((H / dpr) * s)}px`;
  }

  onState(m) {
    if (m.t !== 'state') return;
    const resized = !this.state || this.state.w !== m.w || this.state.h !== m.h;
    this.state = m;
    if (resized && m.w && m.h) this.fit();
    if (m.title) { $('#v-title').textContent = m.title; document.title = `${m.title} · LanUSB`; }
    const ctl = $('#v-ctl');
    ctl.className = 'pill ' + (m.you ? 'ok' : m.controller ? 'warn' : '');
    ctl.textContent = m.you ? 'Comandi tu' : m.controller ? `Comanda ${m.controller}` : 'Nessuno comanda';
    $('#v-who').textContent = m.viewers.length > 1 ? `Guardano: ${m.viewers.join(', ')}` : '';
    const take = $('#v-take');
    take.textContent = m.you ? 'Lascia il comando' : 'Prendi il comando';
    if (m.host.state === 'failed') this.msg(m.host.msg);
    else if (m.host.state === 'starting') this.msg('Apertura del programma sul principale…');
    else if (!m.you && m.controller) this.msg(`Comanda ${m.controller}: puoi prendere il comando quando smette di usarlo.`);
    else this.msg('');
  }

  async onFrame(blob) {
    // Si disegna solo l'ultima immagine arrivata (rete lenta: niente ritardo che si accumula).
    this.pending = blob;
    if (this.drawing) return;
    this.drawing = true;
    while (this.pending) {
      const b = this.pending;
      this.pending = null;
      try {
        const bmp = await createImageBitmap(b);
        if (!(this.state && this.state.w) && (this.canvas.width !== bmp.width || this.canvas.height !== bmp.height)) {
          this.canvas.width = bmp.width;
          this.canvas.height = bmp.height;
          this.fit();
        }
        this.ctx.drawImage(bmp, 0, 0, this.canvas.width, this.canvas.height);
        bmp.close && bmp.close();
      } catch (_) {}
    }
    this.drawing = false;
  }

  pos(e) {
    const r = this.canvas.getBoundingClientRect();
    return { x: Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), y: Math.min(1, Math.max(0, (e.clientY - r.top) / r.height)) };
  }

  bind() {
    const c = this.canvas;
    c.addEventListener('contextmenu', (e) => e.preventDefault());
    c.addEventListener('pointerdown', (e) => {
      this.stage.focus();
      c.setPointerCapture(e.pointerId);
      this.send({ t: 'down', b: e.button, ...this.pos(e) });
      e.preventDefault();
    });
    c.addEventListener('pointerup', (e) => { this.send({ t: 'up', b: e.button, ...this.pos(e) }); e.preventDefault(); });
    c.addEventListener('pointermove', (e) => {
      // Al massimo ~30 movimenti al secondo, l'ultimo arriva sempre.
      this.lastPos = this.pos(e);
      if (this.moveTimer) return;
      this.moveTimer = setTimeout(() => { this.moveTimer = null; this.send({ t: 'move', ...this.lastPos }); }, 33);
    });
    c.addEventListener('wheel', (e) => {
      e.preventDefault();
      const steps = Math.sign(e.deltaY) * Math.max(1, Math.round(Math.abs(e.deltaY) / 100));
      if (steps) this.send({ t: 'wheel', dy: steps, ...this.pos(e) });
    }, { passive: false });
    this.onKey = (e) => {
      if (document.activeElement !== this.stage || $('#dlg').open) return;
      if (e.key === 'Escape' && document.fullscreenElement && e.type === 'keydown' && e.shiftKey) return;
      const printable = e.key.length === 1 && (!(e.ctrlKey || e.metaKey) || (e.ctrlKey && e.altKey));
      e.preventDefault();
      if (printable) {
        if (e.type === 'keydown') this.send({ t: 'text', text: e.key });
        return;
      }
      this.send({ t: 'key', code: e.code, down: e.type === 'keydown' });
    };
    window.addEventListener('keydown', this.onKey, true);
    window.addEventListener('keyup', this.onKey, true);
    $('#v-take').onclick = () => this.send({ t: this.state && this.state.you ? 'release' : 'take' });
    $('#v-full').onclick = () => {
      document.body.classList.add('fullscreen');
      (document.documentElement.requestFullscreen ? document.documentElement.requestFullscreen() : Promise.resolve()).catch(() => {});
      this.stage.focus();
    };
    this.onFs = () => { if (!document.fullscreenElement) document.body.classList.remove('fullscreen'); };
    document.addEventListener('fullscreenchange', this.onFs);
    this.ro = new ResizeObserver(() => this.fit());
    this.ro.observe(this.stage);
    this.stage.focus();
  }
}

// ------------------------------------------------------------ attività e code

const JOB_STATE = { queued: ['In coda', ''], waiting_confirm: ['Tocca a te: posiziona l\'originale', 'warn'], running: ['In corso', 'blue'], done: ['Fatto', 'ok'], failed: ['Non riuscito', 'bad'], cancelled: ['Annullato', ''] };

async function pageActivity(main, _arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  main.innerHTML = `<div class="head"><div><h1>Attività e code</h1><p class="sub">Scansioni e stampe sui dispositivi AutoShare di ${esc(S.current.name)}</p></div></div><div id="jobs"></div>`;
  async function draw() {
    const devs = (await srv('/devices')).filter((d) => d.mode === 'auto_share' && (d.kind === 'scanner' || d.kind === 'printer'));
    const lists = await Promise.all(devs.map((d) => srv(`/devices/${enc(d.key)}/jobs`).catch(() => [])));
    if (!alive()) return;
    const jobs = lists.flat();
    if (!jobs.length) {
      $('#jobs').innerHTML = '<div class="empty">Nessun lavoro in coda. Le scansioni e le stampe chieste da qui compaiono in questa pagina.</div>';
      return;
    }
    $('#jobs').innerHTML = `<table><thead><tr><th>Lavoro</th><th>Dispositivo</th><th>Postazione</th><th>Stato</th><th></th></tr></thead><tbody>${jobs
      .map((j) => {
        const [l, c] = JOB_STATE[j.state] || [j.state, ''];
        const mine = j.client === S.me.name;
        const pos = j.state === 'queued' && j.position ? ` · ${j.position}° in coda` : '';
        const a = [];
        if (mine && j.needs_confirm) a.push(`<button class="btn p" type="button" data-confirm="${esc(j.id)}">Originale posizionato</button>`);
        if (j.has_result) a.push(`<a class="btn p" href="/api/p/s/jobs/${enc(j.id)}/result" download="${esc(j.result_name || 'scansione')}">Scarica</a>`);
        if (mine && !['done', 'failed', 'cancelled'].includes(j.state)) a.push(`<button class="btn danger" type="button" data-cancel="${esc(j.id)}">Annulla</button>`);
        return `<tr><td><b>${esc(j.title)}</b>${j.error ? `<div class="meta">${esc(j.error)}</div>` : ''}</td><td>${esc(j.device_name)}</td><td>${esc(j.client)}${mine ? ' (tu)' : ''}</td>
          <td><span class="pill ${c}">${esc(l)}</span><span class="meta">${pos}</span></td><td><div class="actions">${a.join('')}</div></td></tr>`;
      })
      .join('')}</tbody></table>`;
    $('#jobs').querySelectorAll('[data-confirm]').forEach((b) => (b.onclick = async () => { await act(() => srv(`/jobs/${b.dataset.confirm}/confirm`, { method: 'POST' }), 'Scansione avviata'); draw(); }));
    $('#jobs').querySelectorAll('[data-cancel]').forEach((b) => (b.onclick = async () => { await act(() => srv(`/jobs/${b.dataset.cancel}`, { method: 'DELETE' }), 'Lavoro annullato'); draw(); }));
  }
  await draw();
  every(2000, () => { if (!document.hidden) draw().catch(() => {}); });
}

// ------------------------------------------------------------ principali

async function pageServers(main, _arg, alive) {
  await loadState();
  const known = S.known;
  main.innerHTML = `<div class="head"><div><h1>Principali</h1><p class="sub">I PC che condividono i dispositivi. Questa postazione è <b>${esc(S.me.name)}</b> · identificativo ${esc(S.me.id || '—')}</p></div>
      <button class="btn p" type="button" id="search">Cerca in rete</button></div>
    <h2>Abbinati</h2>
    ${known.length ? `<table><thead><tr><th>Nome</th><th>Identificativo</th><th>Ultimo indirizzo</th><th></th></tr></thead><tbody>${known
      .map((k) => `<tr><td><b>${esc(k.name)}</b>${S.current && S.current.id === k.id ? ' <span class="pill ok">in uso</span>' : ''}</td><td class="meta">${esc(k.id)}</td><td>${esc(k.last_addr)}</td>
        <td><div class="actions"><button class="btn" type="button" data-use="${esc(k.id)}">Usa questo</button><button class="btn danger" type="button" data-forget="${esc(k.id)}">Dimentica</button></div></td></tr>`)
      .join('')}</tbody></table>` : '<div class="empty">Nessun principale abbinato. Cerca in rete e abbinane uno: il principale deve accettare questa postazione.</div>'}
    <h2>In rete</h2><div id="found"><p class="meta">Premi «Cerca in rete».</p></div>`;
  main.querySelectorAll('[data-use]').forEach((b) => (b.onclick = async () => { if (await ensureConnected(b.dataset.use)) { toast(`Collegato a ${S.current.name}`); location.hash = '#/dispositivi'; } else toast(S.lastError, true); }));
  main.querySelectorAll('[data-forget]').forEach((b) => (b.onclick = async () => {
    if (!confirm('Dimenticare questo principale? Per riusarlo servirà un nuovo abbinamento.')) return;
    await act(() => call('/api/forget', { method: 'POST', json: { server: b.dataset.forget } }), 'Principale dimenticato');
    S.current = null; route();
  }));
  $('#search').onclick = async () => {
    $('#found').innerHTML = '<p class="meta">Ricerca nella rete locale…</p>';
    const found = await act(() => call('/api/discover'));
    if (!alive() || !found) return;
    $('#found').innerHTML = found.length ? `<table><thead><tr><th>Nome</th><th>Indirizzo</th><th>Versione</th><th></th></tr></thead><tbody>${found
      .map((f) => `<tr><td><b>${esc(f.name)}</b><div class="meta">${esc(f.id)}</div></td><td>${esc(f.addr)}</td><td>${esc(f.version)}</td>
        <td><div class="actions">${f.known ? `<button class="btn" type="button" data-use="${esc(f.id)}">Usa questo</button>` : `<button class="btn p" type="button" data-pair="${esc(f.addr)}">Abbina</button>`}</div></td></tr>`)
      .join('')}</tbody></table>` : '<div class="empty">Nessun principale risponde. Sono accesi e con LanUSB aperto? Se la rete blocca la ricerca, abbinalo con il nome o l\'indirizzo: <button class="btn" type="button" id="manual">Indica a mano…</button></div>';
    $('#found').querySelectorAll('[data-pair]').forEach((b) => (b.onclick = () => pairFlow(b.dataset.pair)));
    $('#found').querySelectorAll('[data-use]').forEach((b) => (b.onclick = async () => { if (await ensureConnected(b.dataset.use)) location.hash = '#/dispositivi'; }));
    const m = $('#manual');
    if (m) m.onclick = () => { const a = prompt('Nome o indirizzo del principale (es. 192.168.1.20):'); if (a) pairFlow(a.trim()); };
  };
}

async function pairFlow(addr) {
  let first;
  try {
    first = await call('/api/pair', { method: 'POST', json: { addr } });
  } catch (e) {
    return toast(e.message, true);
  }
  if (first.status === 'approved') {
    toast(`Abbinato a ${first.server_name}`);
    await ensureConnected(first.server_id);
    location.hash = '#/dispositivi';
    return;
  }
  let stop = false;
  const p = dialog(`<h3>Abbinamento con ${esc(first.server_name)}</h3>
    <p>Sul principale compare la richiesta di <b>${esc(first.name)}</b>. Controlla che il codice sia lo stesso e fai accettare:</p>
    <div class="code">${esc(first.code)}</div>
    <p class="meta" id="pair-state">In attesa di approvazione…</p>
    <div class="dlg-actions"><button class="btn" value="">Chiudi</button></div>`);
  p.then(() => (stop = true));
  const deadline = Date.now() + 10 * 60 * 1000;
  while (!stop && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 2500));
    if (stop) break;
    let r;
    try { r = await call('/api/pair', { method: 'POST', json: { addr } }); } catch (e) { const s = $('#pair-state'); if (s) s.textContent = e.message; continue; }
    if (r.status === 'approved') {
      closeDialog();
      toast(`${r.server_name} ha accettato questa postazione`);
      await ensureConnected(r.server_id);
      location.hash = '#/dispositivi';
      route();
      return;
    }
    if (r.status === 'rejected') {
      const s = $('#pair-state');
      if (s) s.textContent = 'Il principale ha rifiutato questa postazione.';
      return;
    }
  }
}

// ------------------------------------------------------------ postazioni (sul principale)

const CLIENT_STATE = { pending: ['In attesa', 'warn'], approved: ['Accettata', 'ok'], rejected: ['Rifiutata', 'bad'] };

async function pageClients(main, _arg, alive) {
  main.innerHTML = `<div class="head"><div><h1>Postazioni</h1><p class="sub">I PC che possono usare i dispositivi di questo principale. Accetta solo quelli che riconosci (stesso codice sulla postazione).</p></div></div><div id="clients"></div>`;
  async function draw() {
    const list = await loc('/clients');
    if (!alive()) return;
    const order = { pending: 0, approved: 1, rejected: 2 };
    list.sort((a, b) => order[a.status] - order[b.status] || a.name.localeCompare(b.name));
    const pend = list.filter((c) => c.status === 'pending').length;
    const badge = $('#pending-badge'); badge.hidden = !pend; badge.textContent = pend;
    $('#clients').innerHTML = list.length ? `<table><thead><tr><th>Postazione</th><th>Codice</th><th>Stato</th><th>Ultimo contatto</th><th></th></tr></thead><tbody>${list
      .map((c) => {
        const [l, cls] = CLIENT_STATE[c.status] || [c.status, ''];
        const a = [];
        if (c.status !== 'approved') a.push(`<button class="btn p" type="button" data-do="approve" data-id="${esc(c.id)}">Accetta</button>`);
        if (c.status !== 'rejected') a.push(`<button class="btn" type="button" data-do="reject" data-id="${esc(c.id)}">Rifiuta</button>`);
        a.push(`<button class="btn" type="button" data-do="rename" data-id="${esc(c.id)}">Rinomina</button><button class="btn danger" type="button" data-do="remove" data-id="${esc(c.id)}">Rimuovi</button>`);
        return `<tr><td><b>${esc(c.name)}</b><div class="meta">${esc(c.id)} · ${esc(c.last_ip)}</div></td><td><b>${esc(c.code)}</b></td><td><span class="pill ${cls}">${l}</span></td><td class="meta">${esc((c.last_seen || '').replace('T', ' ').slice(0, 16))}</td><td><div class="actions">${a.join('')}</div></td></tr>`;
      })
      .join('')}</tbody></table>` : '<div class="empty">Nessuna postazione ha ancora chiesto di collegarsi.</div>';
    $('#clients').querySelectorAll('[data-do]').forEach((b) => (b.onclick = async () => {
      const id = enc(b.dataset.id);
      if (b.dataset.do === 'approve') await act(() => loc(`/clients/${id}/approve`, { method: 'POST' }), 'Postazione accettata');
      if (b.dataset.do === 'reject') await act(() => loc(`/clients/${id}/reject`, { method: 'POST' }), 'Postazione rifiutata');
      if (b.dataset.do === 'remove' && confirm('Rimuovere la postazione? Dovrà chiedere di nuovo l\'abbinamento.')) await act(() => loc(`/clients/${id}`, { method: 'DELETE' }), 'Postazione rimossa');
      if (b.dataset.do === 'rename') { const n = prompt('Nuovo nome della postazione:'); if (n) await act(() => loc(`/clients/${id}/rename`, { method: 'POST', json: { name: n } }), 'Nome cambiato'); }
      draw();
    }));
  }
  await draw();
  every(3000, () => { if (!document.hidden) draw().catch(() => {}); });
}

// ------------------------------------------------------------ aggiornamenti (sul principale)

async function pageUpdates(main, _arg, alive) {
  async function draw() {
    let st;
    try { st = await loc('/update/status'); } catch (e) { main.innerHTML = `<div class="head"><div><h1>Aggiornamenti</h1></div></div><div class="empty">${esc(e.message)}</div>`; return; }
    if (!alive()) return;
    const v = (x) => (x ? (typeof x === 'string' ? x : x.join ? x.join('.') : `${x.major}.${x.minor}.${x.patch}`) : '—');
    const newer = st.latest && v(st.latest) !== v(st.current);
    main.innerHTML = `<div class="head"><div><h1>Aggiornamenti</h1><p class="sub">Le versioni arrivano da GitHub sul principale; le postazioni si allineano da sole.</p></div></div>
      <div class="card"><div class="row"><div style="flex:1"><div class="name">LanUSB ${esc(v(st.current))}</div>
        <div class="meta">${st.last_check ? 'Ultimo controllo: ' + esc(st.last_check.replace('T', ' ').slice(0, 16)) : 'Mai controllato'}</div></div>
        <span class="pill ${newer ? 'warn' : 'ok'}">${newer ? 'Disponibile ' + esc(v(st.latest)) : 'Aggiornato'}</span></div>
        ${st.last_error ? `<div class="pill bad">${esc(st.last_error)}</div>` : ''}
        ${newer && st.notes ? `<div class="text" style="white-space:pre-wrap">${esc(st.notes)}</div>` : ''}
        <div class="actions"><button class="btn" type="button" id="u-check">Controlla ora</button>${newer ? `<button class="btn p" type="button" id="u-install" ${st.installing ? 'disabled' : ''}>${st.installing ? 'Installazione…' : 'Aggiorna ora'}</button>` : ''}</div></div>`;
    $('#u-check').onclick = async () => { await act(() => loc('/update/check', { method: 'POST' }), 'Controllo fatto'); draw(); };
    const i = $('#u-install');
    if (i) i.onclick = async () => { if (confirm('Aggiornare ora? Il servizio si riavvia: le postazioni collegate aspettano qualche secondo.')) { await act(() => loc('/update/install', { method: 'POST' }), 'Aggiornamento avviato'); draw(); } };
  }
  await draw();
}

// ------------------------------------------------------------ avvio

$('#conn').onclick = () => (location.hash = '#/principali');
window.addEventListener('hashchange', route);
const ping = () => fetch('/api/ping', { method: 'POST', credentials: 'same-origin' }).catch(() => {});
setInterval(ping, 5000);
ping();
// Sul principale: avviso delle postazioni in attesa in ogni pagina.
setInterval(async () => {
  if (!S.local || document.hidden) return;
  try {
    const n = (await loc('/clients')).filter((c) => c.status === 'pending').length;
    const b = $('#pending-badge'); b.hidden = !n; b.textContent = n;
  } catch (_) {}
}, 5000);

loadState().then(route).catch((e) => ($('#view').innerHTML = `<div class="empty">${esc(e.message)}</div>`));
