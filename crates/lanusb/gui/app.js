// LanUSB · interfaccia grafica. Parla solo con il server locale di
// `lanusb gui`, che gira le richieste al principale con l'accesso della
// postazione.
'use strict';

// Lingua: la sceglie lanusb (Impostazioni o sistema); /lang.js porta i testi
// delle lingue diverse da italiano e inglese.
const IT = LINGUA === 'it';
const L = (it, en) => (IT ? it : LX(en, it));
if (!IT) {
  document.querySelectorAll('[data-en]').forEach((e) => (e.textContent = LX(e.dataset.en, e.textContent)));
  document.querySelectorAll('[data-en-title]').forEach((e) => (e.title = LX(e.dataset.enTitle)));
  document.querySelectorAll('[data-en-aria]').forEach((e) => e.setAttribute('aria-label', LX(e.dataset.enAria)));
}
const nth = (n) => L(`${n}°`, `#${n}`);

const S = { me: { name: '', id: '' }, local: false, current: null, known: [], devices: [], uses: [], connecting: null, viewer: null, timer: null, renderSeq: 0 };

// ------------------------------------------------------------ utilità

const $ = (s, r = document) => r.querySelector(s);
const esc = (v) => String(v ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const enc = encodeURIComponent;
/** Chi tiene il dispositivo in USB fisico. */
const holderOf = (d) => (d.state && d.state.holder && d.state.holder.client) || '';
// Nome di file accettato da Windows (come exchange::fix_file_name sul server):
// i file che arrivano da Linux o macOS possono avere : ? " < > | * o chiamarsi
// CON, NUL, COM1… Le lettere accentate e gli altri caratteri restano.
function fixName(n) {
  let s = String(n).split(/[\\/]/).pop().replace(/[\u0000-\u001f\u007f-\u009f:*?"<>|]/g, '_').trim().replace(/^\.+/, '').replace(/[. ]+$/, '');
  const bytes = (t) => new TextEncoder().encode(t).length;
  if (bytes(s) > 200) {
    const m = /^(.*?)(\.[^.]{1,10})?$/.exec(s), ext = m[2] || '';
    let stem = [...m[1]];
    while (stem.length && bytes(stem.join('') + ext) > 200) stem.pop();
    s = stem.join('').trimEnd() + ext;
  }
  if (!s) return 'file';
  return /^(con|prn|aux|nul|conin\$|conout\$|com\d|lpt\d)$/i.test(s.split('.')[0].trimEnd()) ? `_${s}` : s;
}

// Pagine già viste: si mostrano subito con i dati in memoria (fino a 2
// minuti) e si aggiornano dietro, senza aspettare la rete a ogni cambio di
// pagina. I controlli periodici e i pulsanti «Aggiorna» vanno sempre in rete.
const CACHE = new Map();
const CACHE_MS = 120000;
// Dati costosi da rifare: solo con il pulsante della pagina.
const NO_AUTO_REFRESH = ['/api/doctor'];

async function call(path, opts = {}) {
  const get = !opts.method || opts.method === 'GET';
  if (!get) CACHE.clear();
  if (get && S.cacheOk && !opts.fresh) {
    const c = CACHE.get(path);
    if (c && Date.now() - c.t < CACHE_MS) {
      if (Date.now() - c.t > 3000 && !c.busy && !NO_AUTO_REFRESH.includes(path)) revalidate(path, c);
      return structuredClone(c.data);
    }
  }
  const data = await fetchApi(path, opts);
  if (get && !(data instanceof Response)) CACHE.set(path, { t: Date.now(), data: structuredClone(data) });
  return data;
}

// Dati nuovi arrivati dietro: si ridisegna la pagina solo se sono cambiati.
async function revalidate(path, c) {
  c.busy = true;
  const seq = S.renderSeq;
  try {
    const data = await fetchApi(path, {});
    const changed = JSON.stringify(data) !== JSON.stringify(c.data);
    CACHE.set(path, { t: Date.now(), data: structuredClone(data) });
    if (changed && seq === S.renderSeq && !$('#dlg').open) route({ quiet: true });
  } catch (_) {
    c.busy = false;
  }
}

async function fetchApi(path, opts = {}) {
  const o = { credentials: 'same-origin', ...opts, headers: { ...(opts.headers || {}) } };
  delete o.fresh;
  if (o.json !== undefined) {
    o.body = JSON.stringify(o.json);
    o.headers['content-type'] = 'application/json';
    delete o.json;
  }
  let r;
  try { r = await fetch(path, o); } catch (e) {
    if (e.name === 'AbortError') throw e;
    // «Failed to fetch»: il programma dietro la finestra non c'è più.
    checkAlive();
    throw new Error(L('LanUSB non risponde', 'LanUSB does not answer'));
  }
  if (!r.ok) {
    let m = '';
    try { m = (await r.json()).error; } catch (_) { m = r.statusText; }
    throw new Error(m || L(`errore ${r.status}`, `error ${r.status}`));
  }
  const ct = r.headers.get('content-type') || '';
  if (ct.includes('json')) return r.json();
  return r;
}
const srv = (p, o) => call('/api/p/s' + p, o);
const loc = (p, o) => call('/api/p/local' + p, o);

// Registro del client: avvisi mostrati ed errori della finestra.
const note = (level, text) => { fetch('/api/client-log', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ level, text: String(text) }) }).catch(() => {}); };
window.addEventListener('error', (e) => { if (e.message) note('error', `${e.message} (${(e.filename || '').split('/').pop()}:${e.lineno})`); });
window.addEventListener('unhandledrejection', (e) => note('error', (e.reason && e.reason.message) || e.reason));

function toast(msg, bad = false) {
  note(bad ? 'error' : 'info', msg);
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

const KIND = L(
  { printer: 'Stampante', scanner: 'Scanner', webcam: 'Webcam', still_camera: 'Fotocamera', storage: 'Memoria', audio: 'Audio', input: 'Mouse/tastiera', bluetooth: 'Bluetooth', network: 'Scheda Wi‑Fi', other: 'Dispositivo' },
  { printer: 'Printer', scanner: 'Scanner', webcam: 'Webcam', still_camera: 'Camera', storage: 'Storage', audio: 'Audio', input: 'Mouse/keyboard', bluetooth: 'Bluetooth', network: 'Wi‑Fi adapter', other: 'Device' },
);
// Funzioni dei dispositivi compositi (server 0.3.9 e successivi).
const FUNC = L(
  { print: 'stampa', scan: 'scansione', fax: 'fax', card_reader: 'lettore di schede', storage: 'memoria', camera: 'fotocamera', video: 'video', audio: 'audio', input: 'input', smart_card: 'smart card', serial: 'porta seriale', bluetooth: 'Bluetooth', network: 'rete' },
  { print: 'print', scan: 'scan', fax: 'fax', card_reader: 'card reader', storage: 'storage', camera: 'camera', video: 'video', audio: 'audio', input: 'input', smart_card: 'smart card', serial: 'serial port', bluetooth: 'Bluetooth', network: 'network' },
);
function kindText(d) {
  const f = Array.isArray(d.functions) ? d.functions : [];
  if (f.includes('print') && f.includes('scan')) return L('Multifunzione', 'Multifunction') + ': ' + f.map((x) => FUNC[x] || x).join(' · ');
  if (f.includes('smart_card')) return L('Lettore di smart card', 'Smart card reader');
  if (f.length > 1) return `${KIND[d.kind] || d.kind} (${f.map((x) => FUNC[x] || x).join(' · ')})`;
  return KIND[d.kind] || d.kind;
}
const ICONS = {
  printer: '<path d="M7 8V3h10v5M6 17H4v-7a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v7h-2M7 14h10v7H7z"/>',
  scanner: '<rect x="3" y="9" width="18" height="10" rx="2"/><path d="M3 13h18M7 9l2-4h6l2 4"/>',
  webcam: '<circle cx="12" cy="10" r="6"/><circle cx="12" cy="10" r="2"/><path d="M8 21h8M12 16v5"/>',
  still_camera: '<path d="M4 8h3l2-3h6l2 3h3v11H4z"/><circle cx="12" cy="13" r="3.5"/>',
  storage: '<rect x="6" y="3" width="12" height="18" rx="2"/><path d="M10 7h4"/>',
  audio: '<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M6 11a6 6 0 0 0 12 0M12 17v4M9 21h6"/>',
  bluetooth: '<path d="M7 7l10 10-5 4V3l5 4L7 17"/>',
  network: '<path d="M2 9a15 15 0 0 1 20 0M5 12.5a10 10 0 0 1 14 0M8.5 16a5 5 0 0 1 7 0"/><circle cx="12" cy="19.5" r="1"/>',
  other: '<path d="M12 3v12M9 6l3-3 3 3M7 12v3a5 5 0 0 0 10 0v-3"/>',
};
const icon = (k) => `<svg viewBox="0 0 24 24">${ICONS[k] || ICONS.other}</svg>`;
// Immagine vera del dispositivo (dalla 0.3.12) o il disegno del tipo.
const imageUrl = (d) => `/api/p/s/devices/${enc(d.key)}/image?v=${enc(d.image)}`;
const deviceIcon = (d) => d.image
  ? `<div class="ico photo"><img src="${imageUrl(d)}" alt="" loading="lazy" data-kind="${esc(d.kind)}"></div>`
  : `<div class="ico model">${M3.html(d)}</div>`;
// Gaming e maker (dalla 0.3.7): categoria riconosciuta e uso.
const SPECIAL = L(
  { midi: '🎹 MIDI', tablet: '✏️ Tavoletta grafica', deck: '🎛 Tastierino', barcode: '🏷 Lettore di codici', ups: '🔋 Gruppo di continuità', radio: '📡 Radio', controller: '🎮 Controller', sim_rig: '🏎 Volante/simulatore', vr: '🥽 VR', printer3d: '🧱 Stampante 3D', laser: '🔦 Laser', cnc: '🛠 CNC', serial: '🔌 Porta seriale', license_key: '🔑 Chiave di licenza' },
  { midi: '🎹 MIDI', tablet: '✏️ Drawing tablet', deck: '🎛 Macro keypad', barcode: '🏷 Barcode reader', ups: '🔋 UPS', radio: '📡 Radio', controller: '🎮 Controller', sim_rig: '🏎 Wheel/sim gear', vr: '🥽 VR', printer3d: '🧱 3D printer', laser: '🔦 Laser', cnc: '🛠 CNC', serial: '🔌 Serial port', license_key: '🔑 License key' },
);
const USAGE_OPTS = () => [
  ['', L('Automatico', 'Automatic')],
  ['standard', L('Normale', 'Standard')],
  ['gaming', L('Sempre pronto (gaming, MIDI, tavolette)', 'Always ready (gaming, MIDI, tablets)')],
  ['long_jobs', L('Lavori lunghi', 'Long jobs')],
  ['license', L('Chiave di licenza', 'License key')],
];
const USAGE_HINT = {
  gaming: () => L('Sempre pronto: non viene rilasciato per inattività; sul server Linux niente sospensione USB.', 'Always ready: not released for inactivity; no USB suspend on a Linux server.'),
  long_jobs: () => L('Lavori lunghi: finché passano dati il lavoro non viene interrotto (fino a 48 ore).', 'Long jobs: while data flows the job is not interrupted (up to 48 hours).'),
  license: () => L('Chiave di licenza: un PC alla volta in USB fisico; non viene mai rilasciata per inattività e a chi la chiede passa solo dopo almeno 5 minuti di preavviso.', 'License key: one PC at a time over physical USB; it is never released for inactivity, and it is handed over only after at least 5 minutes’ notice.'),
};
const dur = (ms) => { const s = Math.round((ms || 0) / 1000); return s < 60 ? `${s} s` : s < 3600 ? `${Math.floor(s / 60)} min` : `${Math.floor(s / 3600)} h ${Math.floor((s % 3600) / 60)} min`; };

// ------------------------------------------------------------ dialoghi

/** Una conferma con la grafica di LanUSB: la prima frase fa da titolo. */
function sure(text, o = {}) { return askBox(text, o).then((v) => v !== null); }
/** Chiede un testo; `null` se si annulla. */
function typed(text, value = '', o = {}) { return askBox(text, { ...o, value: value == null ? '' : String(value) }); }
function askBox(text, { value, ok } = {}) {
  const t = String(text).trim(), m = /^([^\n]*?[?:])\s*([\s\S]*)$/.exec(t), head = m ? m[1].replace(/:$/, '') : t, rest = m ? m[2] : '';
  // Il verbo del pulsante si ricava dall'italiano o dall'inglese: nelle altre lingue può stare in fondo.
  const src = LX.source(String(text)).trim(), first = src.split(/\s/)[0];
  const VERB = { Eliminare: 'Elimina', Rimuovere: 'Rimuovi', Togliere: 'Togli', Dimenticare: 'Dimentica', Scollegare: 'Scollega', Collegare: 'Collega', Riavviare: 'Riavvia', Aggiornare: 'Aggiorna', Ripristinare: 'Ripristina', Prendere: 'Prendi', Stampare: 'Stampa', Annullare: 'Conferma' }, VERBS = L({}, { Delete: 'Delete', Remove: 'Remove', Forget: 'Forget', Disconnect: 'Disconnect', Connect: 'Connect', Restart: 'Restart', Update: 'Update', Restore: 'Restore', Take: 'Take', Print: 'Print' });
  const bad = /^(Eliminare|Rimuovere|Togliere|Dimenticare|Delete|Remove|Forget)$/.test(first), field = value !== undefined;
  const d = document.createElement('dialog'); d.className = 'askb'; d.setAttribute('aria-labelledby', 'askb-t');
  d.innerHTML = `<form method="dialog"><h3 id="askb-t">${esc(head)}</h3>${rest ? `<p>${esc(rest).replace(/\n+/g, '<br>')}</p>` : ''}${field ? `<input type="${/password/i.test(src.split('\n')[0]) ? 'password' : 'text'}" name="v" autocomplete="off" aria-labelledby="askb-t">` : ''}<div class="actions"><button class="btn" value="">${L('Annulla', 'Cancel')}</button><button class="btn ${bad ? 'askb-bad' : 'p'}" value="ok">${esc(ok || (!field && (VERB[first] || VERBS[first])) || (field ? 'OK' : L('Conferma', 'Confirm')))}</button></div></form>`;
  document.body.append(d); const i = d.querySelector('input'), [no, yes] = d.querySelectorAll('button'), was = document.activeElement;
  if (i) { i.value = value; i.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); yes.click(); } }; }
  // I tasti qui dentro non devono comandare la pagina sotto.
  d.addEventListener('keydown', (e) => e.stopPropagation());
  return new Promise((done) => {
    d.onclose = () => { d.remove(); if (was && was.focus && was.isConnected) was.focus({ preventScroll: true }); done(d.returnValue === 'ok' ? (i ? i.value : '') : null); };
    d.showModal(); if (i) { i.focus(); i.select(); } else (bad ? no : yes).focus();
  });
}

function dialog(html, { wide = false, cls = '', onOpen } = {}) {
  const d = $('#dlg');
  d.className = [wide ? 'wide' : '', cls].filter(Boolean).join(' ');
  $('#dlg-form').innerHTML = html;
  return new Promise((resolve) => {
    const done = (v) => { d.removeEventListener('close', onClose); resolve(v); };
    const onClose = () => done(d.returnValue || '');
    d.addEventListener('close', onClose);
    d.returnValue = '';
    d.showModal();
    onOpen && onOpen(d);
    fxDialog(d);
  });
}
const closeDialog = (v = '') => { const d = $('#dlg'); if (d.open) d.close(v); };
const formData = () => Object.fromEntries(new FormData($('#dlg-form')).entries());

// ------------------------------------------------------------ stato e collegamento

async function loadState() {
  const st = await call('/api/state');
  S.me = st.me; S.local = st.local_server; S.current = st.current; S.known = st.known || []; S.version = st.version; S.os = st.os;
  document.body.classList.toggle('local', S.local);
  $('#me').textContent = `· ${S.me.name}${S.local ? L(' (server)', ' (server)') : ''}`;
  $('#ver').textContent = S.version ? `· ${L('versione', 'version')} ${S.version}` : '';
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
    c.textContent = err ? L('Server non raggiungibile', 'Server unreachable') : L('Nessun server', 'No server');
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
  // Server di questo PC fermo (crash o spento): si può riaccendere da qui.
  if (S.local && /127\.0\.0\.1|localhost/.test(S.lastError || '')) {
    main.innerHTML = `<div class="head"><div><h1>${L('Il server di questo PC non risponde', 'This PC\'s server does not answer')}</h1><p class="sub">${L('LanUSB prova a riavviarlo da solo. Se non riparte, riavvialo da qui.', 'LanUSB is trying to restart it on its own. If it does not come back, restart it from here.')}</p><p class="meta">${esc(S.lastError || '')}</p></div></div>
      <div class="actions"><button class="btn p" type="button" id="srv-restart">${L('Riavvia il server', 'Restart the server')}</button><button class="btn" type="button" id="retry">${L('Riprova', 'Retry')}</button><a class="btn" href="#/diagnostica">${L('Diagnostica', 'Diagnostics')}</a></div>`;
    $('#retry').onclick = () => route();
    $('#srv-restart').onclick = async () => {
      const b = $('#srv-restart');
      b.disabled = true;
      b.textContent = L('Riavvio in corso…', 'Restarting…');
      let r = await act(() => call('/api/server/restart', { method: 'POST' }));
      if (!(r && r.ok)) {
        // Senza permessi non è partito: riparazione con l'amministratore.
        toast(L('Serve la conferma di amministratore…', 'Administrator confirmation needed…'));
        r = await act(() => call('/api/doctor/fix', { method: 'POST', json: { ids: ['service'] } }));
      }
      setTimeout(() => route(), 1500);
    };
    // Ricontrolla da sola: appena il server riparte si torna alla pagina.
    every(5000, async () => { if (await ensureConnected()) route(); });
    return;
  }
  // Il messaggio del servizio è pensato per la riga di comando: qui si abbina con i pulsanti.
  const why = (S.lastError || L('Questo client non è ancora collegato a un server.', 'This client is not connected to a server yet.')).replace(/\s*(Abbinal[ao] con|Pair it with):.*$/s, '').replace(/^./, (c) => c.toUpperCase());
  main.innerHTML = `<div class="head"><div><h1>${L('Nessun server', 'No server')}</h1><p class="sub">${esc(why)}</p></div></div>
    <div class="actions"><a class="btn p" href="#/principali">${L('Cerca e abbina un server', 'Find and pair a server')}</a><button class="btn" type="button" id="retry">${L('Riprova', 'Retry')}</button></div>`;
  $('#retry').onclick = () => route();
  wakeOffer(main.querySelector('.actions'));
}

// ------------------------------------------------------------ navigazione

const PAGES = { strumenti: pageKit, scatto: pageTether, clienti: pageGuests, lanchoice: pageLanChoice, etichette: pageLabels, mouse: pageDesk, trasmetti: pageCast, cabina: pageBooth, condivisi: pageShared, dispositivi: pageDevices, programmi: pageApps, app: pageViewer, float: pageFloat, stampa: pagePrint, invia: pageSendFiles, attivita: pageActivity, principali: pageServers, postazioni: pageClients, aggiornamenti: pageUpdates, impostazioni: pageSettings, diagnostica: pageDoctor, disco: pageDisk, bluetooth: pageBluetooth, rete: pageNetwork, regia: pageRegia, statistiche: pageUsage };

function parseHash() {
  const h = location.hash.replace(/^#\/?/, '');
  const [path, query] = h.split('?');
  const parts = path.split('/').filter(Boolean);
  return { page: parts[0] || 'dispositivi', arg: parts.slice(1).map(decodeURIComponent).join('/'), q: new URLSearchParams(query || '') };
}

async function route(how = {}) {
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
  if (page === 'strumenti') newsSeen();
  document.querySelectorAll('.nav a').forEach((a) => a.classList.toggle('sel', a.dataset.r === (page === 'app' ? 'programmi' : ['cabina', 'scatto', 'clienti', 'lanchoice', 'etichette', 'regia', 'rete', 'mouse'].includes(page) ? 'strumenti' : page)));
  const main = $('#view');
  const seq = ++S.renderSeq;
  // «Caricamento…» solo se la pagina non si disegna subito (con i dati in
  // memoria è immediata).
  const before = main.innerHTML;
  const wait = how.quiet ? null : setTimeout(() => { if (seq === S.renderSeq && main.innerHTML === before) main.innerHTML = `<p class="meta">${L('Caricamento…', 'Loading…')}</p>`; }, 150);
  const fn = PAGES[page] || pageDevices;
  if (S.page !== undefined && S.page !== page + arg && !fxCalm()) {
    main.classList.add('enter');
    clearTimeout(S.entering);
    S.entering = setTimeout(() => main.classList.remove('enter'), 600);
  }
  S.page = page + arg;
  S.cacheOk = true;
  try {
    await fn(main, arg, () => seq === S.renderSeq);
  } catch (e) {
    if (seq === S.renderSeq) main.innerHTML = `<div class="empty">${esc(e.message)}</div>`;
  } finally {
    if (seq === S.renderSeq) S.cacheOk = false;
    clearTimeout(wait);
  }
}

function every(msecs, fn) {
  clearInterval(S.timer);
  S.timer = setInterval(fn, msecs);
}

// ------------------------------------------------------------ dispositivi

async function refreshUses() {
  try { S.uses = await call('/api/uses'); } catch (_) { S.uses = []; }
  try { S.fav = await call('/api/favorites'); } catch (_) { S.fav = { favorites: [], paused: false }; }
  try { S.hot = (await call('/api/hot-folders')).folders; } catch (_) { S.hot = []; }
}

// Preferiti: collegati in USB fisico a ogni accesso (li tiene l'agente).
const favOf = (d) => (S.fav && S.current ? S.fav.favorites.find((f) => f.key === d.key && f.server === S.current.addr) : null);
const isFav = (d) => !!favOf(d);
// Stampa automatica: foto lasciate in una cartella di questo PC.
const hotOf = (d) => (S.hot && S.current ? S.hot.find((h) => h.key === d.key && h.server === S.current.addr) : null);

async function pageDevices(main, _arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  main.innerHTML = `<div class="head"><div><h1>${L('Dispositivi', 'Devices')}</h1><p class="sub" id="dev-sub"></p></div><div class="actions"><span id="dev-fav"></span><select id="dev-filter" aria-label="${L('Filtra', 'Filter')}">${[['', L('Tutti', 'All')], ['free', L('Liberi', 'Free')], ['mine', L('In uso qui', 'In use here')], ['printer', L('Stampanti', 'Printers')], ['scanner', L('Scanner', 'Scanners')], ['webcam', L('Webcam', 'Webcams')], ['storage', L('Dischi', 'Disks')], ['fav', L('Preferiti', 'Favorites')]].map(([v, t]) => `<option value="${v}">${t}</option>`).join('')}</select><button class="btn" type="button" id="dev-disc" title="${L('Rilascia i dispositivi presi da questo PC e mette in pausa i preferiti (combinazione di tasti nelle Impostazioni)', 'Releases the devices taken by this PC and pauses favorites (key combination in Settings)')}">${L('Scollega tutto', 'Disconnect all')}</button><button class="btn" type="button" id="dev-refresh">${L('Aggiorna', 'Refresh')}</button></div></div><div id="dev-news"></div><div id="dev-beta"></div><div class="grid" id="devs"></div><div class="recent" id="dev-recent" hidden></div>`;
  newsLine($('#dev-news')); betaLine($('#dev-beta'));
  $('#dev-filter').value = S.filter || '';
  $('#dev-filter').onchange = (e) => { S.filter = e.target.value; draw(); };
  $('#dev-refresh').onclick = () => draw();
  $('#dev-disc').onclick = async () => { if (!(await releaseOk())) return; const r = await act(() => call('/api/disconnect-all', { method: 'POST' })); if (r) toast(L(`Scollegati ${r.stopped} dispositivi; preferiti in pausa`, `Disconnected ${r.stopped} devices; favorites paused`)); draw(); };
  const own = S.current && S.current.id === S.me.id;
  // Client: le impostazioni dei dispositivi sono quelle del server, aperte a
  // distanza (dalla 0.4.3, se il server lo permette).
  S.featuresAt = null;
  const feats = await features();
  const manage = own || feats.includes('manage');
  let blocked = false, painted = '';
  async function draw() {
    let devs;
    try {
      [devs] = await Promise.all([srv('/devices'), refreshUses()]);
    } catch (e) {
      if (!alive()) return;
      $('#devs').innerHTML = `<div class="empty">${esc(e.message)}</div>`;
      painted = '';
      return;
    }
    if (!alive()) return;
    S.devices = devs;
    refreshSupplies(devs);
    // Appena rilasciato da qui: il server se ne accorge un attimo dopo.
    for (const d of devs) if (holderOf(d) === S.me.name && Date.now() - ((S.released || {})[d.key] || 0) < 20000 && !S.uses.some((u) => u.key === d.key && u.running)) d.state.holder = null;
    const all = devs.filter((d) => own || blocked || d.mode !== 'disabled');
    const F = { free: (d) => d.online && !holderOf(d), mine: (d) => holderOf(d) === S.me.name || S.uses.some((u) => u.running && u.key.split(':').pop() === d.key), fav: isFav, scanner: (d) => d.kind === 'scanner' || (d.functions || []).includes('scan') };
    const shown = S.filter ? all.filter(F[S.filter] || ((d) => d.kind === S.filter)) : all;
    drawRecent();
    $('#dev-sub').textContent = L(`${shown.length} dispositivi su ${S.current.name}`, `${shown.length} devices on ${S.current.name}`) + (own ? L(' (questo PC)', ' (this PC)') : '');
    // Bloccati: un client li rivede solo per sbloccarli dalle impostazioni.
    const nb = own || !manage ? 0 : devs.filter((d) => d.mode === 'disabled').length;
    if (nb) {
      $('#dev-sub').insertAdjacentHTML('beforeend', ` · <button class="link" type="button" id="dev-blocked">${blocked ? L('nascondi i bloccati', 'hide the blocked ones') : L(`mostra i bloccati (${nb})`, `show the blocked ones (${nb})`)}</button>`);
      $('#dev-blocked').onclick = () => { blocked = !blocked; draw(); };
    }
    if (!shown.length) {
      $('#devs').innerHTML = `<div class="empty">${S.filter && all.length ? L('Nessun dispositivo con questo filtro.', 'No device matches this filter.') : L('Nessun dispositivo condiviso su questo server.', 'No shared devices on this server.')}</div>`;
      painted = '';
      return;
    }
    $('#dev-fav').innerHTML = S.fav && S.fav.paused && S.fav.favorites.length ? `<button class="btn p" type="button" id="dev-resume">${L('Riprendi i preferiti', 'Resume favorites')}</button>` : '';
    if ($('#dev-resume')) $('#dev-resume').onclick = async () => { await act(() => call('/api/favorites', { method: 'POST', json: { key: '', on: false, resume: true } }), L('Preferiti ripresi', 'Favorites resumed')); draw(); };
    // Uguale a prima: non si tocca, così i movimenti non ripartono.
    const html = groupedCards(shown, (d) => deviceCard(d, own, manage));
    if (html === painted) return;
    painted = html;
    const move = fxPlaces($('#devs'));
    $('#devs').innerHTML = html;
    move();
    fxAttach();
    $('#devs').querySelectorAll('[data-act]').forEach((b) => (b.onclick = () => fxAction(b).catch((e) => toast(e.message || String(e), true))));
    $('#devs').querySelectorAll('[data-grp]').forEach((b) => { b.onclick = () => { const off = new Set(jsonOf('lanusb-groups-shut', [])), n = b.dataset.grp; if (!off.delete(n)) off.add(n); localStorage.setItem('lanusb-groups-shut', JSON.stringify([...off])); draw(); }; });
    $('#devs').querySelectorAll('select[data-mode]').forEach((s) => (s.onchange = () => setMode(s.dataset.mode, s.value)));
  }
  // Attività recente: chi ha preso o lasciato cosa, ultime tre.
  let recent = 0;
  async function drawRecent() {
    if (Date.now() - recent < 8000) return;
    recent = Date.now();
    const p = await srv('/events?since=0', { fresh: true }).catch(() => null);
    const box = $('#dev-recent');
    if (!alive() || !box || !p) return;
    const line = (e) => {
      const d = esc(e.device_name), c = `<b>${esc(e.client || '')}</b>`;
      return { granted: e.from ? L(`${d} passato da ${esc(e.from)} a ${c}`, `${d} moved from ${esc(e.from)} to ${c}`) : L(`${d} preso da ${c}`, `${d} taken by ${c}`), revoked: L(`${d} lasciato da ${c}`, `${d} released by ${c}`), handoff_requested: L(`${esc(e.to)} chiede ${d} a ${c}`, `${esc(e.to)} asks ${c} for ${d}`), job_done: L(`${d}: ${e.scan ? 'scansione' : 'stampa'} di ${c} finita`, `${d}: ${e.scan ? 'scan' : 'print'} by ${c} done`), plugged: L(`${d} collegato al server`, `${d} plugged into the server`), unplugged: L(`${d} staccato dal server`, `${d} unplugged from the server`), job_failed: L(`${d}: lavoro di ${c} non riuscito`, `${d}: job by ${c} failed`), printer_alert: `${d}: ${esc(e.text || '')}`, motion: L(`${d}: qualcosa si è mosso`, `${d}: something moved`), guest: L(`${esc(e.name || 'Un cliente')}: ${e.count} foto ${e.chosen ? 'scelte' : 'ricevute'} (${d})`, `${esc(e.name || 'A customer')}: ${e.count} photos ${e.chosen ? L('scelte', 'chosen') : L('ricevute', 'received')} (${d})`) }[e.event];
    };
    const list = p.events.map((e) => [e, line(e)]).filter((x) => x[1]).slice(-3).reverse();
    box.hidden = !list.length;
    box.innerHTML = `<span class="recent-t">${L('Attività recente', 'Recent activity')}</span>${list.map(([e, t]) => `<span><time>${new Date(e.at).toLocaleTimeString(LOC, { hour: '2-digit', minute: '2-digit' })}</time> ${t}</span>`).join('')}<a href="#/attivita">${L('Tutte', 'All')}</a>`;
  }
  S.redraw = draw;
  await draw();
  every(2500, () => { if (!document.hidden && !$('#dlg').open) draw(); });
}

// Dalla 0.3.5 il server dice solo se un dispositivo è condiviso: come
// usarlo (USB fisico o le funzioni AutoShare) lo sceglie il client.
const SHARE_OPTS = () => [['auto_share', L('Condiviso', 'Shared')], ['disabled', L('Bloccato', 'Blocked')]];
const isShared = (d) => d.mode !== 'disabled';

// Ha un ingresso audio da offrire in rete (microfoni, schede audio, schede
// di acquisizione e webcam con microfono).
const hasAudio = (d) => d.kind === 'audio' || servicesOf(d).includes('audio') || ((d.functions || []).includes('audio') && ['webcam', 'other'].includes(d.kind));

// Modi d'uso offerti (server di prima: dedotti dalla modalità).
function servicesOf(d) {
  if (Array.isArray(d.services)) return d.services;
  if (d.mode === 'physical') return ['physical'];
  if (d.mode !== 'auto_share') return [];
  const v = ['physical'];
  if (d.kind === 'printer') v.push('print');
  if (d.kind === 'scanner' || (d.functions || []).includes('scan')) v.push('scan');
  if (d.kind === 'webcam') v.push('video');
  if (d.kind === 'storage') v.push('files');
  return v;
}

// Consumabili delle stampanti (inchiostro, nastro): letti al massimo ogni minuto.
const SUPPLIES = {};
function refreshSupplies(devs) {
  const now = Date.now();
  for (const d of devs) {
    if (d.kind !== 'printer' || !d.printer_queue || !d.online) continue;
    const c = SUPPLIES[d.key];
    if (c && (c.loading || now - c.at < 60000)) continue;
    SUPPLIES[d.key] = { at: now, loading: true, data: c && c.data };
    srv(`/devices/${encodeURIComponent(d.key)}/supplies`).then((r) => (SUPPLIES[d.key] = { at: Date.now(), data: r }), () => (SUPPLIES[d.key] = { at: Date.now(), data: c && c.data }));
  }
}
const REASONS = { 'media-empty': ['Carta o supporto finito', 'Out of paper or media'], 'media-jam': ['Carta inceppata', 'Paper jam'], 'media-needed': ['Manca la carta', 'Paper needed'], 'marker-supply-empty': ['Consumabile finito', 'Supply empty'], 'marker-supply-low': ['Consumabile quasi finito', 'Supply low'], 'toner-empty': ['Toner finito', 'Toner empty'], 'toner-low': ['Toner quasi finito', 'Toner low'], 'cover-open': ['Coperchio aperto', 'Cover open'], 'door-open': ['Sportello aperto', 'Door open'], offline: ['Stampante spenta o non raggiungibile', 'Printer off or unreachable'], paused: ['Coda in pausa', 'Queue paused'] };
function supplyPills(d) {
  const c = SUPPLIES[d.key];
  const r = c && c.data;
  if (!r) return [];
  const out = [];
  for (const raw of r.reasons || []) {
    const base = raw.replace(/-(report|warning|error)$/, '');
    const t = REASONS[base];
    if (!t) continue;
    const bad = /-error$/.test(raw) || /empty|jam|offline|open/.test(base);
    out.push(`<span class="pill ${bad ? 'bad' : 'warn'}">${esc(L(t[0], t[1]))}</span>`);
  }
  for (const sp of r.supplies || []) {
    if (sp.level == null) continue;
    const cls = sp.level <= 5 ? 'bad' : sp.low ? 'warn' : '';
    const dot = /^#[0-9a-f]{6}$/i.test(sp.color || '') ? `<i class="dot" style="background:${sp.color}"></i>` : '';
    out.push(`<span class="pill ${cls}" title="${esc(L('Livello del consumabile riportato dalla stampante', 'Supply level reported by the printer'))}">${dot}${esc(sp.name)} ${sp.level}%</span>`);
  }
  return out;
}

// ------------------------------------------------------------ spiegazioni

// Le pagine restano corte: ogni impostazione ha una «i» che dice cosa fa, i
// suoi stati, com'è di serie e quando cambiarla. [cosa fa, stati, di serie,
// consiglio]; gli stati sono coppie [nome, spiegazione].
const INFO = {
  // --- dispositivo
  name: () => [L('Il nome che tutti vedono per questo dispositivo.', 'The name everyone sees for this device.'), [], L('il nome dato dal produttore.', 'the manufacturer name.'), L('dagli un nome che riconosci subito, per esempio «Stampante banco 2».', 'use a name you recognise at once, for example “Printer desk 2”.')],
  kind: () => [L('Che cos’è il dispositivo: decide i pulsanti che compaiono nella sua scheda.', 'What the device is: it decides which buttons its card shows.'), [], L('riconosciuto da solo.', 'detected automatically.'), L('cambialo solo se è stato riconosciuto male, per esempio una stampante vista come «Altro».', 'change it only if it was detected wrongly, for example a printer shown as “Other”.')],
  share: () => [L('Se gli altri PC possono usarlo.', 'Whether the other PCs can use it.'), [[L('Condiviso', 'Shared'), L('i client lo vedono e lo usano.', 'clients see it and use it.')], [L('Bloccato', 'Blocked'), L('resta solo del server: i client non lo vedono e ogni richiesta viene rifiutata.', 'only the server keeps it: clients do not see it and every request is refused.')]], L('Condiviso.', 'Shared.'), L('blocca le cose personali, come la chiavetta o la webcam di chi lavora sul server.', 'block personal things, such as the USB stick or the webcam of whoever works on the server.')],
  borrow: () => [L('Un client può prenderlo intero, come se il cavo fosse attaccato al suo PC. Uno alla volta.', 'A client can take it whole, as if the cable were plugged into its own PC. One at a time.'), [[L('Attivo', 'On'), L('sui client c’è il pulsante «Usa in USB fisico».', 'clients get the “Use as physical USB” button.')], [L('Spento', 'Off'), L('si usa solo a distanza, in più persone insieme: stampa, scansione, video.', 'it is only used remotely, by several people together: printing, scanning, video.')]], L('Attivo.', 'On.'), L('spegnilo se nessuno deve poterlo togliere agli altri, per esempio la stampante di tutti.', 'turn it off if nobody should be able to take it from the others, for example the shared printer.')],
  usage: () => [L('Quanto LanUSB è prudente prima di passarlo a un altro PC.', 'How careful LanUSB is before passing it to another PC.'), [[L('Automatico', 'Automatic'), L('lo decide dal tipo di dispositivo.', 'decided from the device type.')], [L('Normale', 'Standard'), L('valgono i tempi scritti qui sotto.', 'the times below apply.')], ['Gaming', L('volanti e controller: mai tolti perché fermi.', 'wheels and controllers: never taken away for being idle.')], [L('Lavori lunghi', 'Long jobs'), L('stampa 3D, laser, CNC: finché passano dati nessuno li interrompe, fino a 48 ore.', '3D printing, laser, CNC: while data flows nobody interrupts them, up to 48 hours.')], [L('Chiave di licenza', 'License key'), L('passa solo su richiesta e con almeno 5 minuti di preavviso.', 'handed over only on request, with at least 5 minutes’ notice.')]], L('Automatico.', 'Automatic.'), L('lascialo così, a meno che il tipo non sia stato riconosciuto male.', 'leave it, unless the type was detected wrongly.')],
  grace: () => [L('Quando un altro PC lo chiede, chi lo sta usando ha questo tempo per finire.', 'When another PC asks for it, whoever is using it has this long to finish.'), [], L('1 minuto.', '1 minute.'), L('allungalo se chi lo usa deve salvare o chiudere un programma lento.', 'make it longer if users need to save or close a slow program.')],
  idleq: () => [L('Se è fermo e qualcun altro è in coda, dopo questo tempo passa da solo.', 'If it is idle and someone else is queued, after this long it moves on by itself.'), [], L('30 secondi (webcam 20).', '30 seconds (webcams 20).'), L('allungalo se le pause durante il lavoro sono lunghe.', 'make it longer if pauses during the work are long.')],
  idlea: () => [L('Se è fermo e non lo aspetta nessuno, dopo questo tempo torna al server.', 'If it is idle and nobody is waiting, after this long it goes back to the server.'), [['0', L('mai: resta a chi l’ha preso finché non lo rilascia.', 'never: it stays with whoever took it until released.')]], L('stampanti mai; webcam 5 minuti; scanner 15; dischi e altro 30.', 'printers never; webcams 5 minutes; scanners 15; disks and others 30.'), L('per le stampanti lascia 0: tornando al server, le stampe dopo restano ferme nella coda del PC.', 'for printers leave 0: once back on the server, later prints get stuck in the PC queue.')],
  busy: () => [L('Anche se un altro PC lo chiede, un lavoro in corso non viene interrotto prima di questo tempo.', 'Even if another PC asks for it, a job in progress is not cut short before this time.'), [], L('30 minuti (lavori lunghi 48 ore).', '30 minutes (long jobs 48 hours).'), L('allungalo se fai stampe o scansioni molto lunghe.', 'make it longer if you run very long prints or scans.')],
  clients: () => [L('Quali PC possono usarlo e chi passa davanti nella coda.', 'Which PCs can use it and who goes first in the queue.'), [[L('Nessuno acceso', 'None on'), L('lo possono usare tutti i client approvati.', 'every approved client can use it.')], [L('Uno o più accesi', 'One or more on'), L('solo quelli.', 'only those.')], [L('Priorità alta', 'High priority'), L('passa davanti a chi aspetta da poco; chi aspetta da molto resta prima.', 'goes ahead of those who just queued; whoever has waited long stays first.')]], L('tutti, priorità normale.', 'everyone, normal priority.'), L('dai priorità alta al PC della cassa o a chi ha il cliente davanti.', 'give high priority to the till or to whoever has a customer in front.')],
  camera: () => [L('Quale videocamera di Windows corrisponde a questo dispositivo.', 'Which Windows camera matches this device.'), [], L('riconosciuta da sola.', 'detected automatically.'), L('scrivila solo se il video è nero o è quello di un’altra webcam.', 'fill it in only if the video is black or comes from another webcam.')],
  vmode: () => [L('Dimensione dell’immagine e fotogrammi al secondo chiesti alla webcam.', 'Picture size and frames per second asked to the webcam.'), [[L('Automatica', 'Automatic'), L('la più nitida che resti fluida (almeno 24 al secondo).', 'the sharpest one that stays smooth (at least 24 per second).')], [L('Più immagini al secondo', 'Most frames per second'), L('movimento più fluido, a volte meno dettaglio.', 'smoother motion, sometimes less detail.')], [L('Una precisa', 'A specific one'), L('sempre quella.', 'always that one.')]], L('Automatica. Vale dalla prossima apertura del video.', 'Automatic. Applies the next time the video is opened.'), L('scegline una più piccola se il server è poco potente o la rete è lenta.', 'pick a smaller one if the server is weak or the network is slow.')],
  codec: () => [L('Come viene compresso il video verso i client.', 'How the video to the clients is compressed.'), [[L('Automatico', 'Automatic'), L('il migliore che server e client fanno con la scheda video.', 'the best one server and client can do on the video card.')], ['MJPEG', L('il server non deve comprimere niente, ma usa molta più rete.', 'the server compresses nothing, but it uses far more network.')], ['H.264 / H.265 / AV1', L('meno rete; il server deve comprimere.', 'less network; the server has to compress.')]], L('Automatico.', 'Automatic.'), L('prova MJPEG se il server è lento e i PC sono collegati con il cavo.', 'try MJPEG if the server is slow and the PCs are wired.')],
  audioin: () => [L('Quale ingresso audio del server corrisponde a questo dispositivo.', 'Which audio input of the server matches this device.'), [], L('scelto da solo.', 'picked automatically.'), L('sceglilo solo se non si sente niente o si sente un altro microfono.', 'pick it only if you hear nothing or another microphone.')],
  pqueue: () => [L('La stampante di Windows (o Linux) del server che stampa i lavori mandati a distanza.', 'The Windows (or Linux) printer on the server that prints the jobs sent remotely.'), [['—', L('nessuna: a distanza non si stampa, si usa solo in USB fisico.', 'none: no remote printing, physical USB only.')]], L('trovata da sola quando il driver è installato sul server.', 'found automatically when the driver is installed on the server.'), L('sceglila tu se ne hai due uguali.', 'pick it yourself if you have two alike.')],
  scanner: () => [L('Quale scanner di Windows corrisponde a questo dispositivo.', 'Which Windows scanner matches this device.'), [], L('riconosciuto da solo.', 'detected automatically.'), L('scrivilo solo se la scansione non parte.', 'fill it in only if scanning does not start.')],
  escl: () => [L('Lo fa comparire come scanner di rete: Windows, Mac, Linux e telefoni lo trovano senza installare niente.', 'Shows it as a network scanner: Windows, Mac, Linux and phones find it with nothing to install.'), [[L('Attivo', 'On'), L('chiunque sia nella rete locale può scansionare.', 'anyone on the local network can scan.')], [L('Spento', 'Off'), L('si scansiona solo da LanUSB.', 'scanning only from LanUSB.')]], L('Spento.', 'Off.'), L('accendilo se vuoi scansionare dal telefono o da un PC senza LanUSB.', 'turn it on to scan from a phone or a PC without LanUSB.')],
  ro: () => [L('Protegge i file sul disco.', 'Protects the files on the disk.'), [[L('Attivo', 'On'), L('dai client si apre e si copia, ma non si cancella e non si scrive.', 'clients can open and copy, but not delete or write.')], [L('Spento', 'Off'), L('dai client si può anche scrivere e cancellare.', 'clients can also write and delete.')]], L('Spento.', 'Off.'), L('accendilo per archivi e copie di sicurezza. Vale a distanza, non in USB fisico.', 'turn it on for archives and backups. It applies remotely, not to physical USB.')],
  progs: () => [L('I programmi che usano questo dispositivo: finché uno è aperto, non viene passato ad altri.', 'The programs that use this device: while one is open, it is not handed to others.'), [], L('LanUSB cerca da solo quelli installati.', 'LanUSB finds the installed ones by itself.'), L('aggiungine uno se il dispositivo ti viene tolto mentre quel programma è aperto.', 'add one if the device is taken away while that program is open.')],
  procs: () => [L('Altri programmi da tenere d’occhio, scritti con il nome che si vede in Gestione attività, uno per riga.', 'More programs to watch, by the name shown in Task Manager, one per line.'), [], L('nessuno.', 'none.'), L('serve solo se un programma non compare nell’elenco sopra.', 'needed only if a program is missing from the list above.')],
  rapps: () => [L('Programmi del server che i client aprono in una finestra sul loro PC, senza installarli.', 'Programs on the server that clients open in a window on their PC, without installing them.'), [], L('nessuno.', 'none.'), L('utile per il programma di uno scanner o di una stampante che va solo sul server.', 'useful for the scanner or printer program that only runs on the server.')],
  rmode: () => [L('Dove gira la finestra del programma sul server.', 'Where the program window runs on the server.'), [[L('Specchio', 'Mirror'), L('si vede anche sullo schermo del server.', 'it is also visible on the server screen.')], [L('Nascosto', 'Hidden'), L('gira su uno schermo virtuale e non disturba chi lavora sul server.', 'it runs on a virtual screen and does not disturb whoever works on the server.')]], L('Specchio.', 'Mirror.'), L('scegli Nascosto se il PC server lo usa anche qualcuno.', 'choose Hidden if someone also works on the server PC.')],
  rinput: () => [L('Come arrivano clic e tasti al programma.', 'How clicks and keys reach the program.'), [[L('Automatico', 'Automatic'), L('sceglie LanUSB.', 'LanUSB chooses.')], [L('Messaggi alla finestra', 'Window messages'), L('non muove il mouse del server.', 'does not move the server mouse.')], [L('Input vero', 'Real input'), L('come un mouse vero, per i programmi che ignorano i messaggi.', 'like a real mouse, for programs that ignore messages.')]], L('Automatico.', 'Automatic.'), L('cambialo solo se i clic non fanno niente.', 'change it only if clicks do nothing.')],
  rallow: () => [L('Quali PC vedono questo programma: i nomi, separati da una virgola.', 'Which PCs see this program: names, separated by commas.'), [], L('vuoto, cioè tutti.', 'empty, meaning everyone.'), L('scrivi i nomi se è un programma riservato.', 'enter names if the program is private.')],
  ropts: () => [L('Due comodità per chi lo apre.', 'Two conveniences for whoever opens it.'), [[L('Se è già aperto usa quello', 'If already open, use that one'), L('si collega alla finestra già aperta invece di aprirne un’altra.', 'joins the open window instead of starting another.')], [L('Icona sul desktop', 'Desktop icon'), L('lo propone sul desktop dei client; ogni client decide nelle sue Impostazioni.', 'offers it on the clients’ desktops; each client decides in its Settings.')]], L('tutte e due accese.', 'both on.'), L('spegni la prima se più persone devono aprirlo insieme.', 'turn the first off if several people need it at once.')],
  // --- server
  sname: () => [L('Il nome con cui i client vedono questo server.', 'The name clients see for this server.'), [], L('il nome del PC.', 'the PC name.'), L('mettine uno chiaro se hai più server, per esempio «Laboratorio».', 'use a clear one if you have several servers, for example “Lab”.')],
  addrs: () => [L('Gli indirizzi di questo PC nella rete.', 'The addresses of this PC on the network.'), [], '', L('i client lo trovano da soli con «Cerca in rete». Se non succede, sul client scrivi uno di questi.', 'clients find it with “Search the network”. If that fails, type one of these on the client.')],
  vscreen: () => [L('Uno schermo che non si vede, dove girano i programmi aperti in modalità «Nascosto». Compare solo mentre serve.', 'A screen nobody sees, where programs opened in “Hidden” mode run. It only appears while needed.'), [[L('Attivo', 'On'), L('i programmi nascosti non disturbano chi lavora al server.', 'hidden programs do not disturb who works at the server.')], [L('Spento', 'Off'), L('Windows non lo vede più: usalo se dà problemi con mouse o monitor. I programmi nascosti si vedono sullo schermo del server.', 'Windows no longer sees it: use this if it causes trouble with the mouse or monitors. Hidden programs are visible on the server screen.')]], L('Attivo.', 'On.')],
  cmanage: () => [L('Da dove si possono cambiare le impostazioni dei dispositivi.', 'Where the device settings can be changed from.'), [[L('Attivo', 'On'), L('anche dai client approvati, che possono pure creare il pacchetto dei log.', 'also from approved clients, which can create the log package too.')], [L('Spento', 'Off'), L('solo da questo PC.', 'only from this PC.')]], L('Attivo.', 'On.'), L('spegnilo se i client li usano persone che non devono cambiare niente.', 'turn it off if the clients are used by people who should not change anything.')],
  phones: () => [L('Una pagina web per telefoni e tablet: file condivisi, webcam, e la fotocamera del telefono usata come webcam.', 'A web page for phones and tablets: shared files, webcams, and the phone camera used as a webcam.'), [[L('Attivo', 'On'), L('solo in rete locale e solo per i telefoni che approvi.', 'local network only, and only for phones you approve.')], [L('Spento', 'Off'), L('i telefoni non si collegano.', 'phones cannot connect.')]], L('Attivo.', 'On.'), L('spegnilo se non usi telefoni.', 'turn it off if you do not use phones.')],
  sescl: () => [L('L’interruttore generale degli scanner di rete senza driver.', 'The main switch for driverless network scanners.'), [[L('Attivo', 'On'), L('compaiono in rete gli scanner in cui l’hai acceso.', 'the scanners where you turned it on appear on the network.')], [L('Spento', 'Off'), L('non ne compare nessuno.', 'none appears.')]], L('Attivo (poi si accende scanner per scanner).', 'On (then you turn it on scanner by scanner).'), L('lascialo acceso.', 'leave it on.')],
  webdav: () => [L('I client possono vedere i dischi condivisi come un’unità in più in Esplora file.', 'Clients can see the shared disks as an extra drive in File Explorer.'), [[L('Attivo', 'On'), L('sui dischi c’è «Collega come unità».', 'disks get “Connect as drive”.')], [L('Spento', 'Off'), L('i file si aprono solo dentro LanUSB.', 'files open only inside LanUSB.')]], L('Attivo.', 'On.'), L('lascialo acceso.', 'leave it on.')],
  discovery: () => [L('Il server risponde ai client che lo cercano.', 'The server answers clients that look for it.'), [[L('Attivo', 'On'), L('i client lo trovano da soli.', 'clients find it by themselves.')], [L('Spento', 'Off'), L('sui client bisogna scrivere nome o indirizzo.', 'you type its name or address on the clients.')]], L('Attivo.', 'On.'), L('spegnilo solo se non vuoi farlo vedere in una rete con altre persone.', 'turn it off only to hide it on a network shared with other people.')],
  tunnel: () => [L('I dati USB viaggiano cifrati e solo verso i client approvati.', 'USB data travels encrypted and only to approved clients.'), [[L('Attivo', 'On'), L('nessuno in rete può leggerli.', 'nobody on the network can read it.')], [L('Spento', 'Off'), L('USB/IP diretto, senza cifratura.', 'direct USB/IP, no encryption.')]], L('Attivo.', 'On.'), L('non spegnerlo, salvo per una prova.', 'do not turn it off, except for a test.')],
  direct: () => [L('Apre anche la porta USB/IP normale (3240), non cifrata.', 'Also opens the plain USB/IP port (3240), not encrypted.'), [[L('Attivo', 'On'), L('chiunque nella rete può collegarsi ai dispositivi.', 'anyone on the network can attach the devices.')], [L('Spento', 'Off'), L('solo LanUSB, cifrato.', 'LanUSB only, encrypted.')]], L('Spento.', 'Off.'), L('accendilo solo per un programma USB/IP diverso da LanUSB, su una rete fidata.', 'turn it on only for a USB/IP program other than LanUSB, on a trusted network.')],
  compress: () => [L('Comprime i dati prima di mandarli.', 'Compresses data before sending it.'), [[L('Attivo', 'On'), L('meno rete, un po’ più di lavoro per il processore.', 'less network, a little more processor work.')], [L('Spento', 'Off'), L('più rete, meno processore.', 'more network, less processor.')]], L('Attivo.', 'On.'), L('spegnilo se il server è molto lento e la rete è veloce.', 'turn it off if the server is very slow and the network is fast.')],
  listen: () => [L('Da dove si può raggiungere questo server.', 'Where this server can be reached from.'), [[L('Solo rete locale e VPN', 'Local network and VPN only'), L('i PC di casa o ufficio e le VPN indicate.', 'the PCs at home or in the office and the VPNs listed.')], [L('Tutte le reti', 'All networks'), L('anche da fuori, se il router lo permette.', 'from outside too, if the router allows it.')], [L('Solo questo PC', 'This PC only'), L('per fare prove.', 'for testing.')]], L('Solo rete locale e VPN.', 'Local network and VPN only.'), L('lascialo così. Da lontano usa una VPN come Tailscale.', 'leave it as it is. From far away, use a VPN such as Tailscale.')],
  ports: () => [L('I «numeri di porta» con cui i PC si parlano. Il firewall si aggiorna da solo; valgono dopo il riavvio del servizio.', 'The “port numbers” the PCs use to talk. The firewall follows by itself; they apply after the service restarts.'), [[L('Controllo', 'Control'), L('client e interfaccia. Se la cambi, sui client scrivi nome:porta.', 'clients and interface. If you change it, enter name:port on the clients.')], [L('USB cifrato', 'Encrypted USB'), L('i dispositivi in USB fisico.', 'physical USB devices.')], ['Internet', L('la connessione condivisa.', 'the shared connection.')], [L('Telefoni', 'Phones'), L('la pagina per telefoni.', 'the phone page.')], [L('Ricerca', 'Search'), L('i client cercano il server qui: cambiandola non lo trovano più da soli.', 'clients look for the server here: if you change it they no longer find it by themselves.')], ['USB/IP', L('fissa, la decide il driver.', 'fixed, set by the driver.')]], '7340, 7343, 7345, 7346, 7341, 3240.', L('non toccarle, a meno che un altro programma usi già lo stesso numero.', 'do not touch them, unless another program already uses the same number.')],
  tailscale: () => [L('Tailscale è una VPN gratuita che unisce PC in posti diversi come se fossero nella stessa rete.', 'Tailscale is a free VPN that joins PCs in different places as if on the same network.'), [], L('se è attivo, LanUSB lo accetta da solo.', 'if it is active, LanUSB accepts it by itself.'), L('installalo sul server e sul PC lontano se vuoi usare i dispositivi da fuori.', 'install it on the server and on the far PC to use the devices from outside.')],
  vpn: () => [L('Altre VPN (WireGuard, OpenVPN) da cui accettare i client: una rete per riga, come 10.8.0.0/24.', 'Other VPNs (WireGuard, OpenVPN) to accept clients from: one network per line, like 10.8.0.0/24.'), [], L('nessuna.', 'none.'), L('serve solo se usi una VPN diversa da Tailscale.', 'needed only if you use a VPN other than Tailscale.')],
  upstream: () => [L('Come esce su internet il server per scaricare gli aggiornamenti.', 'How the server reaches the internet to download updates.'), [[L('Quello di sistema', 'The system one'), L('come gli altri programmi del PC.', 'like the other programs on the PC.')], [L('Nessuno', 'None'), L('sempre diretto.', 'always direct.')], [L('Indicato qui', 'Set here'), L('passa dall’indirizzo che scrivi.', 'goes through the address you enter.')]], L('Quello di sistema.', 'The system one.'), L('cambialo solo in un’azienda che te lo chiede.', 'change it only if your company asks for it.')],
  logdays: () => [L('Per quanti giorni tenere il diario di quello che succede sul server.', 'How many days to keep the log of what happens on the server.'), [], L('10 giorni.', '10 days.'), L('allungalo se un problema capita di rado.', 'make it longer if a problem happens rarely.')],
  loglevel: () => [L('Quanto scrivere nel diario.', 'How much to write in the log.'), [[L('Normale', 'Normal'), L('le cose importanti e gli errori.', 'the important things and the errors.')], [L('Dettagliato', 'Detailed'), L('ogni passaggio; i file crescono in fretta.', 'every step; files grow quickly.')]], L('Normale.', 'Normal.'), L('metti Dettagliato solo mentre cerchi un problema, poi torna a Normale.', 'use Detailed only while chasing a problem, then go back to Normal.')],
  dirs: () => [L('Dove LanUSB tiene il programma, i dati e i log su questo PC.', 'Where LanUSB keeps the program, the data and the logs on this PC.'), [], '', L('servono solo a chi ti aiuta con un problema.', 'only useful to whoever helps you with a problem.')],
  backup: () => [L('Un solo file con tutto quello che serve per rimettere in piedi questo server, anche su un altro PC.', 'One file with everything needed to rebuild this server, even on another PC.'), [], '', L('fanne uno prima di cambiare PC. Contiene le chiavi del server: tienilo al sicuro e mettici una password.', 'make one before changing PC. It contains the server keys: keep it safe and set a password.')],
  bkpass: () => [L('Cifra il file del backup.', 'Encrypts the backup file.'), [], L('nessuna.', 'none.'), L('mettila sempre: senza, chi trova il file può fingersi questo server. Se la perdi, il file non si apre più.', 'always set one: without it, whoever finds the file can pose as this server. If you lose the password, the file cannot be opened.')],
  bkauto: () => [L('Un backup senza pensarci, nella cartella dei dati di questo PC. Tiene gli ultimi 5.', 'A backup without thinking about it, in the data folder of this PC. Keeps the last 5.'), [], L('Spento.', 'Off.'), L('«Ogni settimana» va bene per quasi tutti. Se si rompe il disco si perde anche questo: ogni tanto copiane uno altrove.', '“Every week” suits almost everyone. If the disk dies this goes too: copy one elsewhere now and then.')],
  logs: () => [L('I log di tutti i PC in un solo pacchetto, caricato in un tuo spazio privato su GitHub.', 'The logs of every PC in one package, uploaded to a private space of yours on GitHub.'), [], L('non viene inviato niente.', 'nothing is sent.'), L('configuralo se qualcuno ti aiuta da lontano. Il token resta su questo server.', 'set it up if someone helps you remotely. The token stays on this server.')],
  lauto: () => [L('Quando mandare il pacchetto dei log.', 'When to send the log package.'), [], L('Solo quando ne crei uno.', 'Only when you create one.'), L('«Ogni giorno» solo mentre si cerca un problema.', '“Every day” only while chasing a problem.')],
  // --- questo PC
  theme: () => [L('I colori della finestra su questo PC. Server e client hanno ciascuno il proprio.', 'The window colours on this PC. Server and clients each have their own.'), [[L('Come Windows', 'Like the system'), L('chiaro o scuro come il sistema, anche se cambia da solo la sera.', 'light or dark like the system, even if it changes by itself in the evening.')], [L('Chiaro', 'Light'), L('sempre chiaro.', 'always light.')], [L('Scuro', 'Dark'), L('sempre scuro.', 'always dark.')]], L('come il sistema.', 'like the system.'), L('scegli Scuro se lavori in una stanza buia.', 'choose Dark if you work in a dark room.')],
  auto: () => [L('Che cosa parte quando accendi il PC.', 'What starts when you switch the PC on.'), [[L('Client', 'Client'), L('all’accesso: icona vicino all’orologio, avvisi, preferiti collegati.', 'at sign-in: icon near the clock, notices, favourites connected.')], ['Server', L('all’accensione, anche senza accedere: i dispositivi sono subito per gli altri.', 'at start-up, even before sign-in: devices are ready for the others.')], [L('Nessuno', 'None'), L('parte solo quando lo apri.', 'starts only when you open it.')]], L('come scelto nell’installazione.', 'as chosen during installation.'), L('sul PC con i dispositivi lascia acceso il server.', 'on the PC with the devices keep the server on.')],
  keys: () => [L('Icone e tasti rapidi, solo per te su questo PC.', 'Icons and quick keys, only for you on this PC.'), [[L('Scollega tutto', 'Disconnect all'), L('clicca nel campo e premi i tasti che vuoi, per esempio Ctrl+Alt+Maiusc+U; Canc per toglierli.', 'click the field and press the keys you want, for example Ctrl+Alt+Shift+U; Delete to clear.')]], L('nessuna.', 'none.'), L('senza icone, LanUSB si apre da quella vicino all’orologio.', 'without icons, LanUSB opens from the one near the clock.')],
  logpack: () => [L('Un file ZIP con i log del server e dei client accesi: serve a capire un problema.', 'A ZIP file with the logs of the server and of the clients that are on: it helps understand a problem.'), [], '', L('crealo subito dopo che il problema è successo, con i PC accesi.', 'create it right after the problem happens, with the PCs on.')],
};
const tip = (k) => `<button class="i" type="button" data-i="${k}" aria-label="${L('Spiegazione', 'Explanation')}">i</button>`;
// Un solo fumetto, vicino alla «i» premuta. Si chiude con Esc, cliccando
// fuori o premendo di nuovo.
let tipDown = null;
document.addEventListener('pointerdown', (e) => { tipDown = e.target.closest ? e.target.closest('.i[data-i][aria-expanded]') : null; }, true);
document.addEventListener('click', (e) => {
  const b = e.target.closest && e.target.closest('.i[data-i]');
  if (!b) return;
  e.preventDefault();
  // La stessa «i»: il fumetto l'ha già chiuso il clic (o lo chiude la tastiera).
  const open = tipDown === b || b.hasAttribute('aria-expanded'), cur = document.querySelector('.tip');
  tipDown = null;
  if (open) { if (cur && cur.hidePopover && cur.matches(':popover-open')) cur.hidePopover(); return; }
  const [what, states, def, when] = INFO[b.dataset.i]();
  const t = document.createElement('div');
  t.className = 'tip';
  t.setAttribute('role', 'note');
  t.innerHTML = `<p>${what}</p>${states.length ? `<dl>${states.map(([n, d]) => `<dt>${n}</dt><dd>${d}</dd>`).join('')}</dl>` : ''}${def ? `<p class="tip-def"><b>${L('Di serie', 'Default')}</b>${def}</p>` : ''}${when ? `<p class="tip-use"><b>${L('Consiglio', 'Advice')}</b>${when}</p>` : ''}`;
  // Dentro la finestra, altrimenti sotto una finestra aperta non si usa.
  (b.closest('dialog') || document.body).appendChild(t);
  b.setAttribute('aria-expanded', 'true');
  const shut = () => { t.remove(); b.removeAttribute('aria-expanded'); };
  if (t.showPopover) {
    t.popover = 'auto';
    t.addEventListener('toggle', (x) => { if (x.newState === 'closed') shut(); });
    t.showPopover();
  } else setTimeout(() => document.addEventListener('click', shut, { once: true }));
  const r = b.getBoundingClientRect(), w = t.offsetWidth, h = t.offsetHeight;
  const x = Math.max(10, Math.min(innerWidth - w - 10, r.left + r.width / 2 - 28));
  const up = r.bottom + h + 14 > innerHeight && r.top > innerHeight - r.bottom;
  t.style.left = `${x}px`;
  t.style.top = `${up ? Math.max(10, r.top - h - 8) : Math.min(r.bottom + 8, Math.max(10, innerHeight - h - 10))}px`;
  t.style.transformOrigin = `${r.left + r.width / 2 - x}px ${up ? '100%' : '0'}`;
});
// Interruttore acceso/spento dei moduli.
const swHtml = (name, on, label = '') => `<label class="sw"><input type="checkbox" role="switch" name="${esc(name)}" ${on ? 'checked' : ''}${label ? ` aria-label="${esc(label)}"` : ''}><i aria-hidden="true"></i><span data-on="${L('Attivo', 'On')}" data-off="${L('Spento', 'Off')}"></span></label>`;
const setSw = (label, name, on, i, hint = '') => setRow(label, swHtml(name, on, label), hint, i);
// Un campo sbagliato dentro un gruppo chiuso: il gruppo si apre.
document.addEventListener('invalid', (e) => { const d = e.target.closest('details:not([open])'); if (d) d.open = true; }, true);

// ------------------------------------------------------------ pulsanti che si trasformano

// A riposo i pulsanti hanno solo il testo. Al clic il testo lascia il posto
// a una piccola scena (la presa USB che si innesta, REC…), che alla fine
// torna testo: quello nuovo. La scena è uno strato sopra il pulsante, mosso
// con le animazioni del browser: quando la pagina si ridisegna lo strato
// passa sul pulsante nuovo e il movimento non riparte.
const FX = {};
const fxCalm = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
/** Un riquadro appena aperto più in basso: scorre quanto basta per vederlo. */
const seeAll = (x) => x.scrollIntoView({ block: 'nearest', behavior: fxCalm() ? 'auto' : 'smooth' });
/** Le impostazioni di scatto con il nome che hanno sulla macchina in italiano
 *  (gphoto2 le dà solo in inglese). */
const camLabel = (s) => ({ expprogram: L('Programma', 'Exposure program'), iso: 'ISO', shutterspeed: L('Tempo', 'Shutter speed'), 'f-number': L('Diaframma', 'Aperture'), aperture: L('Diaframma', 'Aperture'), exposurecompensation: L('Compensazione', 'Exposure compensation'), whitebalance: L('Bilanciamento del bianco', 'White balance'), focusmode: L('Messa a fuoco', 'Focus mode'), imagequality: L('Qualità', 'Image quality'), imageformat: L('Formato', 'Image format'), capturetarget: L('Salva le foto in', 'Save photos to'), batterylevel: L('Batteria', 'Battery') }[s.name] || s.label);
const CAM_VALUES = L({ Automatic: 'Automatico', Auto: 'Automatico', Daylight: 'Luce diurna', Sunny: 'Luce diurna', Cloudy: 'Nuvoloso', Shade: 'Ombra', Tungsten: 'Incandescenza', Fluorescent: 'Fluorescenza', Preset: 'Premisurato', 'Color Temperature': 'Temperatura colore', Manual: 'Manuale', 'Memory card': 'Scheda di memoria', 'Internal RAM': 'Memoria interna (solo computer)' }, { Automatic: 'Automatic', Auto: 'Auto', Daylight: 'Daylight', Sunny: 'Sunny', Cloudy: 'Cloudy', Shade: 'Shade', Tungsten: 'Tungsten', Fluorescent: 'Fluorescent', Preset: 'Preset', 'Color Temperature': 'Color Temperature', Manual: 'Manual', 'Memory card': 'Memory card', 'Internal RAM': 'Internal RAM' });
const camValue = (v) => CAM_VALUES[v] || v;
const fxSleep = (ms) => new Promise((ok) => setTimeout(ok, ms));
const fxSvg = (body) => `<svg class="fx-ic" viewBox="0 0 24 24" aria-hidden="true">${body}</svg>`;
const FX_USB = `<svg class="fx-usb" viewBox="0 0 60 20" aria-hidden="true"><g class="fx-sock"><path d="M58 4H46a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h12"/><path class="fx-led" d="M52 10h.01"/></g><g class="fx-plug"><path d="M-300 10H18"/><path class="fx-flow" d="M-300 10H18"/><rect class="fx-solid" x="18" y="4.5" width="10" height="11" rx="2"/><path d="M28 6.5h7v7h-7z"/></g><g class="fx-sparks"><path d="M42 1l-1-4M36 2l-3-3M48 1l3-3M42 19l-1 4M36 18l-3 3M48 19l3 3"/></g></svg>`;
const FX_REC = '<span class="fx-rec"><i></i><i></i><b></b></span><span class="fx-live">LIVE</span>';
// Dissolvenza verso la nuvola: il disegno si scioglie in granelli che volano
// nella nuvola (o ne tornano, quando si ferma). Posizioni fisse, non a caso.
const FX_CLOUD = (icon) => `<svg class="fx-usb fx-air" viewBox="0 0 60 20" aria-hidden="true"><g class="fx-puff"><path d="M44 16.5h9.5a4 4 0 0 0 .6-7.9 5.6 5.6 0 0 0-10.7-1.4A4.7 4.7 0 0 0 44 16.5z"/><path class="fx-full" d="M44 16.5h9.5a4 4 0 0 0 .6-7.9 5.6 5.6 0 0 0-10.7-1.4A4.7 4.7 0 0 0 44 16.5z"/></g><g class="fx-src">${icon}</g><g class="fx-bits">${Array.from({ length: 22 }, (_, n) => `<rect x="${(1 + (n * 7.3) % 17).toFixed(1)}" y="${(2.5 + (n * 5.1) % 14).toFixed(1)}" width="2.1" height="2.1" rx=".5"/>`).join('')}</g></svg>`;
const FX_SCENES = {
  listen: '<svg class="fx-usb fx-ears" viewBox="0 0 60 20" aria-hidden="true"><path class="fx-band" pathLength="1" d="M22 12.5V11a8 8 0 0 1 16 0v1.5"/><rect class="fx-cup fx-solid" x="19.5" y="11" width="5" height="7.5" rx="2"/><rect class="fx-cup fx-solid" x="35.5" y="11" width="5" height="7.5" rx="2"/><path class="fx-w1" d="M15.5 12q-1.8 2.7 0 5.4M44.5 12q1.8 2.7 0 5.4"/><path class="fx-w2" d="M11.5 10q-3 4.7 0 9.4M48.5 10q3 4.7 0 9.4"/></svg>',
  scan: fxSvg('<rect x="4" y="3" width="16" height="18" rx="2"/><path class="fx-down" d="M7 6h10"/>'),
  print: fxSvg('<path d="M7 8V3h10v5"/><rect x="3" y="8" width="18" height="8" rx="2"/><path class="fx-out" d="M7 13h10v7H7z"/>'),
  vcam: FX_CLOUD('<rect x="1" y="4" width="12" height="12" rx="2"/><path d="M13 8.5l5.5-3v9l-5.5-3z"/>'),
  mic: FX_CLOUD('<rect x="6.5" y="1.5" width="6" height="10" rx="3"/><path d="M3 9a6.5 6.5 0 0 0 13 0M9.5 15.5V19"/>'),
  obs: fxSvg('<circle cx="12" cy="12" r="9"/><path class="fx-turn" d="M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18"/><path d="M3 12h18"/>'),
  drive: fxSvg('<rect x="3" y="7" width="18" height="10" rx="2"/><path class="fx-beat" d="M7 12h.01"/><path d="M11 12h6"/>'),
  fav: fxSvg('<path class="fx-star" d="M12 3l2.7 5.8 6.3.8-4.6 4.3 1.2 6.2L12 17l-5.6 3.1 1.2-6.2L3 9.6l6.3-.8z"/>'),
  camera: fxSvg('<path d="M3 7h4l2-3h6l2 3h4v13H3z"/><circle class="fx-beat" cx="12" cy="13" r="4"/>'),
  settings: fxSvg('<g class="fx-spin"><circle cx="12" cy="12" r="3.2"/><path d="M12 2.5v4M12 17.5v4M2.5 12h4M17.5 12h4M5.3 5.3l2.8 2.8M15.9 15.9l2.8 2.8M5.3 18.7l2.8-2.8M15.9 8.1l2.8-2.8"/></g>'),
};
Object.assign(FX_SCENES, { hot: FX_SCENES.print, aobs: FX_SCENES.obs, unfav: FX_SCENES.fav, 'fav-stream': FX_SCENES.fav });
// Pulsanti che occupano lo stesso posto prima e dopo il clic.
const FX_SAME = { use: ['use', 'release'], fav: ['fav', 'unfav'], vcam: ['vcam', 'vcam-stop'], mic: ['mic', 'mic-stop'], obs: ['obs', 'obs-stop'], aobs: ['aobs', 'aobs-stop'], drive: ['drive', 'drive-stop'] };
const fxPlace = (a) => (a === 'urgent' || a === 'release' ? 'use' : a === 'unfav' ? 'fav' : a.replace(/-stop$/, ''));
const FX_DIALOGS = ['scan', 'print', 'hot', 'watch', 'listen', 'camera', 'settings'];
const FX_OUT = 'cubic-bezier(.2,.8,.2,1)', FX_SPRING = 'cubic-bezier(.3,1.7,.5,1)';

const fxButton = (f) => [...document.querySelectorAll('#devs [data-act]')].find((b) => b.dataset.key === f.key && (FX_SAME[f.place] || [f.place]).includes(b.dataset.act));
// Rimette gli strati in corso sui pulsanti appena ridisegnati.
function fxAttach() {
  for (const f of Object.values(FX)) {
    const b = fxButton(f);
    if (b && f.el.parentNode !== b) { b.classList.add('fx-on'); b.appendChild(f.el); }
  }
}
// Colori e testo veri di un pulsante (per arrivarci o partire da lì).
function fxLook(b) {
  const c = getComputedStyle(b);
  return { background: c.backgroundColor, color: c.color, text: [...b.childNodes].filter((n) => n.nodeType === 3).map((n) => n.data).join('').trim() };
}
class Fx {
  constructor(b, scene) {
    this.key = b.dataset.key;
    this.place = fxPlace(b.dataset.act);
    this.act = b.dataset.act;
    this.at = performance.now();
    const old = FX[this.id];
    const look = old ? { ...fxLook(b), text: '' } : fxLook(b);
    if (old) old.drop();
    this.el = document.createElement('span');
    this.el.className = 'fx';
    this.el.innerHTML = `<span class="fx-t"></span><span class="fx-s">${scene}</span>`;
    this.el.setAttribute('aria-hidden', 'true');
    this.label = this.el.firstChild;
    this.label.textContent = look.text;
    this.scene = this.el.lastChild;
    this.look = { background: look.background, color: look.color };
    Object.assign(this.el.style, this.look);
    this.loops = [];
    FX[this.id] = this;
    fxAttach();
  }
  get id() { return `${this.key}\n${this.place}`; }
  get live() { return FX[this.id] === this; }
  $(q) { return this.el.querySelector(q); }
  // Movimento che finisce lì dove arriva.
  async go(el, frames, o) {
    if (!el) return;
    const a = el.animate(frames, { duration: 300, easing: FX_OUT, fill: 'both', ...(typeof o === 'number' ? { duration: o } : o) });
    await a.finished.catch(() => {});
  }
  loop(el, frames, duration, o = {}) {
    if (!el) return null;
    const a = el.animate(frames, { duration, iterations: Infinity, easing: 'ease-in-out', ...o });
    this.loops.push(a);
    return a;
  }
  paint(to, ms = 300) {
    const from = this.look;
    this.look = { ...from, ...to };
    return this.go(this.el, [from, this.look], ms);
  }
  // Il testo si scioglie e compare la scena.
  open(ms = 280) {
    this.go(this.label, [{ opacity: 1, transform: 'none', filter: 'blur(0)' }, { opacity: 0, transform: 'scale(.8)', filter: 'blur(4px)' }], ms * 0.8);
    return this.go(this.scene, [{ opacity: 0, transform: 'scale(.5)' }, { opacity: 1, transform: 'none' }], { duration: ms, delay: ms * 0.35, easing: FX_SPRING });
  }
  // La scena torna testo: quello che il pulsante vero ha adesso.
  async close(ms = 320) {
    if (!this.live) return;
    const b = fxButton(this);
    if (b) {
      b.classList.remove('fx-on');
      const look = fxLook(b);
      b.classList.add('fx-on');
      this.label.textContent = look.text;
      this.paint({ background: look.background, color: look.color }, ms);
      this.go(this.scene, [{ opacity: 1, transform: 'none' }, { opacity: 0, transform: 'scale(.6)' }], ms * 0.7);
      await this.go(this.label, [{ opacity: 0, transform: 'scale(.8)', filter: 'blur(4px)' }, { opacity: 1, transform: 'none', filter: 'blur(0)' }], { duration: ms, delay: ms * 0.3, easing: FX_SPRING });
    }
    this.drop();
  }
  drop() {
    this.loops.forEach((a) => a.cancel());
    if (this.el.parentNode) this.el.parentNode.classList.remove('fx-on');
    this.el.remove();
    if (this.live) delete FX[this.id];
  }
}

const FX_GREEN = { background: '#1E8E3E', color: '#FFFFFF' };
const FX_ORANGE = { background: '#F59E0B', color: '#1B1200' };
// Dov'è arrivato il collegamento: on (attaccato), wait, queue, off.
function fxUsbState(key) {
  const u = S.uses.find((x) => x.key === key && x.running);
  const d = S.devices.find((x) => x.key === key);
  const h = d && d.state && d.state.holder && d.state.holder.client;
  if (!u) return 'off';
  if (u.attached) return 'on';
  return h && h !== S.me.name ? 'queue' : 'wait';
}
async function fxConnect(b, run) {
  const f = new Fx(b, FX_USB);
  const plug = f.$('.fx-plug');
  // La presa arriva da fuori e cerca l'attacco finché il server risponde.
  f.go(plug, [{ transform: 'translateX(-46px)' }, { transform: 'translateX(-10px)' }], { duration: 520, delay: 120 });
  f.loop(f.$('.fx-flow'), [{ strokeDashoffset: 14 }, { strokeDashoffset: 0 }], 500, { easing: 'linear' });
  f.loop(f.$('.fx-led'), [{ opacity: 0.25 }, { opacity: 1 }, { opacity: 0.25 }], 700);
  f.open();
  const done = run();
  await fxSleep(640);
  const seek = f.live && f.loop(plug, [{ transform: 'translateX(-10px)' }, { transform: 'translateX(-2px)' }, { transform: 'translateX(-10px)' }], 900);
  await done.catch(() => {});
  const end = performance.now() + 60000;
  let st;
  while (f.live && (st = fxUsbState(f.key)) === 'wait' && performance.now() < end) {
    await fxSleep(350);
    if (f.live && S.redraw && $('#devs')) await S.redraw().catch(() => {});
  }
  if (!f.live) return;
  if (st === 'on') {
    const x = getComputedStyle(plug).transform;
    if (seek) seek.cancel();
    f.paint(FX_GREEN, { duration: 380, delay: 120 });
    f.go(f.$('.fx-sparks'), [{ opacity: 0, transform: 'scale(.3)' }, { opacity: 1, offset: 0.35 }, { opacity: 0, transform: 'scale(1.5)' }], { duration: 560, delay: 140 });
    f.go(f.el, [{ boxShadow: '0 0 0 0 rgba(30,142,62,.55)' }, { boxShadow: '0 0 0 9px rgba(30,142,62,0)' }], { duration: 700, delay: 140 });
    await f.go(plug, [{ transform: x }, { transform: 'translateX(9px)' }], { duration: 340, easing: FX_SPRING });
    await fxSleep(850);
  }
  await f.close();
}
async function fxRelease(b, run) {
  const back = FX[`${b.dataset.key}\nuse`];
  const f = new Fx(b, FX_USB);
  const plug = f.$('.fx-plug');
  const inside = 'translateX(9px)';
  f.go(plug, [{ transform: inside }, { transform: inside }], 1);
  f.el.classList.add('fx-off');
  f.paint(FX_ORANGE, 260);
  f.open(back ? 160 : 280);
  await fxSleep(420);
  const done = run();
  // Tira finché il server non l'ha ripreso.
  const pull = f.live && f.loop(plug, [{ transform: inside }, { transform: 'translateX(5px)' }, { transform: inside }], 460);
  // Basta che il dispositivo risulti libero: il comando si chiude dietro.
  let over = false;
  done.catch(() => {}).then(() => { over = true; });
  await fxSleep(420);
  const end = performance.now() + 15000;
  while (f.live && fxUsbState(f.key) !== 'off' && performance.now() < end) {
    await fxSleep(over ? 350 : 200);
    if (f.live && S.redraw && $('#devs')) await S.redraw().catch(() => {});
  }
  if (!f.live) return;
  if (pull) pull.cancel();
  const b2 = fxButton(f);
  if (b2) { b2.classList.remove('fx-on'); const l = fxLook(b2); b2.classList.add('fx-on'); f.paint({ background: l.background, color: l.color }, { duration: 420, delay: 100 }); }
  f.go(f.$('.fx-sparks'), [{ opacity: 0, transform: 'scale(.3)' }, { opacity: 1, offset: 0.35 }, { opacity: 0, transform: 'scale(1.5)' }], 480);
  await f.go(plug, [{ transform: inside }, { transform: 'translateX(-14px)', offset: 0.45 }, { transform: 'translateX(-70px)' }], { duration: 680, easing: 'cubic-bezier(.4,0,.6,1)' });
  await f.close();
}
// «Guarda live»: il punto REC cresce e si accende, poi da lì si apre la
// finestra; resta acceso finché la finestra è aperta.
async function fxLive(b, run) {
  const f = new Fx(b, FX_REC);
  const dot = f.$('.fx-rec b');
  f.open(240);
  f.go(f.$('.fx-live'), [{ opacity: 0, transform: 'translateX(-6px)' }, { opacity: 1, transform: 'none' }], { duration: 240, delay: 260 });
  await f.go(dot, [{ transform: 'scale(.3)', background: '#9AA0A6' }, { transform: 'scale(1.5)', background: '#E5383B', offset: 0.6 }, { transform: 'scale(1)', background: '#E5383B' }], { duration: 460, delay: 60 });
  f.$('.fx-rec').querySelectorAll('i').forEach((r, n) => f.loop(r, [{ transform: 'scale(.5)', opacity: 0.9 }, { transform: 'scale(2.3)', opacity: 0 }], 1500, { delay: n * 750, easing: 'ease-out' }));
  f.loop(dot, [{ opacity: 1 }, { opacity: 0.45 }, { opacity: 1 }], 1500);
  try { await run(); } finally { await fxSleep(160); await f.close(); }
}
// Tutti gli altri: il disegno dell'azione, finché è pronta.
async function fxAir(b, run) {
  const f = new Fx(b, FX_SCENES[fxPlace(b.dataset.act)]);
  const stop = /-stop$/.test(f.act);
  const src = f.$('.fx-src'), full = f.$('.fx-full');
  const gone = 'inset(-10% 100% -10% -10%)', here = 'inset(-10% -10% -10% -10%)';
  // All'andata il disegno si consuma da destra e i granelli salgono nella
  // nuvola; al ritorno il contrario.
  const bits = [...f.el.querySelectorAll('.fx-bits rect')];
  const fly = (n) => {
    const x = +bits[n].getAttribute('x'), y = +bits[n].getAttribute('y');
    const far = `translate(${(48 - x).toFixed(1)}px, ${(11 - y).toFixed(1)}px) scale(.3)`, mid = `translate(${(24 - x * 0.5).toFixed(1)}px, ${(-3 - (n % 5) * 1.6).toFixed(1)}px) rotate(${n * 40}deg)`;
    const way = [{ transform: 'none', opacity: 0 }, { transform: 'none', opacity: 1, offset: 0.12 }, { transform: mid, opacity: 1, offset: 0.55 }, { transform: far, opacity: 0 }];
    const delay = 240 + (stop ? x : 19 - x) * 24;
    return f.go(bits[n], way, { duration: 620, delay, easing: 'cubic-bezier(.45,.05,.45,1)', direction: stop ? 'reverse' : 'normal' });
  };
  f.go(src, stop ? [{ clipPath: gone }, { clipPath: here }] : [{ clipPath: here }, { clipPath: gone }], { duration: 560, delay: stop ? 640 : 260, easing: 'linear' });
  f.go(full, stop ? [{ opacity: 1, transform: 'none' }, { opacity: 0, transform: 'scale(.6)' }] : [{ opacity: 0, transform: 'scale(.5)' }, { opacity: 1, transform: 'scale(1.12)', offset: 0.8 }, { opacity: 1, transform: 'none' }], { duration: 640, delay: 460 });
  f.go(src, stop ? [{ opacity: 0 }, { opacity: 1 }] : [{ opacity: 1 }, { opacity: 0 }], { duration: 60, delay: stop ? 640 : 800 });
  f.open(260);
  const p = run();
  await Promise.all([bits.map((_, n) => fly(n))].flat());
  // Pronto in ritardo (il driver parte): la nuvola respira.
  f.loop(f.$('.fx-puff'), [{ transform: 'none' }, { transform: 'scale(1.08)' }, { transform: 'none' }], 900);
  await p.catch(() => {});
  await fxSleep(220);
  await f.close();
  return p;
}
async function fxOther(b, run) {
  const f = new Fx(b, FX_SCENES[fxPlace(b.dataset.act)]);
  if (f.place === 'listen') {
    // Il testo diventa un paio di cuffie: l'archetto si disegna, i padiglioni
    // scattano e parte il suono.
    f.go(f.$('.fx-band'), [{ strokeDashoffset: 1 }, { strokeDashoffset: 0 }], { duration: 340, delay: 90 });
    f.el.querySelectorAll('.fx-cup').forEach((x) => f.go(x, [{ transform: 'scale(0)' }, { transform: 'scale(1)' }], { duration: 300, delay: 330, easing: FX_SPRING }));
    f.el.querySelectorAll('.fx-w1, .fx-w2').forEach((x, n) => f.loop(x, [{ opacity: 0 }, { opacity: 1 }, { opacity: 0 }], 700, { delay: 520 + n * 160, fill: 'backwards' }));
  }
  f.loop(f.$('.fx-down'), [{ transform: 'none' }, { transform: 'translateY(12px)' }, { transform: 'none' }], 1000);
  f.loop(f.$('.fx-out'), [{ transform: 'translateY(-5px)', opacity: 0 }, { transform: 'none', opacity: 1, offset: 0.7 }, { transform: 'none', opacity: 1 }], 900);
  f.loop(f.$('.fx-beat'), [{ transform: 'scale(1)' }, { transform: 'scale(1.25)' }, { transform: 'scale(1)' }], 600);
  f.loop(f.$('.fx-turn'), [{ transform: 'scaleX(1)' }, { transform: 'scaleX(.2)' }, { transform: 'scaleX(1)' }], 900);
  f.loop(f.$('.fx-spin'), [{ transform: 'rotate(0)' }, { transform: 'rotate(360deg)' }], 1400, { easing: 'linear' });
  if (f.place === 'fav') f.go(f.$('.fx-star'), [{ transform: 'rotate(0) scale(.6)', fill: 'transparent' }, { transform: 'rotate(220deg) scale(1.35)', fill: '#F2B01E', stroke: '#F2B01E', offset: 0.6 }, { transform: 'rotate(360deg) scale(1)', fill: f.act === 'unfav' ? 'transparent' : '#F2B01E', stroke: '#F2B01E' }], { duration: 620, delay: 80 });
  f.open(220);
  if (FX_DIALOGS.includes(f.act)) {
    // Fino all'apertura della finestra (può dover chiedere al server).
    if (f.place === 'listen') await fxSleep(650);
    const p = run();
    await Promise.race([p.catch(() => {}), new Promise((ok) => (S.fxOpened = ok))]);
    await fxSleep(300);
    f.close();
    return p;
  }
  const p = run();
  await Promise.all([p.catch(() => {}), fxSleep(700)]);
  await f.close();
  return p;
}
// Rilasciare a metà lavoro taglia la stampa o la scansione: se adesso passano
// dati si chiede, altrimenti basta il clic.
const FLOW = (v) => (v >= 1048576 ? `${(v / 1048576).toFixed(1).replace('.', L(',', '.'))} MB/s` : `${Math.max(1, Math.round(v / 1024))} KB/s`);
async function busyUses(key) {
  const uses = await call('/api/uses', { fresh: true }).catch(() => []);
  return uses.filter((u) => u.running && u.flow > 0 && (!key || u.key === key));
}
const FLOW_RISK = () => ({
  printer: L('Se la rilasci adesso la stampa si interrompe a metà.', 'Releasing it now cuts the print short.'),
  scanner: L('Se lo rilasci adesso la scansione si interrompe a metà.', 'Releasing it now cuts the scan short.'),
  storage: L('Se lo rilasci adesso i file che stai copiando restano incompleti.', 'Releasing it now leaves the files being copied incomplete.'),
  webcam: L('Un programma la sta usando: il video si ferma.', 'A program is using it: the video stops.'),
  audio: L('Un programma lo sta usando: l’audio si ferma.', 'A program is using it: the audio stops.'),
});
async function releaseOk(key) {
  const busy = await busyUses(key);
  if (!busy.length) return true;
  const kind = (u) => (S.devices.find((x) => x.key === u.key) || {}).kind;
  let timer;
  const v = await dialog(`<div class="ask"><span class="ask-ic">${fxSvg('<path d="M12 3.5L22 20H2z"/><path d="M12 10v4.5M12 17.3v.01"/>')}</span><div><h3>${busy.length === 1 ? L(`${esc(busy[0].name)} sta lavorando`, `${esc(busy[0].name)} is working`) : L('Ci sono dispositivi al lavoro', 'Some devices are working')}</h3>
      ${busy.map((u) => `<p class="text">${busy.length > 1 ? `<b>${esc(u.name)}</b>: ` : ''}${FLOW_RISK()[kind(u)] || L('Se lo rilasci adesso il lavoro in corso si interrompe.', 'Releasing it now cuts the job in progress short.')}</p>`).join('')}
      <div class="flow"><i></i></div><p class="meta" id="flow-now">${L('Dati in corso', 'Data flowing')}: <b>${FLOW(busy.reduce((n, u) => n + u.flow, 0))}</b></p></div></div>
    <div class="dlg-actions"><button class="btn" value="" autofocus>${L('Aspetto che finisca', 'I’ll wait')}</button><button class="btn rel" value="ok">${L('Rilascia comunque', 'Release anyway')}</button></div>`, { onOpen: (d) => {
    timer = setInterval(async () => {
      const now = await busyUses(key), out = $('#flow-now');
      if (!d.open || !out) return clearInterval(timer);
      d.querySelector('.flow').classList.toggle('done', !now.length);
      d.querySelector('.btn.rel').textContent = now.length ? L('Rilascia comunque', 'Release anyway') : L('Rilascia', 'Release');
      out.innerHTML = now.length ? `${L('Dati in corso', 'Data flowing')}: <b>${FLOW(now.reduce((n, u) => n + u.flow, 0))}</b>` : `<b>${L('Ha finito: adesso puoi rilasciare.', 'It has finished: you can release it now.')}</b>`;
    }, 1500);
  } });
  clearInterval(timer);
  return v === 'ok';
}
function fxAction(b) {
  if (b.dataset.act === 'release' && !b.dataset.ok) {
    if (S.asking) return Promise.resolve();
    S.asking = true;
    return releaseOk(b.dataset.key).finally(() => (S.asking = false)).then((ok) => {
      // Intanto la pagina può essersi ridisegnata: il pulsante di adesso.
      const n = ok && [...document.querySelectorAll('#devs [data-act=release]')].find((x) => x.dataset.key === b.dataset.key);
      if (!n) return;
      n.dataset.ok = '1';
      return fxAction(n);
    });
  }
  const { act: a, key } = b.dataset;
  const now = FX[`${key}\n${fxPlace(a)}`];
  // Doppio clic: il primo sta già facendo il suo lavoro.
  if (now && (now.act === a || performance.now() - now.at < 900)) return Promise.resolve();
  const run = () => deviceAction(a, key);
  if (fxCalm()) return run();
  // Gli errori si mostrano comunque, l'animazione non li nasconde.
  let r = null;
  const once = () => (r = run());
  const f = a === 'use' || a === 'urgent' ? fxConnect(b, once) : a === 'release' ? fxRelease(b, once) : a === 'watch' ? fxLive(b, once) : /^(vcam|mic)(-stop)?$/.test(a) ? fxAir(b, once) : FX_SCENES[fxPlace(a)] ? fxOther(b, once) : once();
  return f.then(() => r);
}
// Le schede scivolano al posto nuovo invece di saltarci (il testo sopra i
// pulsanti cambia altezza).
function fxPlaces(box) {
  if (fxCalm() || !Object.keys(FX).length) return () => {};
  const at = () => Object.fromEntries([...box.querySelectorAll('[data-card]')].map((c) => [c.dataset.card, { c, y: c.getBoundingClientRect().top, h: c.offsetHeight, b: c.querySelector('.card-bottom').getBoundingClientRect().top }]));
  const old = at();
  return () => {
    for (const [k, n] of Object.entries(at())) {
      const o = old[k];
      if (!o) continue;
      const dy = o.y - n.y, db = o.b - n.b - dy;
      if (dy) n.c.animate([{ transform: `translateY(${dy}px)` }, { transform: 'none' }], { duration: 320, easing: FX_OUT });
      if (!db) continue;
      n.c.querySelector('.card-bottom').animate([{ transform: `translateY(${db}px)` }, { transform: 'none' }], { duration: 320, easing: FX_OUT });
      const t = n.c.querySelector('.text');
      if (t && n.h !== o.h) t.animate([{ opacity: 0 }, { opacity: 0, offset: 0.4 }, { opacity: 1 }], 420);
    }
  };
}
// Le finestre nascono dal pulsante premuto e chiudendole ci rientrano.
let fxFrom = null;
document.addEventListener('click', (e) => { const b = e.target.closest && e.target.closest('.btn'); if (b && !b.closest('#dlg')) fxFrom = { b, r: b.getBoundingClientRect(), t: performance.now() }; }, true);
function fxDialog(d) {
  if (S.fxOpened) { S.fxOpened(); S.fxOpened = null; }
  const w = d.getBoundingClientRect();
  const from = fxFrom && performance.now() - fxFrom.t < 8000 ? fxFrom.r : null;
  const x = from ? from.left + from.width / 2 - (w.left + w.width / 2) : 0;
  const y = from ? from.top + from.height / 2 - (w.top + w.height / 2) : 12;
  const k = from ? Math.max(0.08, Math.min(0.5, from.width / w.width)) : 0.96;
  d.style.setProperty('--from', `translate(${x}px, ${y}px) scale(${k})`);
  if (fxCalm()) return;
  d.animate([{ transform: `translate(${x}px, ${y}px) scale(${k})`, opacity: 0 }, { opacity: 1, offset: 0.35 }, { transform: 'none', opacity: 1 }], { duration: 380, easing: 'cubic-bezier(.2,.9,.25,1)' });
}

// Edge e Chrome scrivono in basso l'indirizzo del collegamento sotto il
// puntatore («127.0.0.1:…/#/dispositivi»), e non si può spegnere. Mentre ci
// si passa sopra, quelli interni restano senza indirizzo; torna al clic.
const hideHref = (a) => {
  if (!a.hasAttribute('href') || a.origin !== location.origin) return;
  a.dataset.href = a.getAttribute('href');
  if (!a.hasAttribute('tabindex')) { a.tabIndex = 0; a.dataset.tab = '1'; }
  a.removeAttribute('href');
};
const showHref = (a) => {
  if (a.dataset.href === undefined) return;
  if (!a.hasAttribute('href')) a.setAttribute('href', a.dataset.href);
  delete a.dataset.href;
  if (a.dataset.tab) { a.removeAttribute('tabindex'); delete a.dataset.tab; }
};
const linkOf = (e) => e.target.closest && e.target.closest('a');
document.addEventListener('pointerover', (e) => { const a = linkOf(e); if (a) hideHref(a); }, true);
document.addEventListener('pointerout', (e) => { const a = linkOf(e); if (a && !a.contains(e.relatedTarget)) showHref(a); }, true);
document.addEventListener('keydown', (e) => { const a = linkOf(e); if (a) showHref(a); }, true);
document.addEventListener('click', (e) => {
  const a = linkOf(e);
  if (!a || a.dataset.href === undefined) return;
  showHref(a);
  setTimeout(() => { if (a.isConnected && a.matches(':hover')) hideHref(a); }, 0);
}, true);

/** «Avvisami»: una notifica quando si libera o torna collegato, senza mettersi in coda. */
function tellBtn(d) {
  const on = ((S.fav && S.fav.tell) || []).includes(d.key);
  return `<button class="btn ${on ? 'tell' : ''}" type="button" data-act="tell" data-key="${esc(d.key)}" aria-pressed="${on}" title="${L('Una notifica su questo PC quando si può usare, senza mettersi in coda. Vale una volta, per un giorno.', 'A notification on this PC when it can be used, without joining the queue. Once, within a day.')}">${on ? L('✓ Ti avviso', '✓ I will tell you') : L('Avvisami', 'Tell me when free')}</button>`;
}
/** Schede divise per gruppo, se il server ne ha; ogni gruppo si può chiudere. */
function groupedCards(list, card) {
  const names = [...new Set(list.map((d) => d.group || ''))].sort((a, b) => !a - !b || a.localeCompare(b, undefined, { numeric: true }));
  if (names.length < 2 && !names[0]) return list.map(card).join('');
  const shut = jsonOf('lanusb-groups-shut', []);
  return names.map((n) => {
    const l = list.filter((d) => (d.group || '') === n), off = shut.includes(n), used = l.filter((d) => holderOf(d)).length;
    return `<h2 class="grp"><button type="button" data-grp="${esc(n)}" aria-expanded="${!off}"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="m6 9 6 6 6-6"/></svg>${esc(n || L('Senza gruppo', 'No group'))}<small>${l.length === 1 ? L('1 dispositivo', '1 device') : L(`${l.length} dispositivi`, `${l.length} devices`)}${used ? L(`, ${used} in uso`, `, ${used} in use`) : ''}</small></button></h2>${off ? '' : l.map(card).join('')}`;
  }).join('');
}
/** «lun–ven 09:00–18:00». */
function openHours(h) {
  const n = WEEK('short'), d = h.days & 127;
  return `${{ 127: L('ogni giorno', 'every day'), 31: `${n[0]}–${n[4]}`, 63: `${n[0]}–${n[5]}` }[d] || n.filter((_, i) => d & (1 << i)).join(' ')} ${hm(h.from)}–${hm(h.to)}`;
}

function deviceCard(d, own, manage = own) {
  const st = d.state || {};
  const holder = st.holder && st.holder.client;
  const mine = holder && holder === S.me.name;
  const queue = st.queue || [];
  const use = S.uses.find((u) => u.key === d.key);
  const using = use && use.running;
  const sv = servicesOf(d);
  const pills = [];
  const k = esc(d.key);
  let text = '';
  // Pulsanti in tre gruppi, sempre nello stesso ordine e in fondo alla
  // scheda: AutoShare, USB fisico e preferito, server e impostazioni.
  const btn = [];
  const shared = [];
  // Stato in una sola etichetta: STATO · dettaglio.
  const state = (cls, what, detail) => pills.push(`<span class="pill state ${cls}"><b>${what}</b> · ${detail}</span>`);
  if (!d.online) state('bad', L('Non disponibile', 'Unavailable'), L('scollegato dal server', 'unplugged from the server'));
  else if (!isShared(d)) state('bad', L('Non disponibile', 'Unavailable'), L('bloccato dal server', 'blocked by the server'));
  else if (holder) state(mine ? 'ok' : 'warn', L('In uso', 'In use'), mine ? L('questo PC', 'this PC') : esc(holder));
  else if (d.closed) state('warn', L('Fuori orario', 'Closed'), esc(openHours(d.hours)));
  else state('ok', L('Libero', 'Free'), L('in locale', 'local'));
  if (d.hours && !d.closed && isShared(d)) pills.push(`<span class="pill" title="${L('Il server lo condivide solo in questi orari', 'The server shares it only at these times')}">${esc(openHours(d.hours))}</span>`);
  const fav = isFav(d);
  const favStream = fav && favOf(d).when === 'stream';
  if (fav && favStream) {
    const on = S.fav.stream && S.fav.stream.active;
    pills.push(`<span class="pill ok" title="${L('Collegato solo durante lo streaming di giochi (Sunshine, Apollo o «lanusb stream on»)', 'Connected only while game streaming (Sunshine, Apollo or “lanusb stream on”)')}">★ ${L('Solo in streaming', 'Only while streaming')}${on ? L(' · streaming in corso', ' · streaming now') : ''}${S.fav.paused ? L(' (in pausa)', ' (paused)') : ''}</span>`);
  } else if (fav) pills.push(`<span class="pill ok" title="${L('Collegato in USB fisico a ogni accesso e ricollegato se cade', 'Connected as physical USB at every sign-in and reconnected if it drops')}">★ ${L('Preferito', 'Favorite')}${S.fav.paused ? L(' (in pausa)', ' (paused)') : ''}</span>`);
  if (d.kind === 'printer') pills.push(...supplyPills(d));
  if ((d.functions || []).includes('smart_card')) pills.push(`<span class="pill warn" title="${L('Firma digitale, CNS, CIE e token: il lettore va preso intero in USB fisico da una postazione alla volta; i tempi stretti delle smart card non reggono reti lente o Wi‑Fi instabile', 'Digital signature cards and tokens: the reader must be taken whole as physical USB by one workstation at a time; smart card timing does not tolerate slow networks or flaky Wi‑Fi')}">${L('Solo USB fisico, uso esclusivo', 'Physical USB only, exclusive use')}</span>`);
  if (d.special && SPECIAL[d.special]) pills.push(`<span class="pill" title="${esc(USAGE_HINT[d.usage] ? USAGE_HINT[d.usage]() : '')}">${SPECIAL[d.special]}</span>`);

  if (!isShared(d)) {
    text = own ? L('I client non lo vedono tra quelli da usare e le loro richieste vengono rifiutate. Per sbloccarlo: «Sul server» → «Condiviso».', 'Clients do not get it among the usable devices and their requests are refused. To unblock it: “On the server” → “Shared”.') : '';
  } else if (d.closed && !own && !mine && !using) {
    text = L(`Il server lo condivide <b>${esc(openHours(d.hours))}</b>.`, `The server shares it <b>${esc(openHours(d.hours))}</b>.`);
  } else {
    // USB fisico: intero su questo PC, uno alla volta, con passaggio automatico.
    if (sv.includes('physical')) {
      const myPos = queue.findIndex((w) => w.client === S.me.name);
      if (holder && !mine) text = myPos >= 0 ? L(`Sei <b>${nth(myPos + 1)} in coda</b> per l'USB fisico: passa a te appena ${esc(holder)} ha finito.`, `You are <b>${nth(myPos + 1)} in the queue</b> for physical USB: it comes to you as soon as ${esc(holder)} is done.`) : L(`In uso da ${esc(holder)} da ${dur((st.holder.held_for || 0) * 1000)}`, `In use by ${esc(holder)} for ${dur((st.holder.held_for || 0) * 1000)}`) + (st.holder.busy ? ` · ${esc(st.holder.busy)}` : '');
      else if (mine) text = L('Collegato qui come un dispositivo USB. Rilascialo quando hai finito: torna al server o passa a chi aspetta.', 'Attached here as a USB device. Release it when you are done: it goes back to the server or on to whoever is waiting.');
      if (d.kind === 'storage' && mine) text += `<br><span class="meta">${L('Rilasciando, LanUSB la espelle in sicurezza prima di scollegarla.', 'When released, LanUSB ejects it safely before detaching it.')}</span>`;
      if (queue.length) text += `<br><span class="meta">${L('In coda', 'Queue')}: ${queue.map((w) => esc(w.client)).join(', ')}</span>`;
      if (using) btn.push(`<button class="btn rel" type="button" data-act="release" data-key="${k}">${L('Rilascia', 'Release')}</button>`);
      else {
        btn.push(`<button class="btn p" type="button" data-act="use" data-key="${k}" title="${L('Il dispositivo intero passa a questo PC, come se fosse collegato qui', 'The whole device passes to this PC, as if it were plugged in here')}">${L('Usa in USB fisico', 'Use as physical USB')}</button>`);
        if (holder && !mine) btn.push(`<button class="btn" type="button" data-act="urgent" data-key="${k}">${L('Urgente', 'Urgent')}</button>`);
        if (holder && !mine && myPos < 0) btn.push(tellBtn(d));
      }
      btn.push(`<button class="btn" type="button" data-act="when" data-key="${k}" title="${fav ? esc(favWhen(favOf(d))) + ' · ' : ''}${L('Questo PC lo collega da solo: sempre, quando apri un programma, in certi orari o durante lo streaming', 'This PC connects it by itself: always, when you open a program, at certain times or while streaming')}">${fav ? `<span class="cut">★ ${esc(favWhen(favOf(d), true))}</span>` : L('☆ Automatico…', '☆ Automatic…')}</button>`);
      if (mine && using && ['controller', 'sim_rig'].includes(d.special)) btn.push(`<button class="btn" type="button" data-act="pad" data-key="${k}" title="${L('Pulsanti, levette, grilletti, vibrazione e frequenza di risposta', 'Buttons, sticks, triggers, vibration and response rate')}">${L('Prova', 'Test')}</button>`);
      if (mine && using && (d.usage === 'long_jobs' || (use.log || []).some((l) => /serial/i.test(l)))) btn.push(`<button class="btn" type="button" data-act="serial" data-key="${k}" title="${L('Messaggi della scheda o della stampante 3D, e invio di comandi', 'Messages of the board or 3D printer, and sending commands')}">${L('Console seriale', 'Serial console')}</button>`);
      if (d.special === 'radio' && mine) text += `<br><span class="meta">${L('Radio: resta a questo PC finché la usi. In Home Assistant, Zigbee2MQTT o nel programma SDR scegli la porta o il ricevitore indicato sotto.', 'Radio: it stays with this PC while you use it. In Home Assistant, Zigbee2MQTT or your SDR program choose the port or receiver shown below.')}</span>`;
      else if (d.usage === 'long_jobs' && mine) text += `<br><span class="meta">${L('Lavoro lungo: finché passano dati non viene tolto a questo PC. Nel programma (LightBurn, PrusaSlicer, OctoPrint) scegli la porta seriale indicata sotto.', 'Long job: while data flows it is not taken from this PC. In your program (LightBurn, PrusaSlicer, OctoPrint) choose the serial port shown below.')}</span>`;
    }
    // AutoShare: il server tiene il dispositivo e lo usano tutti insieme.
    const as = [];
    if (sv.includes('scan')) as.push(`<button class="btn" type="button" data-act="scan" data-key="${k}">${L('Scansiona…', 'Scan…')}</button>`);
    if (sv.includes('print')) as.push(`<button class="btn" type="button" data-act="print" data-key="${k}">${L('Stampa foto…', 'Print photo…')}</button>`);
    if (sv.includes('print')) {
      const hot = hotOf(d);
      as.push(`<button class="btn" type="button" data-act="hot" data-key="${k}" title="${L('Le foto lasciate in una cartella di questo PC si stampano da sole', 'Photos dropped into a folder on this PC are printed automatically')}">${L('Stampa automatica…', 'Automatic printing…')}</button>`);
      if (hot) text += `<br><b>${L('Stampa automatica attiva', 'Automatic printing on')}</b>: ${esc(hot.folder)}`;
    }
    // Vicini: dal vivo (video e audio), virtuali, poi il webserver largo.
    const live = [], virt = [], web = [];
    if (sv.includes('video')) {
      const vc = S.uses.find((u) => u.key === 'vcam:' + d.key && u.running);
      // La fotocamera ha già il mirino dal vivo nella sua finestra.
      if (d.kind !== 'still_camera') live.push(`<button class="btn" type="button" data-act="watch" data-key="${k}">${L('Guarda live', 'Watch live')}</button>`);
      virt.push(vc ? `<button class="btn" type="button" data-act="vcam-stop" data-key="${k}">${L('Ferma webcam virtuale', 'Stop virtual webcam')}</button>`
        : `<button class="btn" type="button" data-act="vcam" data-key="${k}" title="${L('Appare ai programmi di questo PC come «LanUSB Webcam»', 'Shows up to the programs on this PC as “LanUSB Webcam”')}">${L('Webcam virtuale', 'Virtual webcam')}</button>`);
      if (vc) text += `<br><b>${L('Attiva come «LanUSB Webcam» su questo PC', 'Active as “LanUSB Webcam” on this PC')}</b>: ${L('sceglila in Zoom, Teams, OBS (Dispositivo di acquisizione video) o nel programma di acquisizione.', 'pick it in Zoom, Teams, OBS (Video Capture Device) or the capture program.')}` + (vc.log && vc.log.length ? `<div class="log">${esc(vc.log.slice(-1).join(''))}</div>` : '');
      // OBS e programmi di registrazione: pagina e indirizzo locali.
      const ob = S.uses.find((u) => u.key === 'obs:' + d.key && u.running);
      web.push(ob ? `<button class="btn" type="button" data-act="obs-stop" data-key="${k}">${L('Ferma webserver', 'Stop web server')}</button>`
        : `<button class="btn" type="button" data-act="obs" data-key="${k}" title="${L('Indirizzi da incollare in OBS (Sorgente browser o Sorgente multimediale), VLC o ffmpeg', 'Addresses to paste into OBS (Browser source or Media source), VLC or ffmpeg')}">${L('Webserver', 'Web server')}</button>`);
      if (ob) {
        const line = (ob.log || []).find((l) => l.includes('http://127.0.0.1')) || '';
        const urls = line.match(/http:\/\/127\.0\.0\.1:\d+\/\S*/g) || [];
        text += `<br><b>Webserver</b>: ${urls.length ? `${L('Sorgente browser', 'Browser source')} <code>${esc(urls[0])}</code> ${L('(consigliata: decodifica nel chip video)', '(recommended: decoding in the video chip)')}${urls[1] ? ` · ${L('Sorgente multimediale', 'Media source')} <code>${esc(urls[1])}</code>` : ''}` : L('avvio…', 'starting…')}`;
        if ((ob.log || []).some((l) => l.includes('/audio.wav'))) text += ` · ${L('Audio', 'Audio')}: ${audioUrlText(ob)}`;
      }
    }
    if (sv.includes('audio')) {
      live.push(`<button class="btn" type="button" data-act="listen" data-key="${k}">${L('Solo ascolta', 'Listen only')}</button>`);
      const mc = S.uses.find((u) => u.key === 'mic:' + d.key && u.running);
      virt.push(mc ? `<button class="btn" type="button" data-act="mic-stop" data-key="${k}">${L('Ferma microfono virtuale', 'Stop virtual microphone')}</button>`
        : `<button class="btn" type="button" data-act="mic" data-key="${k}" title="${L('Appare ai programmi di questo PC come microfono (Zoom, Teams, Discord, OBS, programmi di registrazione)', 'Shows up to the programs on this PC as a microphone (Zoom, Teams, Discord, OBS, recording programs)')}">${L('Microfono virtuale', 'Virtual microphone')}</button>`);
      if (mc) text += `<br><b>${L('Attivo come microfono su questo PC', 'Active as a microphone on this PC')}</b>` + (mc.log && mc.log.length ? `<div class="log">${esc(mc.log.slice(-2).join('\n'))}</div>` : '');
      // Senza video il server per OBS è solo audio.
      if (!sv.includes('video')) {
        const ao = S.uses.find((u) => u.key === 'aobs:' + d.key && u.running);
        web.push(ao ? `<button class="btn" type="button" data-act="aobs-stop" data-key="${k}">${L('Ferma webserver', 'Stop web server')}</button>`
          : `<button class="btn" type="button" data-act="aobs" data-key="${k}" title="${L('Indirizzo da incollare in OBS (Sorgente multimediale), VLC o ffmpeg', 'Address to paste into OBS (Media source), VLC or ffmpeg')}">${L('Webserver', 'Web server')}</button>`);
        if (ao) text += `<br><b>Webserver</b>: ${audioUrlText(ao)}`;
      }
    }
    if (sv.includes('serial') && !mine) live.push(`<button class="btn" type="button" data-act="serial-net" data-key="${k}" title="${L('Dati dal vivo, grafico e comandi, senza driver su questo PC: la porta resta sul server e la vedono più PC insieme', 'Live data, chart and commands, no driver on this PC: the port stays on the server and several PCs see it together')}">${L('Console seriale', 'Serial console')}</button>`);
    as.push(...live, ...virt, ...web);
    if (sv.includes('camera')) {
      if (d.online && S.features && S.features.includes('tether')) as.push(`<a class="btn" href="#/scatto/${k}" title="${L('Ogni foto scattata compare subito grande su questo schermo: si sceglie, si salva e si stampa', 'Every photo you take shows up large on this screen at once: choose, save and print')}">${L('Scatto in studio', 'Studio shooting')}</a>`);
      as.push(`<button class="btn" type="button" data-act="camera" data-key="${k}" title="${L('Foto sulla scheda, scatto e anteprima, dal server (serve gphoto2 sul server)', 'Photos on the card, shooting and preview, from the server (needs gphoto2 on the server)')}">${L('Foto e scatto…', 'Photos and shooting…')}</button>`);
    }
    if (sv.includes('files')) {
      const dv = S.uses.find((u) => u.key === 'drive:' + d.key && u.running);
      as.push(`<button class="btn" type="button" data-act="files" data-key="${k}">${L('Apri file', 'Open files')}</button>`);
      as.push(dv ? `<button class="btn" type="button" data-act="drive-stop" data-key="${k}">${L('Scollega unità', 'Disconnect drive')}</button>`
        : `<button class="btn" type="button" data-act="drive" data-key="${k}" title="${L('Il disco compare tra le unità di questo PC (Esplora file, Finder), come un’unità di rete', 'The disk shows up among the drives of this PC (File Explorer, Finder), like a network drive')}">${L('Collega come unità', 'Connect as drive')}</button>`);
      if (dv) text += `<br><b>${L('Collegato come unità di rete su questo PC', 'Connected as a network drive on this PC')}</b>` + (dv.log && dv.log.length ? `<div class="log">${esc(dv.log.slice(-1).join(''))}</div>` : '');
    }
    if (sv.includes('bluetooth')) as.push(`<button class="btn" type="button" data-act="bt" data-key="${k}">${L('Invia o ricevi file', 'Send or receive files')}</button>`);
    if (sv.includes('internet')) as.push(`<button class="btn" type="button" data-act="net" data-key="${k}">${L('Internet e rete Wi‑Fi', 'Internet and Wi‑Fi network')}</button>`);
    if (as.length) {
      if (holder) text += `<div class="meta as-note">${L(`AutoShare: riprende quando ${esc(holder)} lo rilascia`, `AutoShare: resumes when ${esc(holder)} releases it`)}</div>`;
      shared.push(...as);
    } else if (d.kind === 'printer') {
      text += `<div class="meta">${L('AutoShare: sul server non c’è ancora una coda di stampa per questa stampante (installa il driver sul server o sceglila in «Impostazioni…»); intanto si usa in USB fisico.', 'AutoShare: the server has no print queue for this printer yet (install the driver on the server or pick it in “Settings…”); meanwhile use it as physical USB.')}</div>`;
    }
  }
  if (!d.online && isShared(d) && !own && !d.key.startsWith('tel-') && !btn.some((b) => b.includes('data-act="tell"'))) btn.push(tellBtn(d));
  if (use && use.log && use.log.length) text += `<div class="log">${esc(use.log.slice(-2).join('\n'))}</div>`;
  text = text.replace(/^(<br>)+/, '');
  const cur = isShared(d) ? 'auto_share' : 'disabled';
  // Fotocamera e microfono di un telefono (pagina web): niente impostazioni USB.
  const phone = d.key.startsWith('tel-');
  const redo = !phone && d.online && isShared(d) && (S.features || []).includes('restart') ? `<button class="btn ic" type="button" data-act="restart" data-key="${k}" title="${L('Riavvia il dispositivo: come staccare e riattaccare il cavo, da qui', 'Restart the device: like unplugging the cable and plugging it back in, from here')}" aria-label="${L('Riavvia il dispositivo', 'Restart the device')}"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v8"/><path d="M6.4 6.6a8 8 0 1 0 11.2 0"/></svg></button>` : '';
  const modeSel = own && !phone
    ? `<div class="btns foot"><label class="meta">${L('Sul server', 'On the server')} <select data-mode="${k}">${SHARE_OPTS().map(([v, l]) => `<option value="${v}" ${v === cur ? 'selected' : ''}>${l}</option>`).join('')}</select></label>
       <button class="btn" type="button" data-act="settings" data-key="${k}">${L('Impostazioni…', 'Settings…')}</button>${redo}</div>`
    : manage && !phone
      ? `<div class="btns foot"><button class="btn" type="button" data-act="settings" data-key="${k}" title="${L('Le impostazioni del dispositivo sul server, valide per tutti', 'The device settings on the server, valid for everyone')}">${L('Impostazioni…', 'Settings…')}</button>${redo}</div>`
      : redo ? `<div class="btns foot">${redo}</div>` : '';
  return `<div class="card ${using || mine ? 'hl' : ''} ${!isShared(d) || !d.online ? 'off' : ''}" data-card="${k}">
    <div class="row">${deviceIcon(d)}
      <div style="flex:1;min-width:0"><div class="name" title="${esc(d.name)}">${esc(d.name)}</div><div class="meta">${esc(kindText(d))} · ${phone ? L('📱 telefono o tablet', '📱 phone or tablet') : 'USB ' + esc(d.busid)}</div></div></div>
    <div class="pills">${pills.join('')}</div>
    ${d.note ? `<div class="dnote">${esc(d.note)}</div>` : ''}
    ${text ? `<div class="text">${text}</div>` : ''}
    <div class="card-bottom">
      ${shared.length ? `<div class="btns">${shared.join('')}</div>` : ''}
      ${btn.length ? `<div class="btns">${btn.join('')}</div>` : ''}
      ${modeSel}
    </div></div>`;
}

async function setMode(key, mode) {
  await act(async () => {
    const s = await srv(`/devices/${enc(key)}/settings`);
    s.mode = mode;
    await srv(`/devices/${enc(key)}/settings`, { method: 'PUT', json: s });
  }, mode === 'disabled' ? L('Bloccato: i client non possono usarlo', 'Blocked: clients cannot use it') : L('Sbloccato e condiviso', 'Unblocked and shared'));
}

async function deviceAction(a, key) {
  const d = S.devices.find((x) => x.key === key) || { name: key };
  if (a === 'use' || a === 'urgent' || a === 'borrow') {
    if (a === 'borrow' && !(await sure(L(`Prendere ${d.name} intero su questo PC? Gli altri client non potranno usarlo finché non lo restituisci.`, `Take the whole ${d.name} on this PC? Other clients cannot use it until you give it back.`)))) return;
    // Mouse, tastiera e Bluetooth attaccati al server servono a chi ci lavora davanti.
    if (a !== 'borrow' && !S.local && (d.kind === 'bluetooth' || (d.kind === 'input' && /mouse|keyboard|tastiera|trackball/i.test(d.name))) && !(await sure(L(`Prendere ${d.name}? Chi è davanti al server resta senza finché non lo rilasci.`, `Take ${d.name}? Whoever sits at the server is left without it until you release it.`)))) return;
    await act(() => call(`/api/use/${enc(key)}`, { method: 'POST', json: { name: d.name, urgent: a === 'urgent', borrow: a === 'borrow' } }), L(`Richiesta di ${d.name} inviata`, `Request for ${d.name} sent`));
  } else if (a === 'fav' || a === 'unfav' || a === 'fav-stream') {
    const stream = a === 'fav-stream';
    await act(() => call('/api/favorites', { method: 'POST', json: { key, name: d.name, on: a !== 'unfav', stream } }), a === 'unfav' ? L(`${d.name} tolto dai preferiti`, `${d.name} removed from favorites`) : stream ? L(`${d.name}: si collegherà durante lo streaming`, `${d.name}: will connect while streaming`) : L(`${d.name}: si collegherà a ogni accesso`, `${d.name}: will connect at every sign-in`));
  } else if (a === 'tell') {
    const on = !((S.fav && S.fav.tell) || []).includes(key);
    await act(() => call('/api/tell-free', { method: 'POST', json: { key, on } }), on ? L(`Quando ${d.name} si può usare ricevi una notifica`, `You get a notification when ${d.name} can be used`) : L('Avviso tolto', 'Alert removed'));
  } else if (a === 'release') {
    (S.released = S.released || {})[key] = Date.now();
    await act(() => call(`/api/use/${enc(key)}`, { method: 'DELETE' }), L(`${d.name} rilasciato`, `${d.name} released`));
  } else if (a === 'scan') return scanDialog(d);
  else if (a === 'print') return printStudio(d);
  else if (a === 'hot') return hotDialog(d);
  else if (a === 'when') await whenDialog(d);
  else if (a === 'watch') return webcamDialog(d);
  else if (a === 'listen') return audioDialog(d);
  else if (a === 'pad') return padDialog();
  else if (a === 'serial') return serialDialog(d);
  else if (a === 'serial-net') return serialDialog(d, true);
  else if (a === 'mic') await act(() => call(`/api/use/${enc('mic:' + key)}`, { method: 'POST', json: { name: d.name } }), L(`${d.name}: microfono virtuale in avvio…`, `${d.name}: virtual microphone starting…`));
  else if (a === 'mic-stop') await act(() => call(`/api/use/${enc('mic:' + key)}`, { method: 'DELETE' }), L('Microfono virtuale fermato', 'Virtual microphone stopped'));
  else if (a === 'aobs') await act(() => call(`/api/use/${enc('aobs:' + key)}`, { method: 'POST', json: { name: d.name } }), L(`${d.name}: webserver attivo (indirizzo nella scheda del dispositivo)`, `${d.name}: web server on (address on the device card)`));
  else if (a === 'aobs-stop') await act(() => call(`/api/use/${enc('aobs:' + key)}`, { method: 'DELETE' }), L('Webserver fermato', 'Web server stopped'));
  else if (a === 'restart') return restartDevice(d);
  else if (a === 'camera') return cameraDialog(d);
  else if (a === 'settings') return settingsDialog(d);
  else if (a === 'files') { location.hash = '#/disco/' + enc(key); return; }
  else if (a === 'bt') { location.hash = '#/bluetooth/' + enc(key); return; }
  else if (a === 'net') { location.hash = '#/rete/' + enc(key); return; }
  else if (a === 'vcam') await act(() => call(`/api/use/${enc('vcam:' + key)}`, { method: 'POST', json: { name: d.name } }), L(`${d.name}: ora è «LanUSB Webcam» su questo PC`, `${d.name}: now “LanUSB Webcam” on this PC`));
  else if (a === 'drive') await act(() => call(`/api/use/${enc('drive:' + key)}`, { method: 'POST', json: { name: d.name } }), L(`${d.name}: collegamento come unità di rete…`, `${d.name}: connecting as network drive…`));
  else if (a === 'drive-stop') await act(() => call(`/api/use/${enc('drive:' + key)}`, { method: 'DELETE' }), L('Unità scollegata', 'Drive disconnected'));
  else if (a === 'obs') await act(() => call(`/api/use/${enc('obs:' + key)}`, { method: 'POST', json: { name: d.name } }), L(`${d.name}: webserver attivo (indirizzi nella scheda del dispositivo)`, `${d.name}: web server on (addresses on the device card)`));
  else if (a === 'obs-stop') await act(() => call(`/api/use/${enc('obs:' + key)}`, { method: 'DELETE' }), L('Webserver fermato', 'Web server stopped'));
  else if (a === 'vcam-stop') await act(() => call(`/api/use/${enc('vcam:' + key)}`, { method: 'DELETE' }), L('Webcam virtuale fermata', 'Virtual webcam stopped'));
  // Nella pagina dei dispositivi si ridisegnano solo le schede: il pulsante
  // premuto continua a muoversi.
  if ($('#devs') && S.redraw) return S.redraw();
  route();
}

// Stampa automatica: una cartella di questo PC per stampante.
async function hotDialog(d) {
  const [info, st] = await Promise.all([call('/api/hot-folders?name=' + enc(d.name)), srv(`/devices/${enc(d.key)}/settings`).catch(() => ({}))]);
  S.hot = info.folders;
  const h = hotOf(d);
  const presets = Object.keys(st.print_presets || {});
  const v = await dialog(`<h3>${L('Stampa automatica', 'Automatic printing')} · ${esc(d.name)}</h3>
    <p>${L('Le foto (JPEG, PNG, TIFF) lasciate in questa cartella si stampano da sole, in ordine. Poi passano in «Stampate»; quelle non riuscite in «Non stampate».', 'Photos (JPEG, PNG, TIFF) dropped into this folder are printed automatically, in order. They then move to “Printed”; failed ones to “Not printed”.')}</p>
    <label class="field">${L('Cartella su questo PC', 'Folder on this PC')} <input type="text" name="folder" value="${esc(h ? h.folder : info.default)}" required spellcheck="false"></label>
    <div class="fields">
      <label class="field">${L('Copie', 'Copies')} <input type="number" name="copies" min="1" max="99" value="${h ? h.copies : 1}"></label>
      <label class="field">${L('Foto sul foglio', 'Photo on the sheet')} <select name="fit">${[['', L('Come da stampante', 'Printer default')], ['fill', L('Riempi (ritaglia i bordi)', 'Fill (crops the edges)')], ['fit', L('Intera (bordi bianchi)', 'Whole (white borders)')]].map(([x, t]) => `<option value="${x}" ${((h && h.fit) || '') === x ? 'selected' : ''}>${t}</option>`).join('')}</select></label>
      ${presets.length ? `<label class="field">Preset <select name="preset"><option value="">—</option>${presets.map((p) => `<option ${h && h.preset === p ? 'selected' : ''}>${esc(p)}</option>`).join('')}</select></label>` : ''}
    </div>
    <p class="meta">${L('Funziona anche a finestra chiusa, finché LanUSB è attivo su questo PC. Se il server è spento le foto aspettano nella cartella.', 'Works with the window closed too, as long as LanUSB is running on this PC. If the server is off, photos wait in the folder.')}</p>
    <div class="dlg-actions"><button class="btn" value="" formnovalidate>${L('Annulla', 'Cancel')}</button>${h ? `<button class="btn" value="open" formnovalidate>${L('Apri la cartella', 'Open the folder')}</button><button class="btn" value="off" formnovalidate>${L('Spegni', 'Turn off')}</button>` : ''}<button class="btn p" value="ok">${h ? L('Salva', 'Save') : L('Accendi', 'Turn on')}</button></div>`);
  if (!v) return;
  const send = (json, msg) => act(() => call('/api/hot-folders', { method: 'POST', json: { key: d.key, on: true, ...json } }), msg);
  if (v === 'open') return send({ open: true });
  if (v === 'off') await send({ on: false }, L('Stampa automatica spenta', 'Automatic printing off'));
  else {
    const f = formData();
    await send({ name: d.name, folder: f.folder, copies: Math.max(1, +f.copies || 1), fit: f.fit || null, preset: f.preset || null }, L('Stampa automatica accesa', 'Automatic printing on'));
  }
  route();
}

// «Stampa con LanUSB» dal menu dei file: la foto va nella cartella di
// scambio sul server e lì si apre «Stampa immagini» di Windows, che arriva
// qui come finestra a sé (stampanti, formati e carta del driver vero).
async function pagePrint(main, id) {
  if (!(await ensureConnected())) return needServer(main);
  const head = (h) => `<div class="head"><div><h1>${L('Stampa con LanUSB', 'Print with LanUSB')}</h1>${h}</div></div>`;
  let info;
  try { info = await call(`/api/stage/${enc(id)}`, { fresh: true }); } catch (_) {
    main.innerHTML = head(`<p class="sub">${L('Foto non più disponibili: sceglile di nuovo con «Stampa con LanUSB».', 'Photos no longer available: choose them again with "Print with LanUSB".')}</p>`);
    return;
  }
  const files = info.files || [{ name: info.name, size: info.size }], total = files.reduce((n, f) => n + f.size, 0);
  const url = (i) => `/api/stage/${enc(id)}/data?n=${i}`, what = files.length === 1 ? esc(files[0].name) : L(`${files.length} foto`, `${files.length} photos`);
  const feats = await features(), many = feats.includes('print-wizard-many');
  // I server più vecchi aprono «Stampa immagini» con una foto sola.
  const canWin = many || files.length === 1, studio = async () => {
    const list = (S.devices.length ? S.devices : (S.devices = await srv('/devices'))).filter((d) => servicesOf(d).includes('print'));
    const pick = async (d) => {
      main.querySelectorAll('button').forEach((b) => (b.disabled = true));
      const out = [];
      for (let i = 0; i < files.length; i++) { const b = await (await fetch(url(i), { credentials: 'same-origin' })).blob(); out.push(new File([b], files[i].name, { type: mimeOf(files[i].name) })); }
      main.querySelectorAll('button').forEach((b) => (b.disabled = false));
      await printStudio(d, out);
    };
    main.innerHTML = head(`<p class="sub">${what} · ${size(total)} · ${list.length ? L('scegli la stampante', 'choose the printer') : L('nessuna stampante AutoShare su questo server', 'no AutoShare printer on this server')}</p>`) + thumbs() +
      `<div class="pickp">${list.map((d, i) => `<button class="btn" type="button" data-i="${i}">🖨️ <b>${esc(d.name)}</b><small>${esc(d.printer_queue || '')}</small></button>`).join('')}</div>${canWin ? `<p><button class="btn" type="button" id="pr-win">${L('Usa «Stampa immagini» di Windows', 'Use Windows "Print Pictures"')}</button></p>` : ''}`;
    main.querySelectorAll('[data-i]').forEach((b) => (b.onclick = () => pick(list[+b.dataset.i]).catch((e) => toast(e.message, true))));
    if ($('#pr-win')) $('#pr-win').onclick = () => { localStorage.removeItem('print-way'); wizard(); };
    if (list.length === 1) await pick(list[0]);
  };
  const thumbs = () => `<div class="st-files thumbs">${files.slice(0, 24).map((f, i) => `<figure class="st-ph">${/\.tiff?$/i.test(f.name) || f.size > 6e7 ? `<div class="st-raw">${esc(extOf(f.name).toUpperCase())}</div>` : `<img loading="lazy" alt="" src="${url(i)}">`}<figcaption title="${esc(f.name)}">${esc(f.name)}</figcaption></figure>`).join('')}${files.length > 24 ? `<span class="meta">+${files.length - 24}</span>` : ''}</div>`;
  let gone = false;
  async function wizard() {
    gone = false;
    main.innerHTML = head(`<p class="sub">${L(`Invio di ${what} a ${esc(S.current.name)}…`, `Sending ${what} to ${esc(S.current.name)}…`)} <span class="meta" id="pr-n"></span></p>`) + `<div class="bar big"><i id="pr-bar" style="width:0%"></i></div>${thumbs()}
      <p class="meta">${L('Si apre «Stampa immagini» del server: lì scegli stampante, formato, qualità e profilo colore del driver.', 'The server\'s "Print Pictures" opens: choose the driver\'s printer, size, quality and colour profile there.')}</p>
      <p><button class="btn" type="button" id="pr-lan">${L('Impagina qui invece (fototessere, più foto per foglio, provini)', 'Lay out here instead (ID photos, several per sheet, contact sheets)')}</button></p>`;
    $('#pr-lan').onclick = () => { gone = true; localStorage.setItem('print-way', 'lan'); studio().catch((e) => toast(e.message, true)); };
    const t0 = performance.now(), look = setInterval(async () => {
      const r = await call(`/api/stage/${enc(id)}`, { fresh: true }).catch(() => null);
      if (!r || !$('#pr-bar')) return;
      const s = (performance.now() - t0) / 1000;
      $('#pr-bar').style.width = ((r.sent / Math.max(1, total)) * 100).toFixed(1) + '%';
      $('#pr-n').textContent = r.sent ? `${size(r.sent)} / ${size(total)} · ${size(r.sent / s)}/s` : '';
    }, 300);
    try {
      const up = await call(`/api/stage/${enc(id)}/send${feats.includes('exchange-chunks') ? '?chunks=1' : ''}`, { method: 'POST' });
      if (gone) return;
      if ($('#pr-n')) { $('#pr-bar').style.width = '100%'; $('#pr-n').textContent = L('apertura della finestra di stampa…', 'opening the print window…'); }
      const r = await srv(`/print-wizard?client=${enc(S.me.name)}${up.batch ? '&batch=' + up.batch : ''}`, { method: 'POST', json: { name: up.names[0], names: up.names } });
      if (gone) return;
      // Questa stessa finestra diventa «Stampa immagini» del server.
      location.hash = `#/float/${enc(r.id)}/main?close=1`;
    } catch (e) {
      if (gone) return;
      // Server Debian o Mac: «Stampa immagini» non c'è, si impagina qui.
      if (/Windows|not implemented/i.test(e.message)) return studio();
      main.innerHTML = head(`<p class="sub">${esc(e.message)}</p>`) + `<div class="actions"><button class="btn p" type="button" id="pr-again">${L('Riprova', 'Retry')}</button><button class="btn" type="button" id="pr-lan">${L('Impagina qui', 'Lay out here')}</button></div>`;
      $('#pr-again').onclick = wizard;
      $('#pr-lan').onclick = () => studio().catch((x) => toast(x.message, true));
    } finally { clearInterval(look); }
  }
  // Un server nuovo che non è Windows non ha la finestra di Windows.
  const linux = feats.includes('exchange-chunks') && !many;
  if (!canWin || linux || localStorage.getItem('print-way') === 'lan') return studio();
  return wizard();
}
const mimeOf = (n) => ({ jpg: 'image/jpeg', jpeg: 'image/jpeg', png: 'image/png', gif: 'image/gif', bmp: 'image/bmp', webp: 'image/webp', tif: 'image/tiff', tiff: 'image/tiff' }[extOf(n)] || '');

// Impostazioni complete di un dispositivo. Stanno sul server: da un client
// si aprono e si salvano a distanza le stesse, non una copia di quel client.
async function settingsDialog(d) {
  const path = `/devices/${enc(d.key)}/settings`;
  const own = S.current && S.current.id === S.me.id;
  let st, queues = [], clients = [], vmodes = null, ainfo = null;
  // Le letture accessorie (code di stampa, modalità della webcam, ingressi
  // audio) possono metterci: dopo 4 secondi si apre senza.
  const soft = (p, empty) => Promise.race([p.catch(() => empty), new Promise((r) => setTimeout(() => r(empty), 4000))]);
  toast(L('Apro le impostazioni…', 'Opening settings…'));
  try {
    [st, queues, clients, vmodes, ainfo] = await Promise.all([srv(path), d.kind === 'printer' ? soft(srv('/print-queues'), []) : [], own ? soft(loc('/clients'), []) : soft(srv('/clients/names').then((v) => v.map((name) => ({ name, status: 'approved' }))), []), d.kind === 'webcam' ? soft(srv(`/devices/${enc(d.key)}/video/modes`), null) : null, hasAudio(d) ? soft(srv(`/devices/${enc(d.key)}/audio/info`), null) : null]);
  } catch (e) { return toast(e.message, true); }
  queues = Array.isArray(queues) ? queues : [];
  clients = Array.isArray(clients) ? clients : [];
  clients = clients.filter((c) => c.status === 'approved');
  const p = st.policy;
  const sel = selectHtml;
  const kinds = [['', L('Riconosciuto', 'Detected') + ` (${KIND[d.kind] || d.kind})`], ...Object.entries(KIND)];
  const PRIO = [['low', L('Bassa', 'Low')], ['normal', L('Normale', 'Normal')], ['high', L('Alta', 'High')]];
  const progs = [...(st.programs || [])];
  const hidden = [...(st.hidden_programs || [])];
  const appRow = (a = {}) => `<div class="ra-row">
      ${setRow(L('Nome', 'Name'), `<input name="ra-name" value="${esc(a.name || '')}" placeholder="Epson Scan">`)}
      ${setRow(L('Programma', 'Program'), `<input name="ra-exe" ${own ? '' : 'readonly'} value="${esc(a.exe || '')}" placeholder="C:\\Program Files\\…\\app.exe">`)}
      ${setRow(L('Argomenti', 'Arguments'), `<input name="ra-args" ${own ? '' : 'readonly'} value="${esc((a.args || []).join(' '))}">`)}
      ${setRow(L('Finestra', 'Window'), sel('ra-mode', [['mirror', L('Specchio', 'Mirror')], ['hidden', L('Nascosto', 'Hidden')]], a.mode || 'mirror'), '', 'rmode')}
      ${setRow(L('Mouse e tastiera', 'Mouse and keyboard'), sel('ra-input', [['auto', L('Automatico', 'Automatic')], ['messages', L('Messaggi alla finestra', 'Window messages')], ['real_input', L('Input vero', 'Real input')]], a.input || 'auto'), '', 'rinput')}
      ${setRow(L('Solo per i client', 'Only for clients'), `<input name="ra-allowed" value="${esc((a.allowed_clients || []).join(', '))}" placeholder="${L('tutti', 'everyone')}">`, '', 'rallow')}
      ${setRow(L('Opzioni', 'Options'), `<label class="check"><input type="checkbox" name="ra-attach" ${a.attach_if_running !== false ? 'checked' : ''}> ${L('Se è già aperto usa quello', 'If already open, use that one')}</label><label class="check"><input type="checkbox" name="ra-desktop" ${a.desktop_shortcut !== false ? 'checked' : ''}> ${L('Icona sul desktop', 'Desktop icon')}</label>`, '', 'ropts')}
      <div class="actions"><button class="btn danger" type="button" data-ra-del>${L('Togli programma remoto', 'Remove remote program')}</button></div>
    </div>`;
  // Le cose di tutti i giorni in vista; quelle da toccare solo se qualcosa
  // non va stanno in «Avanzate».
  const special = [], more = [];
  if (d.kind === 'webcam') {
    special.push(`<section class="set"><h4>${L('Video', 'Video')}</h4>${videoSettingsFields(st, vmodes)}</section>`);
    more.push(setRow(L('Videocamera', 'Camera'), `<input name="camera_id" value="${esc(st.camera_id || '')}" placeholder="${L('riconosciuta da sola', 'detected automatically')}">`, '', 'camera'), videoCodecField(st) + (vmodes ? `<p class="meta">${esc(videoEncodersText(vmodes))}</p>` : ''));
  }
  if (hasAudio(d)) more.push(setRow(L('Ingresso audio', 'Audio input'), `<input name="audio_id" list="audio-inputs" value="${esc(st.audio_id || '')}" placeholder="${L('scelto da solo', 'picked automatically')}"><datalist id="audio-inputs">${((ainfo && ainfo.inputs) || []).map((n) => `<option value="${esc(n.startsWith('plughw:') ? n.split(' ')[0] : n)}">${esc(n)}</option>`).join('')}</datalist>`, ainfo && ainfo.pro_interface ? L('scheda professionale: per registrare con ASIO usala in USB fisico', 'professional interface: to record with ASIO use it as physical USB') : '', 'audioin'));
  if (d.kind === 'printer') special.push(`<section class="set"><h4>${L('Stampa a distanza', 'Remote printing')}</h4>${setRow(L('Stampante sul server', 'Printer on the server'), sel('printer_queue', [['', '—'], ...queues.map((q) => [q, q])], st.printer_queue || ''), '', 'pqueue')}</section>`);
  if (d.kind === 'scanner' || (d.functions || []).includes('scan')) {
    special.push(`<section class="set"><h4>${L('Scansione', 'Scanning')}</h4>${setSw(L('Visibile come scanner di rete', 'Visible as a network scanner'), 'escl', st.escl, 'escl')}</section>`);
    more.push(setRow(L('Scanner', 'Scanner'), `<input name="scanner_id" value="${esc(st.scanner_id || '')}" placeholder="${L('riconosciuto da solo', 'detected automatically')}">`, '', 'scanner'));
  }
  if (d.kind === 'storage') special.push(`<section class="set"><h4>${L('File', 'Files')}</h4>${setSw(L('Solo lettura', 'Read only'), 'read_only', st.read_only, 'ro')}</section>`);
  const feats2 = await features(), hrs = st.hours || { from: 540, to: 1080, days: 31 };
  const nApps = progs.length + (st.remote_apps || []).length + (st.busy_processes || []).length;
  const v = await dialog(`<h3>${esc(d.name)}</h3>
    ${own ? '' : `<p class="meta">${L(`Impostazioni su <b>${esc(S.current.name)}</b>: valgono per tutti i client.`, `Settings on <b>${esc(S.current.name)}</b>: they apply to every client.`)}</p>`}
    <section class="set"><h4>${L('Generale', 'General')}</h4>
      ${setRow(L('Nome', 'Name'), `<input name="display_name" value="${esc(st.display_name || '')}" placeholder="${esc(d.name)}">`, '', 'name')}
      ${feats2.includes('groups') ? setRow(L('Gruppo', 'Group'), `<input name="group" maxlength="40" list="dv-groups" value="${esc(st.group || '')}" placeholder="${L('es. Sala 1, Laboratorio', 'e.g. Room 1, Workshop')}"><datalist id="dv-groups">${[...new Set(S.devices.map((x) => x.group).filter(Boolean))].map((g) => `<option value="${esc(g)}">`).join('')}</datalist>`)
        + setRow(L('Nota per tutti', 'Note for everyone'), `<input name="note" maxlength="140" value="${esc(st.note || '')}" placeholder="${L('es. carta 15 × 20 caricata', 'e.g. 6 × 8 in paper loaded')}">`) : ''}
      ${setRow(L('Condivisione', 'Sharing'), sel('mode', SHARE_OPTS(), st.mode === 'disabled' ? 'disabled' : 'auto_share'), '', 'share')}
      ${setSw(L('Si può prendere in USB fisico', 'Can be taken as physical USB'), 'borrow', p.allow_exclusive_borrow, 'borrow')}
      ${feats2.includes('groups') ? setSw(L('Solo in certi orari', 'Only at certain times'), 'timed', !!st.hours, '', L('Fuori orario le richieste nuove vengono rifiutate; chi lo sta usando finisce.', 'Outside these times new requests are refused; whoever is using it can finish.'))
        + `<div class="set-hours" ${st.hours ? '' : 'hidden'}><input type="time" name="hfrom" aria-label="${L('Dalle', 'From')}" value="${hm(hrs.from)}"> – <input type="time" name="hto" aria-label="${L('Alle', 'To')}" value="${hm(hrs.to)}"><div class="days">${DAYS().map((n, i) => `<label><input type="checkbox" data-hday="${i}" ${hrs.days & (1 << i) ? 'checked' : ''}><span>${n}</span></label>`).join('')}</div></div>` : ''}
    </section>
    ${d.special === 'license_key' ? `<div class="notice">${L('Chiave di licenza: un PC alla volta, solo in USB fisico. Chi la usa ha almeno 5 minuti per salvare prima che passi a un altro. Quelle di rete (es. Sentinel HL Net) i programmi le trovano da soli.', 'License key: one PC at a time, physical USB only. Whoever uses it has at least 5 minutes to save before it moves on. Network keys (e.g. Sentinel HL Net) are found by the programs themselves.')}</div>` : ''}
    ${special.join('')}
    ${clients.length ? `<section class="set"><h4>${L('Chi può usarlo', 'Who can use it')}${tip('clients')}</h4>
      ${clients.map((c) => setRow(`<label class="check"><input type="checkbox" name="allow" value="${esc(c.name)}" ${(st.allowed_clients || []).includes(c.name) ? 'checked' : ''}> ${esc(c.name)}</label>`, sel('prio:' + c.name, PRIO.map(([v2, l]) => [v2, L('Priorità ', 'Priority ') + l.toLowerCase()]), (st.client_priorities || {})[c.name] || 'normal'))).join('')}</section>` : ''}
    <details class="set"><summary><h4>${L('Programmi', 'Programs')}${nApps ? ` (${nApps})` : ''}</h4></summary>
      <h5>${L('Programmi che lo usano', 'Programs that use it')}${tip('progs')}</h5>
      <div id="pg-list"><p class="meta">${L('Lettura…', 'Reading…')}</p></div>
      <div class="pg-add"><input id="pg-name" placeholder="${L('Nome (es. Epson Scan 2)', 'Name (e.g. Epson Scan 2)')}"><input id="pg-exe" placeholder="${L('Programma: percorso o processo', 'Program: path or process')}"><button class="btn" type="button" id="pg-add">${L('Aggiungi', 'Add')}</button></div>
      <div class="actions"><button class="btn" type="button" id="pg-rescan">${L('Cerca di nuovo', 'Search again')}</button><span class="meta" id="pg-status"></span></div>
      <h5>${L('Programmi remoti', 'Remote programs')}${tip('rapps')}</h5>
      <div id="ra-list">${(st.remote_apps || []).map(appRow).join('')}</div>
      ${own ? `<div class="actions"><button class="btn" type="button" id="ra-add">${L('Aggiungi programma remoto', 'Add remote program')}</button></div>` : `<p class="meta">${L('Per sicurezza quelli nuovi si aggiungono solo dal PC server.', 'For safety, new ones can only be added on the server PC.')}</p>`}
    </details>
    <details class="set"><summary><h4>${L('Avanzate', 'Advanced')}</h4></summary>
      ${setRow(L('Tipo', 'Type'), sel('kind', kinds, st.kind_override || ''), '', 'kind')}
      ${setRow(L('Uso', 'Usage'), sel('usage', USAGE_OPTS(), st.usage || ''), d.special && SPECIAL[d.special] ? L('riconosciuto: ', 'detected: ') + SPECIAL[d.special] : '', 'usage')}
      ${more.join('')}
      <h5>${L('Quando passa a un altro', 'When it moves to someone else')}</h5>
      ${setRow(L('Tempo per finire', 'Time to finish'), durationHtml('request_grace', p.request_grace), '', 'grace')}
      ${setRow(L('Fermo, con qualcuno in coda', 'Idle, someone queued'), durationHtml('idle_handoff_with_queue', p.idle_handoff_with_queue), '', 'idleq')}
      ${setRow(L('Fermo, senza nessuno in coda', 'Idle, nobody queued'), durationHtml('idle_release_alone', p.idle_release_alone), L('0 = mai', '0 = never'), 'idlea')}
      ${setRow(L('Lavoro in corso: aspetta al massimo', 'Job in progress: wait at most'), durationHtml('busy_max_wait', p.busy_max_wait), '', 'busy')}
      <div class="actions"><button class="btn" type="button" id="pol-def">${L('Ripristina i tempi di serie', 'Restore the default times')}</button></div>
      ${setRow(L('Altri programmi da controllare', 'Other programs to watch'), `<textarea name="busy" rows="2" placeholder="${L('uno per riga', 'one per line')}">${esc((st.busy_processes || []).join('\n'))}</textarea>`, '', 'procs')}
    </details>
    <details class="set"><summary><h4>${L('Immagine', 'Image')}</h4></summary>
      <div class="img-row">
        <div id="img-prev">${d.image ? `<img class="dev-photo" src="${imageUrl(d)}" alt="">` : `${M3.html(d, 'big')}`}</div>
        <label class="btn">${L('Scegli foto…', 'Choose photo…')}<input type="file" id="img-file" accept="image/png,image/jpeg,image/webp,image/gif,.ico" hidden></label>
        ${d.image && d.image.startsWith('custom') ? `<button class="btn" type="button" id="img-del">${L('Togli foto scelta', 'Remove chosen photo')}</button>` : ''}
      </div>
    </details>
    <div class="dlg-actions"><button class="btn" value="" formnovalidate>${L('Annulla', 'Cancel')}</button><button class="btn p" value="ok">${L('Salva', 'Save')}</button></div>`, {
    cls: 'settings',
    onOpen: (dlg) => {
      const bindDel = () => dlg.querySelectorAll('[data-ra-del]').forEach((b) => (b.onclick = () => b.closest('.ra-row').remove()));
      if ($('#ra-add')) $('#ra-add').onclick = () => { $('#ra-list').insertAdjacentHTML('beforeend', appRow()); bindDel(); };
      bindDel();
      programsSection(d, progs, hidden);
      const timed = $('#dlg-form').elements.timed; if (timed) timed.onchange = () => { dlg.querySelector('.set-hours').hidden = !timed.checked; };
      $('#pol-def').onclick = () => {
        // Gli stessi di HandoffPolicy::for_kind.
        const k = $('#dlg-form').elements.kind.value || d.kind;
        const v = { request_grace: 60, idle_handoff_with_queue: k === 'webcam' ? 20 : 30, idle_release_alone: k === 'printer' ? 0 : k === 'webcam' ? 300 : ['scanner', 'still_camera'].includes(k) ? 900 : 1800, busy_max_wait: 1800 };
        for (const [n, s] of Object.entries(v)) { const u = s && s % 60 === 0 ? 60 : 1; $('#dlg-form').elements[n].value = s / u; $('#dlg-form').elements[n + '_unit'].value = u; }
        $('#dlg-form').elements.usage.value = '';
        toast(L('Tempi di serie: premi Salva per usarli', 'Default times: press Save to use them'));
      };
      const imgPath = `/devices/${enc(d.key)}/image`;
      $('#img-file').onchange = async (e) => {
        const file = e.target.files[0];
        if (!file) return;
        try {
          const r = await srv(imgPath, { method: 'PUT', body: file, headers: { 'content-type': file.type || 'application/octet-stream' } });
          $('#img-prev').innerHTML = `<img class="dev-photo" src="/api/p/s${imgPath}?v=${enc(r.image)}" alt="">`;
          toast(L('Immagine salvata', 'Image saved'));
        } catch (err) { toast(err.message, true); }
      };
      if ($('#img-del')) $('#img-del').onclick = async () => {
        try {
          await srv(imgPath, { method: 'DELETE' });
          $('#img-prev').innerHTML = `<span class="meta">${L('Foto tolta: al prossimo aggiornamento si vede l’immagine del produttore, se c’è.', 'Photo removed: at the next refresh the manufacturer image is shown, if any.')}</span>`;
          $('#img-del').remove();
        } catch (err) { toast(err.message, true); }
      };
    },
  });
  if (v !== 'ok') return;
  const f = $('#dlg-form');
  const val = (n) => (f.elements[n] ? f.elements[n].value.trim() : '');
  const secs = (n) => Math.max(0, Math.round((+val(n) || 0) * (+val(n + '_unit') || 1)));
  st.display_name = val('display_name') || null;
  st.kind_override = val('kind') || null;
  if (f.elements.group) {
    st.group = val('group') || null; st.note = val('note') || null;
    const mins = (t) => { const [a, b] = t.split(':'); return +a * 60 + +b; }, days = [...f.querySelectorAll('[data-hday]:checked')].reduce((n, x) => n | (1 << +x.dataset.hday), 0);
    if (!f.elements.timed.checked) st.hours = null;
    else if (!val('hfrom') || !val('hto') || !days || val('hfrom') === val('hto')) toast(L('Orari non cambiati: scegli inizio, fine e almeno un giorno.', 'Times not changed: choose start, end and at least one day.'), true);
    else st.hours = { from: mins(val('hfrom')), to: mins(val('hto')), days };
  }
  st.mode = val('mode');
  st.usage = val('usage') || null;
  if (f.elements.printer_queue) st.printer_queue = val('printer_queue') || null;
  if (f.elements.scanner_id) st.scanner_id = val('scanner_id') || null;
  if (f.elements.camera_id) st.camera_id = val('camera_id') || null;
  if (f.elements.audio_id) st.audio_id = val('audio_id') || null;
  if (f.elements.video_mode) st.video_mode = val('video_mode') || null;
  if (f.elements.video_codec) st.video_codec = val('video_codec') || null;
  if (f.elements.read_only) st.read_only = f.elements.read_only.checked;
  if (f.elements.escl) st.escl = f.elements.escl.checked;
  st.busy_processes = val('busy').split('\n').map((x) => x.trim()).filter(Boolean);
  st.programs = progs;
  st.hidden_programs = hidden;
  p.request_grace = secs('request_grace');
  p.idle_handoff_with_queue = secs('idle_handoff_with_queue');
  p.idle_release_alone = secs('idle_release_alone') || null;
  p.busy_max_wait = secs('busy_max_wait');
  p.allow_exclusive_borrow = f.elements.borrow.checked;
  if (clients.length) {
    st.allowed_clients = [...f.querySelectorAll('input[name=allow]:checked')].map((c) => c.value);
    st.client_priorities = {};
    clients.forEach((c) => { const pr = f.elements['prio:' + c.name].value; if (pr !== 'normal') st.client_priorities[c.name] = pr; });
  }
  const old = st.remote_apps || [];
  st.remote_apps = [...f.querySelectorAll('.ra-row')].map((r, i) => {
    const q = (n) => r.querySelector(`[name=${n}]`);
    const base = old[i] && old[i].exe === q('ra-exe').value.trim() ? old[i] : {};
    return { ...base, name: q('ra-name').value.trim(), exe: q('ra-exe').value.trim(), args: base.args && base.args.join(' ') === q('ra-args').value ? base.args : q('ra-args').value.trim() ? q('ra-args').value.trim().split(/\s+/) : [], mode: q('ra-mode').value, input: q('ra-input').value,
      attach_if_running: q('ra-attach').checked, desktop_shortcut: q('ra-desktop').checked, allowed_clients: q('ra-allowed').value.split(',').map((x) => x.trim()).filter(Boolean) };
  }).filter((a) => a.exe);
  for (const a of st.remote_apps) if (!a.name) a.name = a.exe.split(/[\\/]/).pop().replace(/\.exe$/i, '');
  await act(() => srv(path, { method: 'PUT', json: st }), own ? L('Impostazioni salvate', 'Settings saved') : L(`Impostazioni salvate su ${S.current.name}`, `Settings saved on ${S.current.name}`));
  route();
}

// Programmi del dispositivo nelle impostazioni: quelli trovati dalla
// ricerca (che gira dietro sul server), quelli aggiunti a mano e quelli tolti.
// Le modifiche valgono con «Salva».
function programsSection(d, progs, hidden) {
  let found = [];
  const time = (iso) => (iso ? new Date(iso).toLocaleString(LOC, { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' }) : '—');
  const draw = () => {
    const box = $('#pg-list');
    if (!box) return;
    const auto = found.filter((a) => a.installed && !String(a.id).startsWith('manual:') && !hidden.includes(a.id));
    const rows = [
      ...auto.map((a) => `<tr><td><b>${esc(a.name)}</b>${a.version ? ` <span class="meta">${esc(a.version)}</span>` : ''}<div class="meta">${L('trovato', 'found')} · ${esc((a.processes || []).join(', '))}</div></td><td class="fix-cell"><button class="btn danger" type="button" data-pg-hide="${esc(a.id)}">${L('Togli', 'Remove')}</button></td></tr>`),
      ...progs.map((p, i) => `<tr><td><b>${esc(p.name)}</b><div class="meta">${L('aggiunto a mano', 'added by hand')} · ${esc(p.exe)}</div></td><td class="fix-cell"><button class="btn danger" type="button" data-pg-del="${i}">${L('Togli', 'Remove')}</button></td></tr>`),
      ...hidden.map((id) => `<tr><td><span class="meta">${esc(id)} · ${L('tolto', 'removed')}</span></td><td class="fix-cell"><button class="btn" type="button" data-pg-show="${esc(id)}">${L('Rimetti', 'Put back')}</button></td></tr>`),
    ];
    box.innerHTML = rows.length ? `<table><tbody>${rows.join('')}</tbody></table>` : `<p class="meta">${L('Nessun programma noto per questo dispositivo.', 'No known program for this device.')}</p>`;
    box.querySelectorAll('[data-pg-hide]').forEach((b) => (b.onclick = () => { hidden.push(b.dataset.pgHide); draw(); }));
    box.querySelectorAll('[data-pg-show]').forEach((b) => (b.onclick = () => { hidden.splice(hidden.indexOf(b.dataset.pgShow), 1); draw(); }));
    box.querySelectorAll('[data-pg-del]').forEach((b) => (b.onclick = () => { progs.splice(+b.dataset.pgDel, 1); draw(); }));
  };
  const status = async () => {
    let s;
    try { s = await srv('/programs', { fresh: true }); } catch (_) { return false; }
    const el = $('#pg-status');
    if (!el) return false;
    if (s.available === false) el.textContent = L('Ricerca non disponibile su questo server.', 'Search not available on this server.');
    else el.textContent = s.searching ? L('Ricerca dei programmi in corso…', 'Searching programs…') : L(`Ultima ricerca: ${time(s.searched_at)}`, `Last search: ${time(s.searched_at)}`);
    $('#pg-rescan').disabled = !!s.searching;
    return !!s.searching;
  };
  const load = async () => {
    try { found = (await srv(`/devices/${enc(d.key)}/profile`, { fresh: true })).apps || []; } catch (_) { found = []; }
    draw();
  };
  const follow = async () => {
    // Si segue la ricerca finché finisce, poi si rilegge l'elenco.
    while ($('#pg-status') && (await status())) await new Promise((r) => setTimeout(r, 2000));
    await load();
  };
  $('#pg-add').onclick = () => {
    const exe = $('#pg-exe').value.trim();
    if (!exe) return toast(L('Scrivi il percorso del programma o il nome del processo', 'Type the program path or the process name'), true);
    const name = $('#pg-name').value.trim() || exe.split(/[\\/]/).pop().replace(/\.exe$/i, '');
    progs.push({ name, exe });
    $('#pg-name').value = '';
    $('#pg-exe').value = '';
    draw();
  };
  $('#pg-rescan').onclick = async () => {
    $('#pg-rescan').disabled = true;
    try { await srv('/programs/rescan', { method: 'POST' }); } catch (e) { toast(e.message, true); }
    follow();
  };
  load();
  follow();
}

// Fotocamera in AutoShare: le foto della scheda, lo scatto e l'anteprima
// passano dal server con gphoto2.
async function cameraDialog(d) {
  const base = `/api/p/s/devices/${enc(d.key)}/camera`;
  const q = `client=${enc(S.me.name)}`;
  let shot = null;
  const show = (blob, name) => {
    if (shot) URL.revokeObjectURL(shot);
    shot = URL.createObjectURL(blob);
    const img = $('#camimg');
    if (!img) return;
    img.hidden = false;
    img.src = shot;
    const a = $('#cam-save');
    a.hidden = !name;
    a.href = shot;
    if (name) a.download = name;
  };
  const msg = (t) => { if ($('#cam-msg')) $('#cam-msg').textContent = t; };
  // Visione dal vivo: chiudendola il server libera subito la fotocamera.
  let live = false;
  const stopLive = async () => {
    if (!live) return;
    live = false;
    const img = $('#camimg');
    if (img) { img.onerror = null; img.src = 'about:blank'; img.hidden = true; }
    if ($('#cam-live')) $('#cam-live').textContent = L('Dal vivo', 'Live');
    await new Promise((r) => setTimeout(r, 400));
  };
  const fail = async (r) => { const j = await r.json().catch(() => null); return (j && j.error) || `HTTP ${r.status}`; };
  async function list() {
    await stopLive();
    msg(L('Lettura della scheda…', 'Reading the card…'));
    let info;
    try { info = await (await fetch(`${base}?${q}`, { cache: 'no-store' })).json(); } catch (e) { return msg(L('Server non raggiungibile: ', 'Server not reachable: ') + e.message); }
    if (!$('#cam-files')) return;
    if (info.error && !info.files) return msg(info.error);
    const files = (info.files || []).slice(0, 500);
    $('#cam-model').textContent = info.model || '';
    msg(info.error ? info.error : files.length ? L(`${info.files.length} file sulla scheda (i più recenti prima)`, `${info.files.length} files on the card (newest first)`) : L('Nessuna foto sulla scheda', 'No photos on the card'));
    $('#cam-files').innerHTML = files.map((f) => `<tr><td>${esc(f.name)}</td><td class="meta">${size(f.size)}</td><td class="meta">${f.mtime ? new Date(f.mtime * 1000).toLocaleString(LOC) : ''}</td><td><a class="btn" href="${base}/file?${q}&path=${enc(f.path)}" download="${esc(f.name)}">${L('Scarica', 'Download')}</a></td></tr>`).join('');
  }
  // Impostazioni di scatto: menu con i valori che dà la fotocamera; ogni
  // cambio va subito alla fotocamera e torna lo stato nuovo.
  function drawSettings(list) {
    const box = $('#cam-set');
    if (!box) return;
    box.hidden = false;
    if (!list.length) { box.innerHTML = `<p class="meta">${L('Questa fotocamera non offre impostazioni di scatto da computer.', 'This camera offers no shooting settings from the computer.')}</p>`; return; }
    box.innerHTML = list.map((st) => `<label>${esc(camLabel(st))}${st.readonly || !st.choices.length
      ? `<span class="meta">${esc(camValue(st.value))}</span>`
      : `<select data-name="${esc(st.name)}">${st.choices.map((c) => `<option value="${esc(c)}"${c === st.value ? ' selected' : ''}>${esc(camValue(c))}</option>`).join('')}</select>`}</label>`).join('');
    box.querySelectorAll('select').forEach((sel) => {
      sel.onchange = async () => {
        await stopLive();
        box.querySelectorAll('select').forEach((x) => { x.disabled = true; });
        msg(L('Invio alla fotocamera…', 'Sending to the camera…'));
        const r = await fetch(`${base}/settings?${q}`, { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ [sel.dataset.name]: sel.value }) }).catch((e) => ({ ok: false, json: async () => ({ error: e.message }) }));
        if (!r.ok) { msg(await fail(r)); return settings(); }
        drawSettings(await r.json());
        msg(L('Impostazione cambiata', 'Setting changed'));
      };
    });
  }
  async function settings() {
    await stopLive();
    msg(L('Lettura delle impostazioni…', 'Reading the settings…'));
    const r = await fetch(`${base}/settings?${q}`, { cache: 'no-store' }).catch((e) => ({ ok: false, json: async () => ({ error: e.message }) }));
    if (!r.ok) return msg(await fail(r));
    drawSettings(await r.json());
    msg('');
  }
  await dialog(`<h3>${esc(d.name)} <span class="meta" id="cam-model"></span></h3>
    <img class="cam" id="camimg" hidden alt="${L('Foto o anteprima', 'Photo or preview')}">
    <p class="meta" id="cam-msg"></p>
    <div class="dlg-actions" style="justify-content:flex-start">
      <button class="btn p" type="button" id="cam-shot">${L('Scatta', 'Shoot')}</button>
      <button class="btn" type="button" id="cam-live" title="${L('Il mirino in diretta, visibile da tutte le postazioni (sulle reflex alza lo specchio)', 'The viewfinder live, visible from every workstation (on DSLRs it raises the mirror)')}">${L('Dal vivo', 'Live')}</button>
      <button class="btn" type="button" id="cam-prev" title="${L('Un fotogramma dal vivo (sulle reflex alza lo specchio)', 'One live frame (on DSLRs it raises the mirror)')}">${L('Anteprima', 'Preview')}</button>
      <a class="btn" id="cam-save" hidden>${L('Salva la foto', 'Save the photo')}</a>
      <button class="btn" type="button" id="cam-list">${L('Aggiorna elenco', 'Refresh list')}</button>
      <button class="btn" type="button" id="cam-settings" title="${L('ISO, tempo, diaframma, bilanciamento del bianco, qualità', 'ISO, shutter speed, aperture, white balance, quality')}">${L('Impostazioni', 'Settings')}</button>
    </div>
    <div class="cam-set" id="cam-set" hidden></div>
    <div class="tablewrap" style="max-height:40vh;overflow:auto"><table><tbody id="cam-files"></tbody></table></div>
    <div class="dlg-actions"><button class="btn" value="">${L('Chiudi', 'Close')}</button></div>`, {
    wide: true,
    onOpen: () => {
      $('#cam-list').onclick = list;
      $('#cam-settings').onclick = settings;
      $('#cam-live').onclick = async () => {
        if (live) { await stopLive(); return msg(''); }
        live = true;
        $('#cam-live').textContent = L('Ferma dal vivo', 'Stop live');
        $('#cam-save').hidden = true;
        const img = $('#camimg');
        img.hidden = false;
        msg(L('Collegamento al mirino…', 'Connecting to the viewfinder…'));
        img.onload = () => live && msg(L('Dal vivo dalla fotocamera', 'Live from the camera'));
        img.onerror = async () => {
          if (!live) return;
          await stopLive();
          const r = await fetch(`${base}/live?once=1&${q}`, { cache: 'no-store' }).catch((e) => ({ ok: false, json: async () => ({ error: e.message }) }));
          msg(L('Dal vivo non disponibile: ', 'Live view not available: ') + (r.ok ? L('riprova', 'try again') : await fail(r)));
        };
        img.src = `${base}/live?${q}`;
      };
      $('#cam-prev').onclick = async () => {
        await stopLive();
        msg(L('Anteprima…', 'Preview…'));
        const r = await fetch(`${base}/preview?${q}`, { cache: 'no-store' }).catch((e) => ({ ok: false, json: async () => ({ error: e.message }) }));
        if (!r.ok) return msg(await fail(r));
        show(await r.blob(), '');
        msg(L('Anteprima dal vivo', 'Live preview'));
      };
      $('#cam-shot').onclick = async (ev) => {
        ev.target.disabled = true;
        await stopLive();
        msg(L('Scatto in corso…', 'Shooting…'));
        const r = await fetch(`${base}/capture?${q}`, { method: 'POST' }).catch((e) => ({ ok: false, json: async () => ({ error: e.message }) }));
        if ($('#cam-shot')) $('#cam-shot').disabled = false;
        if (!r.ok) return msg(await fail(r));
        const cd = r.headers.get('content-disposition') || '';
        const name = (cd.match(/filename="([^"]+)"/) || [])[1] || 'foto.jpg';
        show(await r.blob(), name);
        msg(L(`Scattata: ${name}`, `Taken: ${name}`));
        list();
      };
      list();
    },
  });
  // Chiudendo si smette di guardare: la fotocamera torna libera.
  const img = $('#camimg');
  if (img) { img.onerror = null; img.src = 'about:blank'; }
  if (shot) URL.revokeObjectURL(shot);
}

// Impostazioni video della webcam: modalità di cattura (fino a 6K e 120
// fps) e codec verso le postazioni.
// Riga delle impostazioni: etichetta (con spiegazione) a sinistra, campo a destra.
function setRow(label, ctl, hint = '', i = '') {
  // Il campo prende il nome della riga (lettori di schermo).
  if (!/aria-label|<label/.test(ctl)) ctl = ctl.replace(/<(select|input|textarea)(?=[\s>])/, (t) => `${t} aria-label="${String(label).replace(/<[^>]*>/g, '').replace(/"/g, '&quot;').trim()}"`);
  return `<div class="set-row"><div class="set-lbl"><span>${label}${i ? tip(i) : ''}</span>${hint ? `<small>${hint}</small>` : ''}</div><div class="set-ctl">${ctl}</div></div>`;
}

// Interruttore grande per la funzione principale di una pagina.
function bigToggle(id, on, title, state, hint = '', disabled = false) {
  return `<label class="bigtoggle${on ? ' on' : ''}${disabled ? ' off' : ''}"><span class="bt-text"><b>${title}</b><span>${state}</span>${hint ? `<small>${hint}</small>` : ''}</span>
    <input type="checkbox" id="${id}" ${on ? 'checked' : ''} ${disabled ? 'disabled' : ''}><span class="switch" aria-hidden="true"></span></label>`;
}

// Durata in secondi mostrata nell'unità più comoda (s, min, h).
function durationHtml(name, secs) {
  const v = Math.max(0, Math.round(secs || 0));
  const unit = v && v % 3600 === 0 ? 3600 : v && v % 60 === 0 ? 60 : 1;
  const units = [[1, L('secondi', 'seconds')], [60, L('minuti', 'minutes')], [3600, L('ore', 'hours')]];
  return `<div class="dur"><input type="number" min="0" step="1" name="${esc(name)}" value="${v / unit}"><select name="${esc(name)}_unit">${units.map(([u, l]) => `<option value="${u}" ${u === unit ? 'selected' : ''}>${l}</option>`).join('')}</select></div>`;
}

// Tendina per i moduli delle finestre: [valore, testo].
function selectHtml(name, list, cur) {
  return `<select name="${esc(name)}">${list.map(([v, l]) => `<option value="${esc(v)}" ${v === cur ? 'selected' : ''}>${esc(l)}</option>`).join('')}</select>`;
}

function videoSettingsFields(st, vm) {
  const sel = selectHtml;
  const modes = (vm && vm.modes) || [];
  const label = (m) => `${m.width}×${m.height}${m.fps ? ' · ' + Math.round(m.fps) + ' fps' : ''}${m.codec === 'raw' ? L(' (non compresso)', ' (uncompressed)') : ''}`;
  const value = (m) => `${m.width}x${m.height}${m.fps ? '@' + Math.round(m.fps) : ''}`;
  const opts = [['', L('Automatica', 'Automatic')], ['max_fps', L('Più immagini al secondo', 'Most frames per second')]];
  const seen = new Set();
  for (const m of modes) { const v = value(m); if (!seen.has(v)) { seen.add(v); opts.push([v, label(m)]); } }
  if (st.video_mode && !opts.some((o) => o[0] === st.video_mode)) opts.push([st.video_mode, st.video_mode]);
  return setRow(L('Qualità', 'Quality'), sel('video_mode', opts, st.video_mode || ''), '', 'vmode');
}

function videoCodecField(st) {
  const codecs = [['', L('Automatico', 'Automatic')], ['mjpeg', 'MJPEG'], ['h264', 'H.264'], ['hevc', 'H.265'], ['av1', 'AV1']];
  return setRow(L('Compressione del video', 'Video compression'), selectHtml('video_codec', codecs, st.video_codec || ''), '', 'codec');
}

function videoEncodersText(vm) {
  if (!vm) return '';
  if (!vm.ffmpeg) return L('ffmpeg manca sul server: niente video.', 'ffmpeg is missing on the server: no video.');
  const hw = (vm.encoders || []).filter((e) => e.hw);
  const names = { av1: 'AV1', hevc: 'H.265', h264: 'H.264' };
  const t = hw.length ? hw.map((e) => `${names[e.codec] || e.codec} (${e.name})`).join(', ') : L('nessuno: il video viaggia in MJPEG', 'none: the video travels as MJPEG');
  return L('Codifica nel chip video del server: ', 'Encoding in the server video chip: ') + t + L('. La trasmissione si adatta da sola a rete e PC per restare sopra i 24 fps.', '. The stream adapts by itself to network and PCs to stay above 24 fps.');
}

// Scarica un indirizzo come file (finisce nella cartella Download).
function downloadUrl(url, name) {
  const a = document.createElement('a');
  a.href = url; a.download = name || ''; a.style.display = 'none';
  document.body.appendChild(a); a.click(); setTimeout(() => a.remove(), 1000);
}

// Registrazione su questo PC di quello che si vede (acquisizione indiretta
// del flusso): MediaRecorder sul disegno del lettore. Se il browser lo
// permette si sceglie subito il file e si scrive man mano sul disco.
async function localRecorder(canvas, baseName) {
  const types = ['video/mp4;codecs=avc1.640033', 'video/mp4', 'video/webm;codecs=vp9', 'video/webm;codecs=vp8', 'video/webm'];
  const type = types.find((t) => window.MediaRecorder && MediaRecorder.isTypeSupported(t));
  if (!type || !canvas.captureStream) throw new Error(L('questo PC non sa registrare il video dalla finestra', 'this PC cannot record video from the window'));
  const ext = type.startsWith('video/mp4') ? 'mp4' : 'webm';
  const name = `${baseName}.${ext}`;
  let writable = null;
  if (window.showSaveFilePicker) {
    try {
      const h = await window.showSaveFilePicker({ suggestedName: name, types: [{ description: 'Video', accept: { [type.split(';')[0]]: ['.' + ext] } }] });
      writable = await h.createWritable();
    } catch (e) {
      if (e && e.name === 'AbortError') return null; // annullato
      writable = null;
    }
  }
  const stream = canvas.captureStream(30);
  const px = Math.max(640 * 360, canvas.width * canvas.height);
  const rec = new MediaRecorder(stream, { mimeType: type, videoBitsPerSecond: Math.round(Math.min(40e6, Math.max(4e6, px * 30 * 0.2))) });
  const chunks = []; let bytes = 0; let chain = Promise.resolve();
  rec.ondataavailable = (e) => {
    if (!e.data || !e.data.size) return;
    bytes += e.data.size;
    if (writable) { const blob = e.data; chain = chain.then(() => writable.write(blob)); } else chunks.push(e.data);
  };
  const started = Date.now();
  rec.start(1000);
  return {
    name, local: true,
    info: () => ({ seconds: (Date.now() - started) / 1000, bytes }),
    stop: () => new Promise((resolve) => {
      rec.onstop = async () => {
        stream.getTracks().forEach((t) => t.stop());
        if (writable) { await chain.catch(() => {}); await writable.close().catch(() => {}); resolve(L('salvata nel file scelto', 'saved to the chosen file')); return; }
        const url = URL.createObjectURL(new Blob(chunks, { type: type.split(';')[0] }));
        downloadUrl(url, name);
        setTimeout(() => URL.revokeObjectURL(url), 60000);
        resolve(L('salvata nella cartella Download', 'saved to the Downloads folder'));
      };
      rec.stop();
    }),
  };
}

// Regolazioni fatte solo su questo PC (server senza regolazioni della webcam).
const LOCAL_ADJ = [['brightness', L('Luminosità', 'Brightness')], ['contrast', L('Contrasto', 'Contrast')], ['saturate', L('Saturazione', 'Saturation')]];

async function webcamDialog(d) {
  let stop = null; let tools = null;
  const base = `/api/p/s/devices/${enc(d.key)}`;
  const q = `client=${enc(S.me.name)}`;
  const adjKey = `lanusb-adj:${d.key}`;
  let adj = {};
  try { adj = JSON.parse(localStorage.getItem(adjKey) || '{}'); } catch (e) { adj = {}; }
  const filterText = () => LOCAL_ADJ.filter(([k]) => adj[k] && adj[k] !== 100).map(([k]) => `${k}(${adj[k]}%)`).join(' ');
  let quality = null; // null = automatica, 0 = originale, altrimenti altezza
  let rec = null; let recTimer = 0; let listTimer = 0; let closed = false;
  const fileBase = () => `${d.name} ${new Date().toLocaleString(LOC).replace(/[/:]/g, '-').replace(',', '')}`.replace(/[\\/:*?"<>|]/g, '_');
  await dialog(`<h3>${esc(d.name)}</h3>
    <div class="camwrap" id="camwrap">
      <div class="camview" id="camview"><div class="camstage" id="camstage"><canvas class="cam" id="cam" aria-label="${L('Video della webcam', 'Webcam video')}"></canvas></div></div>
      <div class="camhud"><span class="rec-dot" id="cam-hud-rec" hidden>● REC</span><span id="cam-hud"></span>
        <button class="btn" type="button" id="cam-hud-rec-stop" hidden>■ ${L('Ferma registrazione', 'Stop recording')}</button>
        <button class="btn" type="button" id="cam-hud-exit">${L('Esci dallo schermo intero', 'Exit full screen')}</button></div>
    </div>
    ${liveToolbar()}
    <div id="cam-photos"></div>
    <p class="meta" id="cam-msg">${L('Collegamento al video…', 'Connecting to the video…')}</p>
    <p class="meta" id="cam-stats"></p>
    <div class="cam-bar">
      <button class="btn" type="button" id="cam-full">⛶ ${L('Schermo intero', 'Full screen')}</button>
      <button class="btn" type="button" id="cam-rec">● ${L('Registra', 'Record')}</button>
      <label class="cam-q">${L('Qualità', 'Quality')} <select id="cam-quality"><option value="">${L('Automatica (la più alta possibile)', 'Automatic (highest possible)')}</option></select></label>
      <button class="btn" type="button" id="cam-adj-btn" aria-expanded="false">${L('Immagine…', 'Picture…')}</button>
      <a class="btn" href="${base}/snapshot?${q}" download="${esc(d.name)}.jpg" title="${L('Presa dal server alla risoluzione della webcam, senza note né ingrandimento', 'Taken by the server at the webcam resolution, without notes or zoom')}">${L('Foto originale', 'Original photo')}</a>
    </div>
    <div class="cam-where" id="cam-where" hidden>
      <p><b>${L('Dove registrare?', 'Where to record?')}</b></p>
      <button class="btn p" type="button" id="cam-rec-server">${L('Sul server (SSD interno)', 'On the server (internal SSD)')}</button>
      <span class="meta">${L('Immagini originali della webcam, nessun lavoro per il server né per questo PC; continua anche chiudendo la finestra. Alla fine il file arriva su questo PC.', 'Original webcam images, no work for the server or this PC; it goes on even if you close the window. At the end the file comes to this PC.')}</span>
      <button class="btn" type="button" id="cam-rec-local">${L('Su questo PC', 'On this PC')}</button>
      <span class="meta">${L('Registra quello che vedi qui (con la qualità della trasmissione e le regolazioni di questo PC), scritto direttamente su questo PC.', 'Records what you see here (with the stream quality and this PC\'s adjustments), written directly on this PC.')}</span>
      <button class="btn" type="button" id="cam-lapse" hidden>${L('Time-lapse sul server…', 'Time-lapse on the server…')}</button>
      <span class="meta" id="cam-lapse-note" hidden>${L('Un\'immagine ogni tot secondi: ore di stampa 3D in pochi secondi di video, quasi senza occupare disco.', 'One image every few seconds: hours of 3D printing in a few seconds of video, using almost no disk.')}</span>
      <button class="btn" type="button" id="cam-mot" hidden>${L('Solo i movimenti, sul server…', 'Only movement, on the server…')}</button>
      <span class="meta" id="cam-mot-note" hidden>${L('Scrive soltanto quando qualcosa si muove, e ti avvisa: per sorvegliare un locale o vedere chi è passato.', 'Only writes when something moves, and tells you: to watch over a room or see who came by.')}</span>
      <button class="btn" type="button" id="cam-rec-cancel">${L('Annulla', 'Cancel')}</button>
    </div>
    <div class="cam-adj" id="cam-adj" hidden></div>
    <div id="cam-recs"></div>
    <div class="dlg-actions"><button class="btn p" value="">${L('Chiudi', 'Close')}</button></div>`, {
    wide: true,
    onOpen: () => {
      let live = false;
      const wrap = $('#camwrap'); const canvas = $('#cam');
      const msg = (t) => { if ($('#cam-msg')) $('#cam-msg').textContent = t; };
      const urls = {
        stream: (accept, sid) => `${base}/video?${q}&sid=${sid}${accept.length ? '&accept=' + accept.join(',') : ''}`,
        feedback: `${base}/video/feedback?${q}`,
      };
      const fillQuality = (heights) => {
        const sel = $('#cam-quality'); if (!sel) return;
        const cur = sel.value;
        const opts = [['', L('Automatica (la più alta possibile)', 'Automatic (highest possible)')]];
        if (heights.length) opts.push(['0', L(`Originale ${heights[0]}p (massima, anche con meno fps)`, `Original ${heights[0]}p (highest, even with fewer fps)`)]);
        for (const h of heights.slice(1)) opts.push([String(h), `${h}p`]);
        sel.innerHTML = opts.map(([v, l]) => `<option value="${v}" ${v === cur ? 'selected' : ''}>${esc(l)}</option>`).join('');
      };
      stop = videoPlayer(canvas, urls, {
        reconnect: true,
        quality: () => quality,
        filter: filterText,
        onLadder: fillQuality,
        onLive: () => { if (!live) { live = true; msg(L('Dal vivo dal server, trasmissione adattiva', 'Live from the server, adaptive streaming')); } },
        onInfo: (t) => { if ($('#cam-stats')) $('#cam-stats').textContent = t; if ($('#cam-hud')) $('#cam-hud').textContent = t; },
        onError: (m) => { live = false; msg(m); },
      });
      setTimeout(() => { if (!live && $('#cam-msg')) msg(L('Il video non arriva: la webcam è collegata e libera sul server?', 'No video yet: is the webcam plugged in and free on the server?')); }, 20000);

      // Schermo intero (anche con doppio clic sull'immagine; Esc per uscire).
      const full = () => (document.fullscreenElement ? document.exitFullscreen() : wrap.requestFullscreen()).catch((e) => msg(e.message));
      // Esc a schermo intero esce dallo schermo intero, non chiude la finestra.
      $('#dlg').oncancel = (e) => { if (document.fullscreenElement) e.preventDefault(); };
      $('#cam-full').onclick = full;
      $('#camview').ondblclick = (e) => { if (!e.target.closest('button')) full(); };
      tools = liveTools({ view: $('#camview'), stage: $('#camstage'), canvas, name: d.name, key: d.key, msg, full });
      $('#cam-hud-exit').onclick = () => document.exitFullscreen().catch(() => {});

      $('#cam-quality').onchange = (e) => {
        const v = e.target.value;
        quality = v === '' ? null : Number(v);
        msg(quality === null ? L('Qualità automatica: la più alta che rete, server e PC reggono', 'Automatic quality: the highest network, server and PC can handle') : L('Qualità fissa: resta questa anche se gli fps calano', 'Fixed quality: it stays even if fps drop'));
      };

      // ---- registrazione
      const recBtn = $('#cam-rec');
      const showRec = (on) => {
        recBtn.textContent = on ? `■ ${L('Ferma registrazione', 'Stop recording')}` : `● ${L('Registra', 'Record')}`;
        recBtn.classList.toggle('danger', on);
        $('#cam-hud-rec').hidden = !on; $('#cam-hud-rec-stop').hidden = !on;
      };
      const tickRec = async () => {
        if (!rec || closed) return;
        let info;
        if (rec.local) info = rec.info();
        else {
          const l = await srv(`/devices/${enc(d.key)}/recordings?${q}`, { fresh: true }).catch(() => null);
          const r = l && (l.recordings || []).find((x) => x.id === rec.id);
          if (r && !r.recording) { finishServer(r); return; }
          info = r || { seconds: (Date.now() - rec.t0) / 1000, bytes: 0 };
        }
        const t = `● ${L('Registrazione', 'Recording')} ${rec.local ? L('su questo PC', 'on this PC') : L('sul server', 'on the server')} · ${clock(info.seconds)} · ${size(info.bytes || 0)}`;
        msg(info.moves != null ? `● ${L('Guardo i movimenti, sul server', 'Watching for movement, on the server')} · ${clock(info.seconds)} · ${info.moves === 1 ? L('1 visto finora', '1 seen so far') : L(`${num(info.moves)} visti finora`, `${num(info.moves)} seen so far`)}` : info.every ? `● ${L('Time-lapse sul server', 'Time-lapse on the server')} · ${clock(info.seconds)} · ${num(info.frames || 0)} ${L('immagini', 'images')}` : t);
        $('#cam-hud-rec').textContent = `● REC ${clock(info.seconds)}`;
        recTimer = setTimeout(tickRec, rec.local ? 1000 : 2000);
      };
      const finishServer = (r) => {
        rec = null; clearTimeout(recTimer); showRec(false);
        if (r.moves === 0 && !r.error) { msg(L('Nessun movimento in tutto questo tempo.', 'No movement in all this time.')); srv(`/devices/${enc(d.key)}/recordings/${enc(r.id)}?${q}`, { method: 'DELETE' }).catch(() => {}).then(() => drawRecs()); return; }
        if (r.error) msg(L('Registrazione fermata: ', 'Recording stopped: ') + r.error);
        if (r.bytes > 0) {
          downloadUrl(`${base}/recordings/${enc(r.id)}/file?${q}`, r.name);
          msg(L(`Registrazione di ${clock(r.seconds)} (${size(r.bytes)}): la sto scaricando su questo PC, nella cartella Download. Resta anche sul server.`, `Recording of ${clock(r.seconds)} (${size(r.bytes)}): downloading to this PC, in the Downloads folder. It also stays on the server.`) + (r.error ? ' · ' + r.error : ''));
        }
        drawRecs();
      };
      const stopRec = async () => {
        if (!rec) return;
        const r = rec;
        clearTimeout(recTimer);
        if (r.local) {
          rec = null; showRec(false);
          const where = await r.stop();
          msg(L('Registrazione ', 'Recording ') + where);
          return;
        }
        msg(L('Chiusura del file sul server…', 'Closing the file on the server…'));
        try {
          const v = await srv(`/devices/${enc(d.key)}/recordings/${enc(r.id)}/stop?${q}`, { method: 'POST' });
          finishServer(v);
        } catch (e) { msg(e.message); }
      };
      recBtn.onclick = () => { if (rec) stopRec(); else { const w = $('#cam-where'); w.hidden = !w.hidden; if (!w.hidden) seeAll(w); } };
      $('#cam-hud-rec-stop').onclick = stopRec;
      $('#cam-rec-cancel').onclick = () => { $('#cam-where').hidden = true; };
      $('#cam-rec-server').onclick = async () => {
        $('#cam-where').hidden = true;
        try {
          const v = await srv(`/devices/${enc(d.key)}/recordings?${q}`, { method: 'POST' });
          rec = { id: v.id, local: false, t0: Date.now() };
          showRec(true); tickRec();
        } catch (e) { msg(L('Registrazione non avviata: ', 'Recording not started: ') + e.message); }
      };
      features().then((f) => { if (!closed && f.includes('timelapse')) { $('#cam-lapse').hidden = false; $('#cam-lapse-note').hidden = false; } if (!closed && f.includes('motion')) { $('#cam-mot').hidden = false; $('#cam-mot-note').hidden = false; } });
      $('#cam-mot').onclick = async () => {
        const p = await motionPlan(); if (!p || closed) return;
        $('#cam-where').hidden = true;
        try {
          const v = await srv(`/devices/${enc(d.key)}/recordings?${q}&motion=${p.motion}${p.minutes ? `&minutes=${p.minutes}` : ''}`, { method: 'POST' });
          rec = { id: v.id, local: false, t0: Date.now() }; showRec(true); tickRec();
          msg(L('Il server guarda e registra i movimenti: puoi chiudere la finestra.', 'The server watches and records movement: you can close the window.'));
        } catch (e) { msg(L('Registrazione non avviata: ', 'Recording not started: ') + e.message); }
      };
      $('#cam-lapse').onclick = async () => {
        const p = await lapsePlan(); if (!p || closed) return;
        $('#cam-where').hidden = true;
        try {
          const v = await srv(`/devices/${enc(d.key)}/recordings?${q}&every=${p.every}${p.minutes ? `&minutes=${p.minutes}` : ''}`, { method: 'POST' });
          rec = { id: v.id, local: false, t0: Date.now() }; showRec(true); tickRec();
          msg(L('Time-lapse in corso: puoi chiudere la finestra, continua sul server.', 'Time-lapse running: you can close the window, it goes on at the server.'));
        } catch (e) { msg(L('Time-lapse non avviato: ', 'Time-lapse not started: ') + e.message); }
      };
      $('#cam-rec-local').onclick = async () => {
        $('#cam-where').hidden = true;
        try {
          const r = await localRecorder(canvas, fileBase());
          if (!r) return;
          rec = r; showRec(true); tickRec();
        } catch (e) { msg(L('Registrazione non avviata: ', 'Recording not started: ') + e.message); }
      };

      // ---- registrazioni sul server (anche di prima)
      const drawRecs = async () => {
        clearTimeout(listTimer);
        if (closed || !$('#cam-recs')) return;
        const l = await srv(`/devices/${enc(d.key)}/recordings?${q}`, { fresh: true }).catch(() => null);
        if (!l || closed || !$('#cam-recs')) return;
        const list = l.recordings || [];
        // Registrazione avviata prima (finestra chiusa e riaperta): si riprende.
        const running = list.find((r) => r.recording);
        if (running && !rec) { rec = { id: running.id, local: false, t0: Date.now() - running.seconds * 1000 }; showRec(true); tickRec(); }
        $('#cam-recs').innerHTML = list.length ? `<h4>${L('Registrazioni sul server', 'Recordings on the server')}${l.free != null ? ` <span class="meta">· ${L('liberi', 'free')} ${size(l.free)}</span>` : ''}</h4><table><tbody>${list.map((r) => `<tr><td><span class="name">🎬 ${esc(r.name)}</span><div class="meta">${r.every ? `${L('time-lapse', 'time-lapse')}: ${clock(r.seconds)} ${L('in', 'in')} ${(r.frames || 0) < 300 ? ((r.frames || 0) / 30).toFixed(1).replace('.', DOT) + ' s' : clock((r.frames || 0) / 30)} (${r.frames || 0} ${L('immagini', 'images')})` : r.moves != null ? `${r.moves === 1 ? L('1 movimento', '1 movement') : L(`${num(r.moves)} movimenti`, `${num(r.moves)} movements`)} ${L('in', 'in')} ${clock(r.seconds)}, ${L('video di', 'video of')} ${clock(r.video_secs || 0)}` : clock(r.seconds)} · ${size(r.bytes)}${r.client ? '' : ' · ' + L('dal server', 'from the server')}${r.recording ? ' · ' + L('in corso', 'running') : ''}${r.error ? ' · ' + esc(r.error) : ''}</div></td>
          <td class="acts">${r.recording ? '' : `<a class="btn" href="${base}/recordings/${enc(r.id)}/file?${q}" download="${esc(r.name)}">${L('Scarica', 'Download')}</a> <button class="btn" type="button" data-del="${esc(r.id)}">${L('Elimina', 'Delete')}</button>`}</td></tr>`).join('')}</tbody></table>${l.max_days ? `<p class="meta">${L(`Si eliminano da sole dopo ${l.max_days} giorni o, le più vecchie per prime, quando il disco del server è pieno oltre il ${l.max_used}%: scarica quelle che vuoi tenere.`, `They are deleted automatically after ${l.max_days} days or, oldest first, when the server disk is more than ${l.max_used}% full: download the ones you want to keep.`)}</p>` : ''}` : '';
        $('#cam-recs').querySelectorAll('[data-del]').forEach((b) => { b.onclick = async () => {
          if (!(await sure(L('Eliminare la registrazione dal server?', 'Delete the recording from the server?')))) return;
          await srv(`/devices/${enc(d.key)}/recordings/${enc(b.dataset.del)}?${q}`, { method: 'DELETE' }).catch((e) => msg(e.message));
          drawRecs();
        }; });
        listTimer = setTimeout(drawRecs, 15000);
      };
      drawRecs();

      // ---- immagine: regolazioni della webcam (server Linux) o di questo PC
      const adjBox = $('#cam-adj');
      const modeLabel = (m) => `${m.width}×${m.height}${m.fps ? ' · ' + Math.round(m.fps) + ' fps' : ''}${m.codec === 'raw' ? L(' (non compresso)', ' (uncompressed)') : ''}`;
      const modeValue = (m) => `${m.width}x${m.height}${m.fps ? '@' + Math.round(m.fps) : ''}`;
      let sendT = 0;
      const drawAdj = (c) => {
        const modes = c.modes || [];
        let h = '';
        if (modes.length) {
          const seen = new Set();
          const opts = [['', L('Automatica (la più alta con almeno 24 fps, al massimo Full HD se gli fps non si sanno)', 'Automatic (highest with at least 24 fps, at most Full HD if fps are unknown)')], ['max_fps', L('Più immagini al secondo', 'Most frames per second')]];
          for (const m of modes) { const v = modeValue(m); if (!seen.has(v)) { seen.add(v); opts.push([v, modeLabel(m)]); } }
          h += `<label class="cam-mode">${L('Modalità della webcam (vale per tutti; le modalità grandi danno più dettagli e meno fps)', 'Webcam mode (applies to everyone; big modes give more detail and fewer fps)')}<select id="cam-mode">${opts.map(([v, l]) => `<option value="${esc(v)}" ${v === (c.video_mode || '') ? 'selected' : ''}>${esc(l)}</option>`).join('')}</select></label>`;
        }
        if (c.supported) {
          h += `<p class="meta">${L('Regolazioni della webcam: valgono per tutti quelli che guardano e per le registrazioni, e restano salvate.', 'Webcam controls: they apply to everyone watching and to recordings, and are saved.')}</p><div class="cam-set">`;
          for (const k of c.controls) {
            const dis = k.inactive ? 'disabled' : '';
            if (k.kind === 'bool') h += `<label class="chk"><input type="checkbox" data-ctl="${k.id}" ${k.value ? 'checked' : ''} ${dis}> ${esc(k.name)}</label>`;
            else if (k.kind === 'menu') h += `<label>${esc(k.name)}<select data-ctl="${k.id}" ${dis}>${k.menu.map(([v, n]) => `<option value="${v}" ${v === k.value ? 'selected' : ''}>${esc(n)}</option>`).join('')}</select></label>`;
            else h += `<label>${esc(k.name)} <span class="meta" data-val="${k.id}">${k.value}</span><input type="range" data-ctl="${k.id}" min="${k.min}" max="${k.max}" step="${k.step}" value="${k.value}" ${dis}></label>`;
          }
          h += `</div><button class="btn" type="button" id="cam-adj-reset">${L('Valori della webcam', 'Webcam defaults')}</button>`;
        } else {
          h += `<p class="meta">${c.error ? esc(c.error) + ' · ' : ''}${L('Il server non offre le regolazioni di questa webcam: si regola l\'immagine solo su questo PC (vale anche per la registrazione su questo PC).', 'The server does not offer controls for this webcam: the picture is adjusted on this PC only (also applies to recording on this PC).')}</p><div class="cam-set">`;
          for (const [k, n] of LOCAL_ADJ) h += `<label>${n} <span class="meta" data-lval="${k}">${adj[k] || 100}%</span><input type="range" data-adj="${k}" min="30" max="200" step="5" value="${adj[k] || 100}"></label>`;
          h += `</div><button class="btn" type="button" id="cam-adj-reset">${L('Ripristina', 'Reset')}</button>`;
        }
        adjBox.innerHTML = h;
        const send = (body) => srv(`/devices/${enc(d.key)}/video/controls?${q}`, { method: 'POST', body: JSON.stringify(body), headers: { 'Content-Type': 'application/json' } }).then((c2) => { if (!adjBox.hidden) drawAdj(c2); }).catch((e) => msg(e.message));
        adjBox.querySelectorAll('[data-ctl]').forEach((el) => {
          const id = Number(el.dataset.ctl);
          const val = () => (el.type === 'checkbox' ? (el.checked ? 1 : 0) : Number(el.value));
          el.oninput = () => { const s2 = adjBox.querySelector(`[data-val="${id}"]`); if (s2) s2.textContent = el.value; clearTimeout(sendT); sendT = setTimeout(() => send({ id, value: val() }), 150); };
          el.onchange = () => { clearTimeout(sendT); send({ id, value: val() }); };
        });
        adjBox.querySelectorAll('[data-adj]').forEach((el) => {
          el.oninput = () => { adj[el.dataset.adj] = Number(el.value); adjBox.querySelector(`[data-lval="${el.dataset.adj}"]`).textContent = el.value + '%'; localStorage.setItem(adjKey, JSON.stringify(adj)); };
        });
        const reset = $('#cam-adj-reset');
        if (reset) reset.onclick = () => { if (c.supported) send({ reset: true }); else { adj = {}; localStorage.removeItem(adjKey); drawAdj(c); } };
        const mode = $('#cam-mode');
        if (mode) mode.onchange = async () => {
          msg(L('Cambio di modalità: la webcam riparte…', 'Changing mode: the webcam restarts…'));
          try {
            await srv(`/devices/${enc(d.key)}/video/mode?${q}`, { method: 'POST', body: JSON.stringify({ mode: mode.value }), headers: { 'Content-Type': 'application/json' } });
            quality = null; if ($('#cam-quality')) $('#cam-quality').value = '';
          } catch (e) { msg(e.message); }
        };
      };
      $('#cam-adj-btn').onclick = async () => {
        adjBox.hidden = !adjBox.hidden;
        $('#cam-adj-btn').setAttribute('aria-expanded', String(!adjBox.hidden));
        if (adjBox.hidden) return;
        adjBox.innerHTML = `<p class="meta">${L('Lettura delle regolazioni…', 'Reading the controls…')}</p>`;
        try { drawAdj(await srv(`/devices/${enc(d.key)}/video/controls?${q}`, { fresh: true })); } catch (e) { drawAdj({ supported: false, error: e.message, modes: [] }); }
        seeAll(adjBox);
      };
    },
  });
  closed = true;
  $('#dlg').oncancel = null;
  clearTimeout(recTimer); clearTimeout(listTimer);
  // La registrazione su questo PC finisce con la finestra; quella sul server continua.
  if (rec && rec.local) { const where = await rec.stop(); toast(L('Registrazione ', 'Recording ') + where); }
  else if (rec) toast(L('La registrazione sul server continua: la fermi riaprendo «Guarda live».', 'The recording on the server goes on: stop it by reopening “Watch live”.'));
  if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
  // Chiudendo si smette di guardare (il principale ferma la cattura).
  if (tools) tools.close();
  if (stop) stop();
}

// Indirizzo dell'audio per OBS dalle righe del comando.
function audioUrlText(u) {
  const line = (u.log || []).find((l) => l.includes('/audio.wav')) || '';
  const m = line.match(/http:\/\/127\.0\.0\.1:\d+\/audio\.wav/);
  return m ? `${L('Sorgente multimediale', 'Media source')} <code>${esc(m[0])}</code>` : L('avvio…', 'starting…');
}

// Ascolto dell'audio in rete: campioni PCM dal server, suonati con Web
// Audio con un margine di 80 ms (si riallinea se la rete ritarda).
function audioPlayer(url, cb) {
  const ctx = new (window.AudioContext || window.webkitAudioContext)({ latencyHint: 'interactive' });
  const gain = ctx.createGain();
  const an = ctx.createAnalyser();
  an.fftSize = 1024;
  gain.connect(ctx.destination);
  gain.connect(an);
  const ac = new AbortController();
  let next = 0, raf = 0, skipped = 0;
  const meter = new Float32Array(an.fftSize);
  const tick = () => {
    an.getFloatTimeDomainData(meter);
    let sum = 0;
    for (const v of meter) sum += v * v;
    const db = 20 * Math.log10(Math.sqrt(sum / meter.length) + 1e-9);
    cb.onLevel(Math.max(0, Math.min(1, (db + 60) / 60)), db);
    raf = requestAnimationFrame(tick);
  };
  (async () => {
    try {
      const r = await fetch(`${url}&rate=${ctx.sampleRate}&channels=2`, { signal: ac.signal });
      if (!r.ok) {
        const j = await r.json().catch(() => ({}));
        throw new Error(j.error || r.statusText);
      }
      // Formato vero dall'intestazione (audio/L16;rate=48000;channels=2).
      const ct = r.headers.get('content-type') || '';
      const rate = +((ct.match(/rate=(\d+)/) || [])[1] || ctx.sampleRate);
      const ch = +((ct.match(/channels=(\d+)/) || [])[1] || 2);
      const fb = 2 * ch;
      const rd = r.body.getReader();
      let carry = new Uint8Array(0);
      cb.onLive(rate, ch);
      raf = requestAnimationFrame(tick);
      for (;;) {
        const { value, done } = await rd.read();
        if (done) break;
        let buf = value;
        if (carry.length) {
          buf = new Uint8Array(carry.length + value.length);
          buf.set(carry);
          buf.set(value, carry.length);
        }
        const n = buf.length - (buf.length % fb);
        carry = buf.slice(n);
        if (!n) continue;
        const frames = n / fb;
        if (cb.onData) cb.onData(buf.subarray(0, n), rate, ch);
        const dv = new DataView(buf.buffer, buf.byteOffset, n);
        const ab = ctx.createBuffer(ch, frames, rate);
        for (let c = 0; c < ch; c++) {
          const o = ab.getChannelData(c);
          for (let i = 0; i < frames; i++) o[i] = dv.getInt16((i * ch + c) * 2, true) / 32768;
        }
        const src = ctx.createBufferSource();
        src.buffer = ab;
        src.connect(gain);
        const now = ctx.currentTime;
        if (next < now + 0.02 || next > now + 0.4) {
          if (next) skipped++;
          next = now + 0.08;
        }
        src.start(next);
        next += ab.duration;
        cb.onInfo(`${rate} Hz · ${ch} ${L('canali', 'channels')} · ${L('ritardo', 'delay')} ${Math.round((next - now + (ctx.outputLatency || ctx.baseLatency || 0)) * 1000)} ms${skipped ? ` · ${L('riallineato', 'realigned')} ${skipped}×` : ''}`);
      }
      cb.onError(L('Audio terminato dal server', 'Audio ended by the server'));
    } catch (e) {
      if (!ac.signal.aborted) cb.onError(e.message);
    }
  })();
  return {
    gain, an, ctx,
    stop: () => {
      ac.abort();
      cancelAnimationFrame(raf);
      ctx.close();
    },
  };
}

// ------------------------------------------------------------ Bluetooth

// Adattatore Bluetooth in AutoShare: invio di file a telefoni e PC vicini
// e file ricevuti dal server, per tutti i client insieme.
async function pageBluetooth(main, key, alive) {
  if (!(await ensureConnected())) return needServer(main);
  const devs = S.devices.length ? S.devices : await srv('/devices');
  const d = devs.find((x) => x.key === key) || { key, name: key };
  const base = `/devices/${enc(key)}/bluetooth`;
  const cq = `client=${enc(S.me.name)}`;
  main.innerHTML = `<div class="head"><div><h1>${esc(d.name)}</h1><p class="sub">${L('Bluetooth del server, usato da tutti i client insieme', "The server's Bluetooth, used by all clients at once")}</p></div>
      <div class="actions"><a class="btn" href="#/dispositivi">${L('Dispositivi', 'Devices')}</a></div></div>
    <div class="card"><h3>${L('Invia file', 'Send files')}</h3>
      <div class="row wrap"><label class="field" style="flex:1;min-width:14em">${L('A', 'To')} <select id="bt-to"></select></label>
        <button class="btn" type="button" id="bt-scan" title="${L('Il telefono deve avere il Bluetooth acceso e visibile', 'The phone must have Bluetooth on and visible')}">${L('Cerca dispositivi vicini', 'Find nearby devices')}</button></div>
      <div class="row wrap"><label class="btn p">${L('Scegli i file da inviare…', 'Choose files to send…')}<input type="file" id="bt-files" multiple hidden></label>
        <span class="meta">${L('Il destinatario di solito deve accettare il file sul suo schermo.', 'The recipient usually has to accept the file on its screen.')}</span></div>
      <p class="meta" id="bt-msg"></p>
      <div id="bt-jobs"></div></div>
    <div class="card"><div class="row"><h3 style="flex:1">${L('File ricevuti', 'Received files')}</h3><button class="btn" type="button" id="bt-refresh">${L('Aggiorna', 'Refresh')}</button></div>
      <p class="meta" id="bt-recv"></p>
      <div id="bt-inbox"><p class="meta">${L('Caricamento…', 'Loading…')}</p></div></div>`;
  let st = { devices: [], inbox: [], jobs: [] };
  let timer = null;
  const STATE = { queued: L('in coda', 'queued'), sending: L('invio…', 'sending…'), done: L('inviato', 'sent'), failed: L('non riuscito', 'failed') };
  function drawDevices(list) {
    const sel = $('#bt-to');
    const cur = sel.value;
    sel.innerHTML = list.length ? list.map((x) => `<option value="${esc(x.address)}">${esc(x.name)}${x.connected ? L(' · collegato', ' · connected') : x.paired ? L(' · abbinato', ' · paired') : ''}</option>`).join('')
      : `<option value="">${L('Nessun dispositivo: premi «Cerca dispositivi vicini»', 'No devices: press “Find nearby devices”')}</option>`;
    if (cur && list.some((x) => x.address === cur)) sel.value = cur;
  }
  async function draw() {
    try { st = await srv(`${base}?${cq}`, { fresh: true }); } catch (e) { if (alive()) $('#bt-inbox').innerHTML = `<div class="notice">${esc(e.message)}</div>`; return; }
    if (!alive()) return;
    drawDevices(st.devices || []);
    $('#bt-recv').innerHTML = st.receiving ? L('Il server riceve i file: dal telefono scegli Condividi → Bluetooth → ', 'The server receives files: on the phone choose Share → Bluetooth → ') + `<b>${esc(st.radio || L('nome del server', 'server name'))}</b>.`
      : `<span class="bad">${esc(st.receive_error || L('Ricezione non attiva.', 'Receiving not active.'))}</span>`;
    const jobs = (st.jobs || []).slice().reverse();
    $('#bt-jobs').innerHTML = jobs.length ? `<table><tbody>${jobs.map((j) => `<tr><td><span class="name">${esc(j.file)}</span> → ${esc(j.to_name)}
        <div class="meta">${esc(j.client)} · ${size(j.size)} · ${STATE[j.state] || j.state}${j.state === 'sending' && j.size ? ` ${Math.round((j.sent / j.size) * 100)}%` : ''}${j.error ? ` · <span class="bad">${esc(j.error)}</span>` : ''}</div></td></tr>`).join('')}</tbody></table>` : '';
    const inbox = st.inbox || [];
    $('#bt-inbox').innerHTML = inbox.length ? `<table><tbody>${inbox.map((f) => `<tr><td><span class="name">📄 ${esc(f.name)}</span><div class="meta">${size(f.size)} · ${new Date(f.at * 1000).toLocaleString(LOC)}</div></td>
        <td><div class="actions"><a class="btn p" href="/api/p/s${base}/inbox/${enc(f.name)}?${cq}" download="${esc(f.name)}">${L('Scarica', 'Download')}</a><button class="btn danger" type="button" data-del="${esc(f.name)}">${L('Elimina', 'Delete')}</button></div></td></tr>`).join('')}</tbody></table>`
      : `<div class="empty">${L('Nessun file ricevuto.', 'No files received.')}</div>`;
    $('#bt-inbox').querySelectorAll('[data-del]').forEach((b) => (b.onclick = async () => {
      if (!(await sure(L(`Eliminare ${b.dataset.del}? Sparisce per tutti i client.`, `Delete ${b.dataset.del}? It disappears for all clients.`)))) return;
      await act(() => srv(`${base}/inbox/${enc(b.dataset.del)}?${cq}`, { method: 'DELETE' }));
      draw();
    }));
    clearTimeout(timer);
    const busy = jobs.some((j) => j.state === 'queued' || j.state === 'sending');
    timer = setTimeout(() => alive() && draw(), busy ? 1500 : 10000);
  }
  $('#bt-scan').onclick = async () => {
    const b = $('#bt-scan');
    b.disabled = true;
    $('#bt-msg').textContent = L('Ricerca dei dispositivi vicini (circa 10 secondi)…', 'Looking for nearby devices (about 10 seconds)…');
    const list = await act(() => srv(`${base}/scan?${cq}`, { method: 'POST' }));
    b.disabled = false;
    $('#bt-msg').textContent = list ? L(`${list.length} dispositivi trovati`, `${list.length} devices found`) : '';
    if (list && alive()) drawDevices(list);
  };
  $('#bt-files').onchange = async (e) => {
    const to = $('#bt-to').value;
    const files = [...e.target.files];
    e.target.value = '';
    if (!to) return toast(L('Scegli prima a chi inviare', 'Choose the recipient first'), true);
    for (const f of files) {
      if (f.size > (st.max_send || 512 << 20)) { toast(L(`${f.name}: troppo grande per il Bluetooth`, `${f.name}: too large for Bluetooth`), true); continue; }
      $('#bt-msg').textContent = L(`Carico ${f.name} sul server…`, `Uploading ${f.name} to the server…`);
      await act(() => srv(`${base}/send?${cq}&to=${enc(to)}&name=${enc(f.name)}`, { method: 'POST', body: f, headers: { 'content-type': 'application/octet-stream' } }));
    }
    $('#bt-msg').textContent = '';
    draw();
  };
  $('#bt-refresh').onclick = draw;
  draw();
}

// ------------------------------------------------------------ internet e Wi‑Fi

// Internet del server condiviso con i client (proxy sulla porta 7345) e scelta
// della rete Wi‑Fi della scheda del server. Funziona anche senza chiave: è
// raggiungibile da «Strumenti».
async function pageNetwork(main, key, alive) {
  if (!(await ensureConnected())) return needServer(main);
  const cq = `client=${enc(S.me.name)}`;
  const title = key ? ((S.devices.find((x) => x.key === key) || {}).name || key) : L('Internet del server', "Server's internet");
  main.innerHTML = `<div class="head"><div><h1>${esc(title)}</h1><p class="sub">${L(`Connessione a internet e Wi‑Fi di ${esc(S.current.name)}, condivise con i client`, `Internet connection and Wi‑Fi of ${esc(S.current.name)}, shared with clients`)}</p></div>
      <div class="actions">${key ? `<a class="btn" href="#/dispositivi">${L('Dispositivi', 'Devices')}</a>` : `<a class="btn" href="#/strumenti">${L('Strumenti', 'Tools')}</a>`}<button class="btn" type="button" id="net-refresh">${L('Aggiorna', 'Refresh')}</button></div></div>
    <div class="netpage">
      <div id="net-top" hidden></div>
      <section class="set"><h4>${L('Stato', 'Status')}</h4><div id="net-state"><p class="meta">${L('Caricamento…', 'Loading…')}</p></div></section>
      <section class="set"><h4>${L('Schede Wi‑Fi del server', 'Server Wi‑Fi adapters')}</h4><div id="net-ifs"></div></section>
      <section class="set" id="net-nets"><div class="set-head"><h4>${L('Reti disponibili', 'Available networks')}</h4><span class="meta" id="net-msg"></span><button class="btn" type="button" id="net-scan">${L('Cerca reti', 'Scan networks')}</button></div>
        <div id="net-list"></div></section>
    </div>`;
  let st = {};
  let mine = null;
  let timer = null;
  const host = () => (S.current.addr || '').replace(/:\d+$/, '').replace(/^\[|\]$/g, '');
  const tile = (label, value, cls, sub) => `<div class="net-tile ${cls}"><span>${label}</span><b>${value}</b>${sub ? `<small>${sub}</small>` : ''}</div>`;
  const meter = (s) => `<span class="sig" title="${s}%">${[1, 2, 3, 4].map((i) => `<i class="${s >= i * 25 - 15 ? 'on' : ''}" style="height:${i * 25}%"></i>`).join('')}</span>`;
  async function draw() {
    try {
      [st, mine] = await Promise.all([srv(`/network?${cq}`, { fresh: true }), S.local ? null : call('/api/internet', { fresh: true }).catch(() => null)]);
    } catch (e) { if (alive()) $('#net-state').innerHTML = `<div class="notice">${esc(e.message)}</div>`; return; }
    if (!alive()) return;
    const using = !!(mine && mine.current);
    const ifs = st.interfaces || [];
    const wifi = ifs.find((i) => i.connected);
    let html = `<div class="net-tiles">
      ${tile(L('Internet del server', 'Server internet'), st.online ? L('Collegato', 'Connected') : L('Non collegato', 'Not connected'), st.online ? 'ok' : 'bad')}
      ${tile(L('Condivisione ai client', 'Sharing with clients'), st.sharing ? L('Attiva', 'On') : L('Spenta', 'Off'), st.sharing ? 'ok' : '',
        st.sharing ? L(`porta ${st.port} · ${st.connections} ${st.connections === 1 ? 'connessione' : 'connessioni'}`, `port ${st.port} · ${st.connections} connection${st.connections === 1 ? '' : 's'}`) : '')}
      ${tile('Wi‑Fi', wifi ? esc(wifi.ssid || '?') : ifs.length ? L('Non collegato', 'Not connected') : L('Nessuna scheda', 'No adapter'), wifi ? 'ok' : '',
        wifi ? esc(wifi.name) : ifs.length ? '' : L('il server usa il cavo', 'the server uses a cable'))}
      ${S.local ? '' : tile(L('Questo PC', 'This PC'), using ? L('Usa il server', 'Uses the server') : L('Rete propria', 'Own network'), using ? 'ok' : '')}
    </div>`;
    if (st.proxy_error) html += `<div class="notice">${esc(st.proxy_error)}</div>`;
    let top = '';
    if (S.local) {
      top = bigToggle('net-share', st.share_internal, L('Condividi internet con i client', 'Share internet with clients'),
        st.share_internal ? L('I client approvati navigano usando la connessione di questo server.', 'Approved clients browse using the connection of this server.')
          : L('Spenta: i client usano solo la loro connessione.', 'Off: clients only use their own connection.'),
        L('funziona anche senza scheda Wi‑Fi USB in AutoShare', 'works even without a USB Wi‑Fi adapter in AutoShare'));
      if (st.usb_adapter) html += `<p class="meta">${L('Una scheda Wi‑Fi USB è in AutoShare: la condivisione resta attiva finché è collegata.', 'A USB Wi‑Fi adapter is in AutoShare: sharing stays on while it is plugged in.')}</p>`;
    } else if (!st.allowed) {
      html += `<div class="notice">${esc(st.access_error || L('Questo PC non può usare internet del server.', 'This PC cannot use the server internet.'))}</div>`;
    } else {
      top = bigToggle('net-use', using, L('Usa internet del server su questo PC', 'Use the server internet on this PC'),
        using ? L('Questo PC naviga passando dal server.', 'This PC browses through the server.') : L('Spento: questo PC usa la sua connessione.', 'Off: this PC uses its own connection.'),
        st.sharing || using ? L('imposta il proxy di sistema; spegnendolo tornano le impostazioni di prima', 'sets the system proxy; turning it off restores the previous settings')
          : L('il server non condivide la sua connessione', 'the server does not share its connection'), !(st.sharing || using));
      html += setRow(L('Proxy da impostare a mano', 'Proxy to set by hand'), `<code class="net-proxy">${esc(host())}:${st.port}</code>`,
        L('solo per i programmi che ignorano il proxy di sistema (HTTP, HTTPS o SOCKS5)', 'only for programs that ignore the system proxy (HTTP, HTTPS or SOCKS5)'));
    }
    $('#net-top').innerHTML = top;
    $('#net-top').hidden = !top;
    $('#net-state').innerHTML = html;
    const share = $('#net-share');
    if (share) share.onchange = async () => { await act(() => srv('/network/settings', { method: 'PUT', json: { share_internal: share.checked } })); setTimeout(draw, 800); };
    const use = $('#net-use');
    if (use) use.onchange = async () => {
      use.disabled = true;
      await act(() => call('/api/internet', { method: 'POST', json: { on: use.checked } }), use.checked ? L('Internet del server attivo su questo PC', 'Server internet on for this PC') : L('Impostazioni di rete ripristinate', 'Network settings restored'));
      draw();
    };
    const manage = S.local || st.allowed;
    $('#net-ifs').innerHTML = st.wifi_error ? `<div class="notice">${esc(st.wifi_error)}</div>`
      : ifs.length ? ifs.map((i) => `<div class="net-row">${meter(i.connected ? 100 : 0)}
          <div class="net-main"><b>${esc(i.name)}</b><span class="pill ${i.connected ? 'ok' : ''}">${i.connected ? L(`Collegata a «${esc(i.ssid || '?')}»`, `Connected to “${esc(i.ssid || '?')}”`) : L('Non collegata', 'Not connected')}</span></div>
          ${i.connected && manage ? `<button class="btn" type="button" data-off="${esc(i.id)}">${L('Scollega', 'Disconnect')}</button>` : ''}</div>`).join('')
      : `<p class="meta">${L('Nessuna scheda Wi‑Fi sul server: usa la sua connessione via cavo.', 'No Wi‑Fi adapter on the server: it uses its wired connection.')}</p>`;
    $('#net-ifs').querySelectorAll('[data-off]').forEach((b) => (b.onclick = async () => {
      if (!(await sure(L('Scollegare il Wi‑Fi del server? Se è la sua unica connessione, i client restano senza internet.', 'Disconnect the server Wi‑Fi? If it is its only connection, clients lose the internet.')))) return;
      await act(() => srv('/network/disconnect', { method: 'POST', json: { ssid: '', interface: b.dataset.off, client: S.me.name } }));
      setTimeout(draw, 1500);
    }));
    $('#net-scan').hidden = !manage;
    $('#net-nets').hidden = !ifs.length;
    drawNetworks(st.networks || [], manage && ifs.length);
    clearTimeout(timer);
    timer = setTimeout(() => alive() && draw(), 15000);
  }
  function drawNetworks(list, manage) {
    list = [...list].sort((a, b) => (b.connected - a.connected) || (b.known - a.known) || (b.signal - a.signal));
    $('#net-list').innerHTML = list.length ? list.map((n, i) => `<div class="net-row${n.connected ? ' cur' : ''}">${meter(n.signal)}
        <div class="net-main"><b>${esc(n.ssid)}</b>
          <span class="meta">${n.signal}% · ${n.secure ? L('🔒 protetta', '🔒 secured') : L('aperta', 'open')}</span>
          ${n.connected ? `<span class="pill ok">${L('Collegata', 'Connected')}</span>` : n.known ? `<span class="pill blue">${L('Già usata', 'Known')}</span>` : ''}</div>
        ${manage && !n.connected ? `<button class="btn p" type="button" data-join="${i}">${L('Collega', 'Connect')}</button>` : ''}</div>`).join('')
      : `<p class="meta">${L('Nessuna rete trovata. Premi «Cerca reti».', 'No networks found. Press “Scan networks”.')}</p>`;
    $('#net-list').querySelectorAll('[data-join]').forEach((b) => (b.onclick = async () => {
      const n = list[+b.dataset.join];
      let password = null;
      if (n.secure && !n.known) {
        password = (await typed(L(`Password della rete «${n.ssid}»:`, `Password of the “${n.ssid}” network:`)));
        if (password === null) return;
      }
      if (!(await sure(L(`Collegare il server a «${n.ssid}»? Per qualche secondo i client possono restare senza internet.`, `Connect the server to “${n.ssid}”? Clients may lose the internet for a few seconds.`)))) return;
      b.disabled = true;
      $('#net-msg').textContent = L(`Collegamento a «${n.ssid}»…`, `Connecting to “${n.ssid}”…`);
      const ok = await act(() => srv('/network/connect', { method: 'POST', json: { ssid: n.ssid, password, interface: n.interface || null, client: S.me.name } }), L(`Server collegato a «${n.ssid}»`, `Server connected to “${n.ssid}”`));
      $('#net-msg').textContent = '';
      if (ok !== null) setTimeout(draw, 1500); else b.disabled = false;
    }));
  }
  $('#net-scan').onclick = async () => {
    const b = $('#net-scan');
    b.disabled = true;
    $('#net-msg').textContent = L('Ricerca delle reti…', 'Scanning networks…');
    const list = await act(() => srv(`/network/scan?${cq}`, { method: 'POST' }));
    b.disabled = false;
    $('#net-msg').textContent = '';
    if (list && alive()) drawNetworks(list, true);
  };
  $('#net-refresh').onclick = draw;
  draw();
}

// ------------------------------------------------------------ chiavette e dischi

// Funzioni del server collegato (dalla 0.3.9: blocchi, ZIP, zone…).
async function features() {
  const at = S.current && S.current.addr;
  if (S.featuresAt !== at) {
    try { S.features = (await srv('/info')).features || []; } catch (_) { S.features = []; }
    S.featuresAt = at;
  }
  return S.features;
}
// Blocchi dei caricamenti dalla finestra LanUSB.
const UP_CHUNK = 4 << 20;
const clock = (s) => { s = Math.max(0, Math.round(s)); const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), x = s % 60; return h ? `${h}:${String(m).padStart(2, '0')}:${String(x).padStart(2, '0')}` : `${m}:${String(x).padStart(2, '0')}`; };
const extOf = (n) => (n.includes('.') ? n.split('.').pop().toLowerCase() : '');
function previewKind(n) {
  const e = extOf(n);
  if (['jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp', 'svg', 'avif'].includes(e)) return 'image';
  if (['mp4', 'webm', 'm4v', 'mov'].includes(e)) return 'video';
  if (['mp3', 'wav', 'ogg', 'opus', 'flac', 'm4a'].includes(e)) return 'audio';
  if (e === 'pdf') return 'pdf';
  if (['txt', 'log', 'csv', 'json', 'xml', 'md', 'ini', 'cfg', 'conf', 'gcode'].includes(e)) return 'text';
  return '';
}
function fileIcon(n) {
  const k = previewKind(n), e = extOf(n);
  if (k === 'image') return '🖼️';
  if (k === 'video') return '🎞️';
  if (k === 'audio') return '🎵';
  if (k === 'pdf') return '📕';
  if (['zip', '7z', 'rar', 'gz', 'xz', 'tar'].includes(e)) return '🗜️';
  return '📄';
}
// Anteprima nel browser: video e audio si scorrono (download a pezzi).
function preview(name, url, dl) {
  const k = previewKind(name);
  const body = k === 'image' ? `<img class="preview" src="${url}" alt="${esc(name)}">`
    : k === 'video' ? `<video class="preview" src="${url}" controls autoplay></video>`
    : k === 'audio' ? `<audio src="${url}" controls autoplay style="width:100%"></audio>`
    : `<iframe class="preview" src="${url}" title="${esc(name)}"></iframe>`;
  dialog(`<h2>${esc(name)}</h2>${body}<div class="actions"><a class="btn" href="${dl}" download="${esc(name)}">${L('Scarica', 'Download')}</a><button class="btn p" value="ok">${L('Chiudi', 'Close')}</button></div>`, { wide: true });
}

// File di una chiavetta o di un disco in AutoShare sul principale.
async function pageDisk(main, key, alive) {
  if (!(await ensureConnected())) return needServer(main);
  const { q } = parseHash();
  let path = q.get('path') || '';
  let vol = +(q.get('vol') || 0);
  const devs = S.devices.length ? S.devices : await srv('/devices');
  const d = devs.find((x) => x.key === key) || { key, name: key };
  const base = `/devices/${enc(key)}`;
  const cq = () => `client=${enc(S.me.name)}&vol=${vol}`;
  main.innerHTML = `<div class="head"><div><h1>${esc(d.name)}</h1><p class="sub" id="dk-sub">${L('File condivisi dal server', 'Files shared by the server')}</p></div>
      <div class="actions"><a class="btn" href="#/dispositivi">${L('Dispositivi', 'Devices')}</a><button class="btn p" type="button" id="dk-import">${L('Importa foto…', 'Import photos…')}</button><button class="btn rw" type="button" id="dk-backup">${L('Copia di sicurezza…', 'Backup…')}</button><button class="btn" type="button" id="dk-test" hidden>${L('Prova il disco…', 'Test the disk…')}</button><button class="btn danger" type="button" id="dk-eject" title="${L('Dopo si può staccare il disco dal server', 'Afterwards the disk can be unplugged from the server')}">${L('Rimozione sicura', 'Safe removal')}</button></div></div>
    <div id="dk-vols"></div>
    <div class="card disk">
      <div class="row wrap"><nav class="crumbs" id="dk-crumbs"></nav><span style="flex:1"></span>
        <span class="seg" id="dk-view" hidden><button type="button" data-v="l">${L('Elenco', 'List')}</button><button type="button" data-v="g">${L('Galleria', 'Gallery')}</button></span>
        <span class="rw"><label class="btn p">${L('Carica file…', 'Upload files…')}<input type="file" id="dk-up" multiple hidden></label>
        <button class="btn" type="button" id="dk-mkdir">${L('Nuova cartella', 'New folder')}</button></span>
        <button class="btn" type="button" id="dk-refresh">${L('Aggiorna', 'Refresh')}</button></div>
      <p class="meta" id="dk-msg"></p>
      <div id="dk-xfer" class="xfers"></div>
      <div class="row wrap selbar" id="dk-selbar" hidden><b id="dk-seln"></b><span style="flex:1"></span>
        <a class="btn p" id="dk-selzip" download>${L('Scarica come ZIP', 'Download as ZIP')}</a>
        <button class="btn" type="button" id="dk-selprint" hidden>${L('Stampa…', 'Print…')}</button>
        <button class="btn" type="button" id="dk-selgive" hidden title="${L('Il cliente le guarda sul tablet del negozio e sceglie', 'The customer sees them on the shop’s tablet and chooses')}">${L('A un cliente…', 'To a customer…')}</button>
        <button class="btn danger rw" type="button" id="dk-seldel">${L('Elimina', 'Delete')}</button>
        <button class="btn" type="button" id="dk-selall">${L('Seleziona tutto', 'Select all')}</button>
        <button class="btn" type="button" id="dk-selnone">${L('Deseleziona', 'Clear selection')}</button></div>
      <div id="dk-list" class="drop"><p class="meta">${L('Caricamento…', 'Loading…')}</p></div>
    </div>`;
  let info = { volumes: [], read_only: false };
  const feats = await features();
  const sel = new Set();
  const fileUrl = (rel, extra = '') => `/api/p/s${base}/file?${cq()}&path=${enc(rel)}${extra}`;
  // La data del file nell'indirizzo: la miniatura resta in memoria finché è valida.
  const from = { url: (n, extra) => fileUrl(join(n), extra), thumb: (f, level) => `/api/p/s${base}/thumb?${cq()}&path=${enc(join(f.name))}&level=${level}&t=${f.modified}` };
  let stopGal = null, entries = [];
  const zipUrl = (rels) => `/api/p/s${base}/zip?${cq()}&paths=${enc(rels.join('\n'))}`;
  async function drawVols() {
    try { info = await srv(`${base}/storage?client=${enc(S.me.name)}`); } catch (e) { $('#dk-vols').innerHTML = `<div class="notice">${esc(e.message)}</div>`; return; }
    if (!alive()) return;
    if (vol >= info.volumes.length) vol = 0;
    main.querySelectorAll('.rw').forEach((x) => (x.hidden = info.read_only));
    $('#dk-test').hidden = info.read_only || !info.volumes.length || !feats.includes('disktest');
    $('#dk-sub').innerHTML = esc(L('File condivisi dal server', 'Files shared by the server')) + (info.read_only ? ` · <span class="pill">${L('Sola lettura', 'Read-only')}</span>` : '');
    $('#dk-vols').innerHTML = `<div class="tiles">${info.volumes.map((v, i) => {
      const used = v.total ? Math.round(((v.total - v.free) / v.total) * 100) : 0;
      return `<button type="button" class="card tile vol ${i === vol ? 'sel' : ''}" data-vol="${i}"><div class="meta">${esc(v.label || L('Volume', 'Volume') + ' ' + (i + 1))} · ${esc(v.fs)}</div>
        <div class="big">${size(v.free)} ${L('liberi', 'free')}</div><div class="bar"><i style="width:${used}%" class="${used > 90 ? 'bad' : ''}"></i></div><div class="meta">${L('su', 'of')} ${size(v.total)}</div></button>`;
    }).join('')}</div>`;
    $('#dk-vols').querySelectorAll('[data-vol]').forEach((b) => (b.onclick = () => { vol = +b.dataset.vol; path = ''; drawVols(); draw(); }));
  }
  const go = (p) => { path = p; sel.clear(); history.replaceState(null, '', `#/disco/${enc(key)}?vol=${vol}&path=${enc(path)}`); draw(); };
  const join = (n) => (path ? path + '/' + n : n);
  async function draw() {
    const box = $('#dk-list');
    let l;
    try { l = await srv(`${base}/files?${cq()}&path=${enc(path)}`); } catch (e) { if (alive()) box.innerHTML = `<div class="empty">${esc(e.message)}</div>`; return; }
    if (!alive()) return;
    const parts = l.path ? l.path.split('/') : [];
    $('#dk-crumbs').innerHTML = [`<a href="#" data-go="">${esc((info.volumes[vol] || {}).label || d.name)}</a>`, ...parts.map((p, i) => `<a href="#" data-go="${esc(parts.slice(0, i + 1).join('/'))}">${esc(p)}</a>`)].join(' / ');
    $('#dk-crumbs').querySelectorAll('[data-go]').forEach((a) => (a.onclick = (e) => { e.preventDefault(); go(a.dataset.go); }));
    const ro = info.read_only;
    // Elenco o galleria: come l'ultima volta; senza scelta, galleria dove ci
    // sono soprattutto foto.
    const canGal = feats.includes('thumb') && l.entries.some((f) => !f.dir && isPhoto(f.name));
    const way = localStorage.getItem('lanusb-disk-view'), gal = canGal && (way ? way === 'g' : looksLikePhotos(l.entries));
    const vw = $('#dk-view');
    vw.hidden = !canGal;
    vw.querySelectorAll('button').forEach((b) => { b.classList.toggle('on', (b.dataset.v === 'g') === gal); b.onclick = () => { localStorage.setItem('lanusb-disk-view', b.dataset.v); draw(); }; });
    if (stopGal) { stopGal(); stopGal = null; }
    entries = l.entries;
    const names = new Set(l.entries.map((f) => f.name));
    for (const n of [...sel]) if (!names.has(n)) sel.delete(n);
    const zip = feats.includes('zip');
    if (gal) {
      stopGal = gallery(box, { entries: l.entries, sel, ...from, open: (n) => go(join(n)), changed: () => drawSel(l.entries) });
      drawSel(l.entries);
      return;
    }
    box.innerHTML = l.entries.length ? `<table><thead><tr><th class="chk">${zip || !ro ? `<input type="checkbox" id="dk-all" title="${L('Seleziona tutto', 'Select all')}">` : ''}</th><th></th><th></th></tr></thead><tbody>${l.entries.map((f) => `<tr>
        <td class="chk">${zip || !ro ? `<input type="checkbox" data-sel="${esc(f.name)}" ${sel.has(f.name) ? 'checked' : ''}>` : ''}</td>
        <td>${f.dir ? `<a href="#" class="name" data-open="${esc(f.name)}">📁 ${esc(f.name)}</a>` : previewKind(f.name) ? `<a href="#" class="name" data-view="${esc(f.name)}" title="${L('Anteprima', 'Preview')}">${fileIcon(f.name)} ${esc(f.name)}</a>` : `<span class="name">${fileIcon(f.name)} ${esc(f.name)}</span>`}
          <div class="meta">${f.dir ? L('Cartella', 'Folder') : size(f.size)} · ${new Date(f.modified * 1000).toLocaleString(LOC)}</div></td>
        <td><div class="actions">${f.dir ? (zip ? `<a class="btn" href="${zipUrl([join(f.name)])}" download="${esc(f.name)}.zip" title="${L('Scarica la cartella come un unico file ZIP', 'Download the folder as a single ZIP file')}">ZIP</a>` : '') : `<a class="btn p" href="${fileUrl(join(f.name))}" download="${esc(f.name)}">${L('Scarica', 'Download')}</a>`}
          ${ro ? '' : `<button class="btn" type="button" data-ren="${esc(f.name)}">${L('Rinomina', 'Rename')}</button><button class="btn danger" type="button" data-del="${esc(f.name)}" data-dir="${f.dir ? 1 : ''}">${L('Elimina', 'Delete')}</button>`}</div></td></tr>`).join('')}</tbody></table>`
      : `<div class="empty">${ro ? L('Cartella vuota.', 'Empty folder.') : L('Cartella vuota. Trascina qui i file da caricare.', 'Empty folder. Drag files here to upload them.')}</div>`;
    box.querySelectorAll('[data-sel]').forEach((c) => (c.onchange = () => { c.checked ? sel.add(c.dataset.sel) : sel.delete(c.dataset.sel); drawSel(l.entries); }));
    const all = $('#dk-all');
    if (all) {
      all.checked = l.entries.length > 0 && l.entries.every((f) => sel.has(f.name));
      all.onchange = () => { l.entries.forEach((f) => (all.checked ? sel.add(f.name) : sel.delete(f.name))); box.querySelectorAll('[data-sel]').forEach((c) => (c.checked = all.checked)); drawSel(l.entries); };
    }
    box.querySelectorAll('[data-view]').forEach((a) => (a.onclick = (e) => { e.preventDefault(); preview(a.dataset.view, fileUrl(join(a.dataset.view), '&inline=true'), fileUrl(join(a.dataset.view))); }));
    drawSel(l.entries);
    box.querySelectorAll('[data-open]').forEach((a) => (a.onclick = (e) => { e.preventDefault(); go(join(a.dataset.open)); }));
    box.querySelectorAll('[data-ren]').forEach((b) => (b.onclick = async () => {
      const n = (await typed(L('Nuovo nome:', 'New name:'), b.dataset.ren));
      if (!n || n === b.dataset.ren) return;
      await act(() => srv(`${base}/rename?${cq()}&path=${enc(join(b.dataset.ren))}&to=${enc(join(n))}`, { method: 'POST' }));
      draw();
    }));
    box.querySelectorAll('[data-del]').forEach((b) => (b.onclick = async () => {
      const dir = !!b.dataset.dir;
      if (!(await sure(dir ? L(`Eliminare la cartella ${b.dataset.del} con tutto quello che contiene? Il disco è condiviso: sparisce per tutti i client.`, `Delete the folder ${b.dataset.del} with everything in it? The disk is shared: it disappears for all clients.`)
        : L(`Eliminare ${b.dataset.del}? Il disco è condiviso: sparisce per tutti i client.`, `Delete ${b.dataset.del}? The disk is shared: it disappears for all clients.`)))) return;
      await act(() => srv(`${base}/file?${cq()}&path=${enc(join(b.dataset.del))}&recursive=${dir}`, { method: 'DELETE' }));
      draw(); drawVols();
    }));
  }
  // Selezione: ZIP di più file e cartelle insieme, eliminazione in blocco.
  function drawSel(entries) {
    const bar = $('#dk-selbar');
    if (!bar) return;
    bar.hidden = !sel.size;
    if (!sel.size) return;
    const files = entries.filter((f) => sel.has(f.name));
    const bytes = files.reduce((t, f) => t + (f.dir ? 0 : f.size), 0);
    $('#dk-seln').textContent = L(`${sel.size} selezionati`, `${sel.size} selected`) + (bytes ? ` · ${size(bytes)}${files.some((f) => f.dir) ? L(' più le cartelle', ' plus folders') : ''}` : '');
    $('#dk-selprint').hidden = !files.some((f) => !f.dir && isPhoto(f.name)); $('#dk-selgive').hidden = $('#dk-selprint').hidden || !feats.includes('guests');
    const z = $('#dk-selzip');
    z.hidden = !feats.includes('zip');
    z.href = zipUrl([...sel].map(join));
    z.download = `${(path.split('/').pop() || d.name).replace(/[\\/:*?"<>|]/g, '_')}.zip`;
  }
  $('#dk-backup').onclick = () => backupDialog(d, vol, info.volumes[vol]).then(() => { if (alive()) draw(); });
  $('#dk-import').onclick = () => importDialog(d);
  $('#dk-test').onclick = () => diskTestDialog(d, vol, info.volumes[vol]).then(() => { if (alive()) draw(); });
  $('#dk-selprint').onclick = () => printFromDisk(entries.filter((f) => sel.has(f.name) && isPhoto(f.name)), { ...from, bar: (t) => { const b = $('#dk-selprint'); if (b) { b.disabled = !!t; b.textContent = t || L('Stampa…', 'Print…'); } } }).catch((e) => toast(e.message, true));
  $('#dk-selgive').onclick = () => giveFromDisk(entries.filter((f) => sel.has(f.name) && isPhoto(f.name)), { ...from, bar: (t) => { const b = $('#dk-selgive'); if (b) { b.disabled = !!t; b.textContent = t || L('A un cliente…', 'To a customer…'); } } }).catch((e) => toast(e.message, true));
  $('#dk-selall').onclick = () => { entries.forEach((f) => sel.add(f.name)); draw(); };
  $('#dk-selnone').onclick = () => { sel.clear(); draw(); };
  $('#dk-seldel').onclick = async () => {
    const list = [...sel];
    if (!(await sure(L(`Eliminare ${list.length} elementi (le cartelle con tutto il contenuto)? Il disco è condiviso: spariscono per tutti i client.`, `Delete ${list.length} items (folders with all their content)? The disk is shared: they disappear for all clients.`)))) return;
    for (const n of list) {
      const r = await act(() => srv(`${base}/file?${cq()}&path=${enc(join(n))}&recursive=true`, { method: 'DELETE' }));
      if (r === null) break;
      sel.delete(n);
    }
    draw(); drawVols();
  };

  // Coda dei caricamenti: un file alla volta, a blocchi (si vede
  // l'avanzamento, si riprende se la rete cade, la finestra LanUSB comprime
  // i blocchi quando conviene).
  const queue = [];
  let running = false;
  const busy = () => queue.some((x) => x.state === 'queued' || x.state === 'sending');
  function drawQueue() {
    const box = $('#dk-xfer');
    if (!box || !alive()) return;
    const now = performance.now();
    box.innerHTML = queue.map((x, i) => {
      const pct = x.f.size ? Math.floor((x.sent / x.f.size) * 100) : 100;
      const secs = (now - (x.t0 || now)) / 1000;
      const speed = secs > 0.5 ? (x.sent - x.from) / secs : 0;
      const eta = speed > 0 ? (x.f.size - x.sent) / speed : 0;
      const saved = x.raw > 0 && x.wire < x.raw ? Math.min(99, Math.round((1 - x.wire / x.raw) * 100)) : 0;
      const st = { queued: L('in coda', 'queued'), sending: '', paused: L('in pausa', 'paused'), done: L('caricato', 'uploaded'), failed: L('non riuscito', 'failed'), cancelled: L('annullato', 'cancelled') }[x.state];
      const parts = [`${size(x.sent)} ${L('di', 'of')} ${size(x.f.size)}`];
      if (x.state === 'sending' && speed) parts.push(`${size(speed)}/s`, `${L('ancora', 'left')} ${clock(eta)}`);
      if (saved >= 5) parts.push(L(`compressione −${saved}%`, `compression −${saved}%`));
      if (st) parts.push(st);
      const btn = (a, t, c = '') => `<button class="btn ${c}" type="button" data-x="${a}" data-i="${i}">${t}</button>`;
      const acts = x.state === 'sending' || x.state === 'queued' ? btn('pause', L('Pausa', 'Pause')) + btn('cancel', L('Annulla', 'Cancel'), 'danger')
        : x.state === 'paused' || x.state === 'failed' ? btn('resume', L('Riprendi', 'Resume'), 'p') + btn('cancel', L('Annulla', 'Cancel'), 'danger')
        : btn('hide', '×');
      return `<div class="xfer ${x.state}"><div class="row"><span class="name" style="flex:1">⬆ ${esc(x.dest)}</span><span class="meta">${parts.join(' · ')}</span><span class="actions">${acts}</span></div>
        <div class="bar"><i style="width:${pct}%" class="${x.state === 'failed' ? 'bad' : ''}"></i></div>${x.err ? `<div class="meta"><span class="bad">${esc(x.err)}</span></div>` : ''}</div>`;
    }).join('');
    box.querySelectorAll('[data-x]').forEach((b) => (b.onclick = () => control(queue[+b.dataset.i], b.dataset.x)));
  }
  async function control(x, what) {
    if (what === 'hide') { queue.splice(queue.indexOf(x), 1); return drawQueue(); }
    if (what === 'resume') { x.state = 'queued'; x.err = ''; pump(); return drawQueue(); }
    const was = x.state;
    x.state = what === 'pause' ? 'paused' : 'cancelled';
    if (x.ctl) x.ctl.abort();
    if (what === 'cancel' && was !== 'queued') await srv(`${base}/file?${cq()}&path=${enc(x.dest + '.lanusb-part')}`, { method: 'DELETE' }).catch(() => {});
    drawQueue();
  }
  async function partHave(x) {
    try { return (await srv(`${base}/file/part?${cq()}&path=${enc(x.dest)}`, { fresh: true })).have || 0; } catch (_) { return 0; }
  }
  async function sendOne(x) {
    x.ctl = new AbortController();
    x.t0 = performance.now();
    if (!feats.includes('chunks')) {
      // Server meno recente: tutto in una volta.
      await fetchApi(`/api/p/s${base}/file?${cq()}&path=${enc(x.dest)}`, { method: 'PUT', body: x.f, headers: { 'content-type': 'application/octet-stream' }, signal: x.ctl.signal });
      x.sent = x.raw = x.wire = x.f.size;
      return;
    }
    let off = Math.min(await partHave(x), x.f.size);
    x.sent = x.from = off;
    let tries = 0;
    for (;;) {
      const end = Math.min(off + UP_CHUNK, x.f.size), last = end === x.f.size;
      let r;
      try {
        r = await fetch(`/api/p/s${base}/file?${cq()}&path=${enc(x.dest)}&offset=${off}&size=${x.f.size}${last ? '&done=true' : ''}`, { method: 'PUT', body: x.f.slice(off, end), headers: { 'content-type': 'application/octet-stream' }, signal: x.ctl.signal, credentials: 'same-origin' });
      } catch (e) {
        if (e.name === 'AbortError') throw e;
        r = null;
      }
      if (r && r.ok) {
        x.raw += end - off;
        x.wire += +(r.headers.get('x-lanusb-wire') || end - off);
        off = end; x.sent = off; tries = 0;
        drawQueue();
        if (last) return;
        continue;
      }
      // Errori definitivi (spazio, permessi…): niente nuovi tentativi.
      if (r && r.status !== 409 && (r.status < 500 || r.status === 507)) {
        let m = r.statusText;
        try { m = (await r.json()).error || m; } catch (_) {}
        throw new Error(m);
      }
      if (++tries > 6) throw new Error(L('la rete continua a cadere: riprova più tardi', 'the network keeps dropping: try again later'));
      if (r === null || r.status !== 409) await new Promise((ok) => setTimeout(ok, Math.min(1000 * 2 ** tries, 15000)));
      if (x.ctl.signal.aborted) throw new DOMException('', 'AbortError');
      off = Math.min(await partHave(x), x.f.size);
      x.sent = off;
    }
  }
  async function pump() {
    if (running) return;
    running = true;
    const tick = setInterval(drawQueue, 700);
    try {
      for (let x; (x = queue.find((y) => y.state === 'queued')); ) {
        x.state = 'sending';
        drawQueue();
        try {
          await sendOne(x);
          x.state = 'done';
          if (alive()) { draw(); drawVols(); }
        } catch (e) {
          if (e.name !== 'AbortError') { x.state = 'failed'; x.err = e.message; }
        }
        drawQueue();
      }
    } finally {
      clearInterval(tick);
      running = false;
    }
    const ok = queue.filter((y) => y.state === 'done').length;
    if (ok && !busy()) toast(L(`${ok} file caricati`, `${ok} files uploaded`));
  }
  function upload(files) {
    for (const f of files) queue.push({ f, dest: join(fixName(f.name)), state: 'queued', sent: 0, from: 0, raw: 0, wire: 0, err: '' });
    drawQueue();
    pump();
  }
  window.onbeforeunload = () => (busy() ? L('Caricamenti in corso', 'Uploads in progress') : undefined);
  $('#dk-up').onchange = (e) => { upload([...e.target.files]); e.target.value = ''; };
  const drop = $('#dk-list');
  drop.ondragover = (e) => { if (info.read_only) return; e.preventDefault(); drop.classList.add('over'); };
  drop.ondragleave = () => drop.classList.remove('over');
  drop.ondrop = (e) => { e.preventDefault(); drop.classList.remove('over'); if (!info.read_only) upload([...e.dataTransfer.files]); };
  $('#dk-mkdir').onclick = async () => {
    const n = (await typed(L('Nome della nuova cartella:', 'Name of the new folder:')));
    if (!n) return;
    await act(() => srv(`${base}/mkdir?${cq()}&path=${enc(join(n))}`, { method: 'POST' }));
    draw();
  };
  $('#dk-refresh').onclick = () => { drawVols(); draw(); };
  $('#dk-eject').onclick = async () => {
    if (!(await sure(L(`Rimozione sicura di ${d.name}: i dati vengono scritti e il disco smontato sul server. I client non vedranno più i file finché non lo si ricollega. Continuare?`, `Safe removal of ${d.name}: data is written and the disk unmounted on the server. Clients will not see the files until it is plugged in again. Continue?`)))) return;
    const r = await act(() => srv(`${base}/eject?client=${enc(S.me.name)}`, { method: 'POST' }));
    if (r) { toast(L(`${d.name}: si può staccare dal server`, `${d.name}: it can be unplugged from the server`)); location.hash = '#/dispositivi'; }
  };
  await drawVols();
  await draw();
  every(5000, () => { if (!document.hidden && !$('#dlg').open && !busy()) { drawVols(); draw(); } });
}

// ------------------------------------------------------------ programmi

async function pageApps(main, _arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  const apps = await srv(`/apps?client=${enc(S.me.name)}`);
  if (!alive()) return;
  main.innerHTML = `<div class="head"><div><h1>${L('Programmi', 'Programs')}</h1><p class="sub">${L(`Programmi di ${esc(S.current.name)} da usare da qui: la finestra arriva su questo PC, mouse e tastiera tornano al server.`, `Programs of ${esc(S.current.name)} to use from here: the window comes to this PC, mouse and keyboard go back to the server.`)}</p></div></div>
    ${apps.length ? '<div class="grid">' + apps.map((a) => `<div class="card"><div class="row"><div class="ico">${a.has_icon ? `<img alt="" src="/api/p/s/apps/${enc(a.id)}/icon">` : icon('other')}</div>
      <div style="flex:1;min-width:0"><div class="name">${esc(a.name)}</div><div class="meta">${L('per', 'for')} ${esc(a.device_name)}</div></div></div>
      <div class="actions"><a class="btn p" href="#/app/${enc(a.id)}">${L('Apri', 'Open')}</a></div></div>`).join('') + '</div>'
      : `<div class="empty">${L('Il server non offre programmi a questo client. Si aggiungono nelle impostazioni del dispositivo sul server.', 'The server offers no programs to this client. They are added in the device settings on the server.')}</div>`}`;
}

// ------------------------------------------------------------ App remota dal vivo

// Un programma remoto si apre fuori da LanUSB: una finestra a sé per ogni
// sua finestra (la principale tiene il collegamento, le altre la seguono).
async function openFloat(id) {
  await call('/api/float', { method: 'POST', json: { page: `float/${enc(id)}/main`, w: 1024, h: 720 } });
}

async function pageViewer(main, id) {
  try {
    await openFloat(id);
    toast(L('Programma aperto in una finestra a sé', 'Program opened in its own window'));
  } catch (e) {
    toast(e.message, true);
  }
  location.hash = '#/programmi';
}

async function pageFloat(main, arg) {
  const [id, win] = arg.split('/');
  document.body.classList.add('float');
  if (!(await ensureConnected())) return needServer(main);
  const isMain = win === 'main';
  main.innerHTML = `<div class="viewer">
    ${isMain ? `<div class="vbar"><span class="title" id="v-title">${L('Apertura…', 'Opening…')}</span><span class="pill" id="v-ctl"></span><span class="meta" id="v-who"></span>
      <button class="btn" type="button" id="v-take">${L('Prendi il comando', 'Take control')}</button>
      <button class="btn" type="button" id="v-files" title="${L('Cartella di scambio con il programma', 'Exchange folder with the program')}">${L('File…', 'Files…')}</button></div>
    <div class="notice" id="v-notice" hidden></div>` : ''}
    <div class="stage" id="v-stage" tabindex="0"><canvas id="v-canvas" width="640" height="400"></canvas><div class="msg" id="v-msg">${isMain ? L('Collegamento al server…', 'Connecting to the server…') : ''}</div></div></div>`;
  S.viewer = isMain ? new FloatHost(id) : new FloatView(id, Number(win));
  if (isMain) $('#v-files').onclick = () => filesDialog();
}

// Cartella di scambio sul principale: i file caricati da qui si aprono nel
// programma remoto, quelli salvati dal programma si scaricano qui.
const size = (n) => UNIT((n < 1024 ? `${n} B` : n < 1048576 ? `${(n / 1024).toFixed(0)} KB` : n < 1073741824 ? `${(n / 1048576).toFixed(1)} MB` : `${(n / 1073741824).toFixed(2)} GB`).replace('.', DOT));
async function filesDialog() {
  const base = `/exchange`;
  const q = `?client=${enc(S.me.name)}`;
  async function draw() {
    const box = $('#xf');
    if (!box) return;
    let l;
    try { l = await srv(base + q); } catch (e) { box.innerHTML = `<div class="empty">${esc(e.message)}</div>`; return; }
    $('#xf-path').textContent = l.path;
    box.innerHTML = l.files.length ? `<table><tbody>${l.files.map((f) => `<tr><td><b>${esc(f.name)}</b><div class="meta">${size(f.size)} · ${new Date(f.modified * 1000).toLocaleString(LOC)}</div></td>
      <td><div class="actions"><a class="btn p" href="/api/p/s${base}/${enc(f.name)}${q}" download="${esc(f.name)}">${L('Scarica', 'Download')}</a><button class="btn danger" type="button" data-xdel="${esc(f.name)}">${L('Elimina', 'Delete')}</button></div></td></tr>`).join('')}</tbody></table>`
      : `<div class="empty">${L('Cartella vuota. Carica qui i file da aprire nel programma, oppure salva dal programma in questa cartella.', 'Empty folder. Upload here the files to open in the program, or save from the program into this folder.')}</div>`;
    box.querySelectorAll('[data-xdel]').forEach((b) => (b.onclick = async () => {
      if (!(await sure(L(`Eliminare ${b.dataset.xdel} dal server?`, `Delete ${b.dataset.xdel} from the server?`)))) return;
      await act(() => srv(`${base}/${enc(b.dataset.xdel)}${q}`, { method: 'DELETE' }));
      draw();
    }));
  }
  const p = dialog(`<h3>${L('File con il programma', 'Files with the program')}</h3>
    <p class="meta">${L('Nel programma apri e salva in questa cartella del server:', 'In the program, open and save in this folder of the server:')}</p>
    <div class="code small" id="xf-path">…</div>
    <div class="actions"><label class="btn p">${L('Carica file…', 'Upload files…')}<input type="file" id="xf-up" multiple hidden></label><button class="btn" type="button" id="xf-refresh">${L('Aggiorna', 'Refresh')}</button></div>
    <p class="meta" id="xf-msg"></p>
    <div id="xf"><p class="meta">${L('Caricamento…', 'Loading…')}</p></div>
    <div class="dlg-actions"><button class="btn" value="">${L('Chiudi', 'Close')}</button></div>`, { wide: true });
  $('#xf-refresh').onclick = draw;
  $('#xf-up').onchange = async (e) => {
    const files = [...e.target.files];
    for (const [i, f] of files.entries()) {
      $('#xf-msg').textContent = L(`Invio ${f.name} (${i + 1} di ${files.length})…`, `Sending ${f.name} (${i + 1} of ${files.length})…`);
      const r = await act(() => srv(`${base}/${enc(fixName(f.name))}${q}`, { method: 'PUT', body: f, headers: { 'content-type': 'application/octet-stream' } }));
      if (!r) break;
    }
    $('#xf-msg').textContent = '';
    e.target.value = '';
    draw();
  };
  const t = setInterval(draw, 3000);
  draw();
  await p;
  clearInterval(t);
  if (S.viewer) S.viewer.stage.focus();
}

// Immagine di una finestra: con più finestre i primi 8 byte sono il suo
// numero; un JPEG puro (FF D8) è la finestra principale (numero 0). Con il
// bit più alto del numero è una zona cambiata (dalla 0.3.9): seguono x e y
// (2 byte ciascuno) e il JPEG della zona, da disegnare sopra.
async function splitFrame(blob) {
  const head = new Uint8Array(await blob.slice(0, 12).arrayBuffer());
  if (head.length < 8 || (head[0] === 0xff && head[1] === 0xd8)) return [0, blob, null];
  const dv = new DataView(head.buffer);
  if (head[0] & 0x80 && head.length >= 12) {
    const id = dv.getBigUint64(0) & 0x7fffffffffffffffn;
    return [Number(id), blob.slice(12, blob.size, 'image/jpeg'), { x: dv.getUint16(8), y: dv.getUint16(10) }];
  }
  return [Number(dv.getBigUint64(0)), blob.slice(8, blob.size, 'image/jpeg'), null];
}

// Una finestra del programma remoto con i suoi menu e tendine disegnati
// sopra. Riceve immagini ed elenco dalla finestra principale (canale del
// browser) e le manda mouse e tastiera.
class FloatView {
  constructor(app, win) {
    this.app = app;
    this.win = win;
    this.windows = [];
    this.state = null;
    // Immagine attuale di ogni finestra: le zone cambiate si disegnano sopra.
    this.surfaces = new Map();
    this.decode = Promise.resolve();
    this.asked = 0;
    this.canvas = $('#v-canvas');
    this.ctx = this.canvas.getContext('2d');
    this.stage = $('#v-stage');
    this.sized = '';
    this.closing = false;
    this.bc = new BroadcastChannel(`lanusb-app-${app}`);
    this.bc.onmessage = (e) => this.onBus(e.data);
    this.bind();
    if (this.win) this.bus({ t: 'hello', win: this.win });
  }

  bus(m) { try { this.bc.postMessage(m); } catch (_) {} }

  onBus(m) {
    if (m.t === 'list') this.onList(m.windows, m.state);
    else if (m.t === 'frame' && this.mine(m.win)) this.onImage(m.win, m.blob, m.patch);
    else if (m.t === 'gone' && m.win === this.win) { this.closing = true; window.close(); }
    else if (m.t === 'end') { this.closing = true; window.close(); }
  }

  // Finestra disegnata qui: questa e i popup che nascono da lei.
  mine(id) {
    if (id === this.win) return true;
    const w = this.windows.find((x) => x.id === id);
    return !!(w && w.overlay && w.parent === this.win);
  }

  base() {
    return this.windows.find((x) => x.id === this.win) || (this.state && { id: 0, x: 0, y: 0, w: this.state.w, h: this.state.h, title: this.state.title });
  }

  onList(windows, state) {
    this.windows = windows || [];
    if (state) this.state = state;
    const b = this.base();
    if (!b || !b.w) return;
    if (b.title) document.title = `${b.title} · LanUSB`;
    for (const id of [...this.surfaces.keys()]) if (!this.mine(id)) this.surfaces.delete(id);
    this.fit(b);
    this.paint();
  }

  // Pixel veri: la finestra sul client è grande quanto quella sul server.
  fit(b) {
    if (this.canvas.width !== b.w || this.canvas.height !== b.h) { this.canvas.width = b.w; this.canvas.height = b.h; }
    const dpr = window.devicePixelRatio || 1;
    const key = `${b.w}x${b.h}`;
    if (this.sized !== key) {
      this.sized = key;
      const bar = this.stage.getBoundingClientRect().top;
      const cw = Math.min(b.w / dpr, screen.availWidth - 40), ch = Math.min(b.h / dpr, screen.availHeight - 80 - bar);
      try { window.resizeTo(Math.round(cw + (window.outerWidth - window.innerWidth)), Math.round(ch + bar + (window.outerHeight - window.innerHeight))); } catch (_) {}
    }
    const s = Math.min(this.stage.clientWidth / (b.w / dpr), this.stage.clientHeight / (b.h / dpr), 1) || 1;
    this.canvas.style.width = `${Math.floor((b.w / dpr) * s)}px`;
    this.canvas.style.height = `${Math.floor((b.h / dpr) * s)}px`;
  }

  // Le immagini si applicano nell'ordine di arrivo: una zona va sopra
  // l'immagine che la precede.
  onImage(id, blob, patch) {
    const bmp = createImageBitmap(blob);
    this.decode = this.decode.then(async () => {
      let img;
      try { img = await bmp; } catch (_) { return; }
      let sf = this.surfaces.get(id);
      if (patch) {
        // Zona senza l'immagine sotto (appena aperta, immagini perse): si
        // chiede un'immagine intera.
        if (!sf) { img.close && img.close(); this.ask(); return; }
      } else if (!sf || sf.width !== img.width || sf.height !== img.height) {
        sf = document.createElement('canvas');
        sf.width = img.width;
        sf.height = img.height;
        this.surfaces.set(id, sf);
      }
      sf.getContext('2d').drawImage(img, patch ? patch.x : 0, patch ? patch.y : 0);
      img.close && img.close();
      if (!this.windows.length && id === 0 && (this.canvas.width !== sf.width || this.canvas.height !== sf.height)) this.fit({ w: sf.width, h: sf.height });
      this.paint();
    });
  }

  ask() {
    if (Date.now() - this.asked < 500) return;
    this.asked = Date.now();
    this.sendInput({ t: 'refresh' });
  }

  paint() {
    if (this.raf) return;
    this.raf = requestAnimationFrame(() => {
      this.raf = 0;
      const b = this.base() || { x: 0, y: 0 };
      const img = this.surfaces.get(this.win);
      if (img) this.ctx.drawImage(img, 0, 0, this.canvas.width, this.canvas.height);
      // Menu e tendine sopra, nell'ordine dell'elenco (l'ultimo in cima).
      for (const o of this.windows) {
        if (!o.overlay || o.parent !== this.win) continue;
        const oi = this.surfaces.get(o.id);
        if (oi) this.ctx.drawImage(oi, o.x - b.x, o.y - b.y, o.w, o.h);
      }
    });
  }

  // Punto sotto il mouse: finestra (popup in cima o questa) e coordinate al suo interno (0..1).
  target(e) {
    const r = this.canvas.getBoundingClientRect();
    const px = ((e.clientX - r.left) / r.width) * this.canvas.width, py = ((e.clientY - r.top) / r.height) * this.canvas.height;
    const b = this.base() || { x: 0, y: 0 };
    const tops = this.windows.filter((o) => o.overlay && o.parent === this.win && this.surfaces.has(o.id));
    for (let i = tops.length - 1; i >= 0; i--) {
      const o = tops[i], ox = px - (o.x - b.x), oy = py - (o.y - b.y);
      if (ox >= 0 && oy >= 0 && ox < o.w && oy < o.h) return { win: o.id, x: ox / o.w, y: oy / o.h };
    }
    const clamp = (v) => Math.min(1, Math.max(0, v));
    return { win: this.win, x: clamp(px / this.canvas.width), y: clamp(py / this.canvas.height) };
  }

  // Al server: con il numero della finestra (0 = modo di prima, senza).
  input(m, win) {
    if (win) m.win = win;
    this.sendInput(m);
  }

  sendInput(m) { this.bus({ t: 'input', m }); }

  bind() {
    const c = this.canvas;
    c.addEventListener('contextmenu', (e) => e.preventDefault());
    c.addEventListener('pointerdown', (e) => {
      this.stage.focus();
      c.setPointerCapture(e.pointerId);
      // Nessuno comanda: il primo clic prende il comando.
      if (this.state && !this.state.controller) this.sendInput({ t: 'take' });
      const t = this.target(e);
      this.held = t.win;
      this.input({ t: 'down', b: e.button, x: t.x, y: t.y }, t.win);
      e.preventDefault();
    });
    const at = (e) => {
      const t = this.target(e);
      // Durante un trascinamento si resta sulla finestra del clic.
      if (this.held !== undefined && t.win !== this.held) {
        const r = this.canvas.getBoundingClientRect();
        return { win: this.win, x: (e.clientX - r.left) / r.width, y: (e.clientY - r.top) / r.height };
      }
      return t;
    };
    c.addEventListener('pointerup', (e) => { const t = at(e); this.held = undefined; this.input({ t: 'up', b: e.button, x: t.x, y: t.y }, t.win); e.preventDefault(); });
    c.addEventListener('pointermove', (e) => {
      // Al massimo ~30 movimenti al secondo, l'ultimo arriva sempre.
      this.lastPos = at(e);
      if (this.moveTimer) return;
      this.moveTimer = setTimeout(() => { this.moveTimer = null; const t = this.lastPos; this.input({ t: 'move', x: t.x, y: t.y }, t.win); }, 33);
    });
    c.addEventListener('wheel', (e) => {
      e.preventDefault();
      const steps = Math.sign(e.deltaY) * Math.max(1, Math.round(Math.abs(e.deltaY) / 100));
      const t = this.target(e);
      if (steps) this.input({ t: 'wheel', dy: steps, x: t.x, y: t.y }, t.win);
    }, { passive: false });
    this.onKey = (e) => {
      if (document.activeElement !== this.stage || $('#dlg').open) return;
      const printable = e.key.length === 1 && (!(e.ctrlKey || e.metaKey) || (e.ctrlKey && e.altKey));
      e.preventDefault();
      if (printable) {
        if (e.type === 'keydown') this.input({ t: 'text', text: e.key }, this.win);
        return;
      }
      this.input({ t: 'key', code: e.code, down: e.type === 'keydown' }, this.win);
    };
    window.addEventListener('keydown', this.onKey, true);
    window.addEventListener('keyup', this.onKey, true);
    this.ro = new ResizeObserver(() => { const b = this.base(); if (b && b.w) this.fit(b); });
    this.ro.observe(this.stage);
    // Chiusa dall'utente: si chiude anche sul server (come con la X).
    window.addEventListener('pagehide', () => { if (!this.closing && !this.host && this.win) this.sendInput({ t: 'close', win: this.win }); });
    this.stage.focus();
  }

  close() {}
}

// Finestra principale: tiene il collegamento con il server, apre una
// finestra a sé per ogni altra finestra del programma e le passa immagini
// ed elenco.
class FloatHost extends FloatView {
  constructor(app) {
    super(app, 0);
    this.host = true;
    this.autoClose = parseHash().q.get('close') === '1';
    this.opened = new Set();
    this.closed = false;
    this.connect();
    $('#v-take').onclick = () => this.send({ t: this.state && this.state.you ? 'release' : 'take' });
    window.addEventListener('pagehide', () => { this.closed = true; this.bus({ t: 'end' }); try { this.ws.close(); } catch (_) {} });
  }

  connect() {
    const proto = location.protocol === 'https:' ? 'wss' : 'ws';
    this.ws = new WebSocket(`${proto}://${location.host}/ws/s/apps/${enc(this.app)}/view?client=${enc(S.me.name)}&multi=1&patches=1`);
    this.ws.binaryType = 'blob';
    this.error = '';
    this.ws.onmessage = (e) => {
      if (typeof e.data !== 'string') return this.onFrame(e.data);
      const m = JSON.parse(e.data);
      // Il principale non si raggiunge: il motivo arriva da LanUSB di questo PC.
      if (m.t === 'error') { this.error = m.msg; this.msg(m.msg); return; }
      this.onState(m);
    };
    this.ws.onclose = () => {
      if (this.closed) return;
      const wait = this.error ? 5000 : 2000;
      this.msg(this.error ? `${this.error} · ${L('nuovo tentativo tra poco…', 'trying again shortly…')}` : L('Collegamento interrotto: nuovo tentativo…', 'Connection lost: trying again…'));
      setTimeout(() => !this.closed && this.connect(), wait);
    };
  }

  send(m) { if (this.ws && this.ws.readyState === 1) this.ws.send(JSON.stringify(m)); }
  sendInput(m) { this.send(m); }
  msg(t) { const m = $('#v-msg'); if (m) m.textContent = t; }

  onBus(m) {
    if (m.t === 'input') this.send(m.m);
    else if (m.t === 'hello') this.bus({ t: 'list', windows: this.windows, state: this.state });
  }

  onState(m) {
    if (m.t !== 'state') return;
    const windows = m.windows || [];
    // La principale è la prima dell'elenco (0 con un server che ne manda una sola).
    this.win = windows.length ? windows[0].id : 0;
    this.onList(windows, m);
    if (!windows.length && m.w && m.h) this.fit({ w: m.w, h: m.h });
    this.bus({ t: 'list', windows, state: m });
    this.follow(windows);
    if (m.title) $('#v-title').textContent = m.title;
    const ctl = $('#v-ctl');
    ctl.className = 'pill ' + (m.you ? 'ok' : m.controller ? 'warn' : '');
    ctl.textContent = m.you ? L('Comandi tu', 'You are in control') : m.controller ? L(`Comanda ${m.controller}`, `${m.controller} is in control`) : L('Nessuno comanda', 'Nobody in control');
    $('#v-who').textContent = m.viewers.length > 1 ? `${L('Guardano', 'Watching')}: ${m.viewers.join(', ')}` : '';
    $('#v-take').textContent = m.you ? L('Lascia il comando', 'Give up control') : L('Prendi il comando', 'Take control');
    const n = $('#v-notice');
    n.hidden = !m.notice;
    n.textContent = m.notice || '';
    if (windows.length || m.host.state === 'running') this.seen = true;
    // Aperta per una sola cosa («Stampa immagini»): chiusa sul server, si chiude anche qui.
    if (this.autoClose && this.seen && m.host.state === 'failed') { this.closed = true; this.bus({ t: 'end' }); window.close(); return; }
    if (m.host.state === 'failed') this.msg(m.host.msg);
    else if (m.host.state === 'starting') this.msg(L('Apertura del programma sul server…', 'Opening the program on the server…'));
    else if (!m.you && m.controller) this.msg(L(`Comanda ${m.controller}: puoi prendere il comando quando smette di usarlo.`, `${m.controller} is in control: you can take over when they stop using it.`));
    else this.msg('');
  }

  // Una finestra a sé per ogni finestra vera del programma, nella stessa
  // posizione rispetto alla principale; si chiude quando sparisce.
  follow(windows) {
    const main = windows[0];
    const live = new Set();
    const dpr = window.devicePixelRatio || 1;
    for (const w of windows.slice(1)) {
      if (w.overlay) continue;
      live.add(w.id);
      if (this.opened.has(w.id)) continue;
      this.opened.add(w.id);
      const x = Math.round(window.screenX + (w.x - main.x) / dpr), y = Math.round(window.screenY + (w.y - main.y) / dpr);
      call('/api/float', { method: 'POST', json: { page: `float/${enc(this.app)}/${w.id}`, w: Math.round(w.w / dpr) + 16, h: Math.round(w.h / dpr) + 40, x, y } }).catch(() => this.opened.delete(w.id));
    }
    for (const id of [...this.opened]) if (!live.has(id)) { this.opened.delete(id); this.bus({ t: 'gone', win: id }); }
  }

  // Nell'ordine di arrivo anche se leggere l'intestazione è asincrono.
  onFrame(blob) {
    this.split = (this.split || Promise.resolve()).then(() => splitFrame(blob)).then(([id, jpeg, patch]) => {
      if (this.mine(id)) this.onImage(id, jpeg, patch);
      else this.bus({ t: 'frame', win: id, blob: jpeg, patch });
    }, () => {});
  }

  close() {
    this.closed = true;
    try { this.ws.close(); } catch (_) {}
  }
}

// ------------------------------------------------------------ attività e code

const JOB_STATE = { queued: [L('In coda', 'Queued'), ''], waiting_confirm: [L("Tocca a te: posiziona l'originale", 'Your turn: place the original'), 'warn'], running: [L('In corso', 'Running'), 'blue'], done: [L('Fatto', 'Done'), 'ok'], failed: [L('Non riuscito', 'Failed'), 'bad'], cancelled: [L('Annullato', 'Cancelled'), ''] };

// File condivisi del server con i telefoni e le altre postazioni (dalla 0.4).
async function pageShared(main, arg, alive) {
  if (arg === 'mouse') { location.replace('#/mouse'); return; }
  if (!(await ensureConnected())) return needServer(main);
  main.innerHTML = `<div class="head"><div><h1>${L('Condivisi', 'Shared')}</h1><p class="sub">${L('Quello che passa tra i tuoi PC e i telefoni.', 'What goes between your PCs and phones.')}</p></div><div class="actions"><a class="btn" id="sh-guests" href="#/clienti">📷 ${L('Foto dei clienti…', 'Customers’ photos…')}</a></div></div>
    <div id="sd"></div><div id="cb"></div>
    <div class="head sub-h"><div><h2>${L('File in comune', 'Common files')}</h2><p class="sub">${L(`Su ${esc(S.current.name)}: li vedono tutti i PC e i telefoni autorizzati.`, `On ${esc(S.current.name)}: every authorised PC and phone sees them.`)}</p></div>
    <div class="btns"><label class="btn p">${L('Carica file…', 'Upload files…')}<input type="file" id="sh-pick" multiple hidden></label></div></div>
    <div id="sh-up"></div><div id="sh-list"><div class="empty">…</div></div>`;
  // Dagli Strumenti si arriva dritti al riquadro.
  Promise.allSettled([clipBox($('#cb'), alive)]).then(() => { if (arg === 'appunti' && alive()) $('#cb').scrollIntoView({ block: 'start', behavior: fxCalm() ? 'auto' : 'smooth' }); });
  const drawSend = await sendBox($('#sd'), alive);
  if (!alive()) return;
  const url = (n) => '/m/files/' + enc(n);
  async function draw() {
    let r;
    try { r = await srv('/m/files', { fresh: true }); } catch (e) {
      if (!alive()) return;
      const old = /404|not found/i.test(e.message);
      $('#sh-list').innerHTML = `<div class="empty">${old ? L('Il server va aggiornato a LanUSB 0.4 per i file condivisi.', 'The server needs LanUSB 0.4 for shared files.') : esc(e.message)}</div>`;
      return;
    }
    if (!alive()) return;
    $('#sh-list').innerHTML = r.files.length ? `<table><thead><tr><th>${L('Nome', 'Name')}</th><th>${L('Dimensione', 'Size')}</th><th>${L('Modificato', 'Modified')}</th><th></th></tr></thead><tbody>${r.files.map((f) => `<tr><td><b>${esc(f.name)}</b></td><td class="meta">${size(f.size)}</td><td class="meta">${new Date(f.modified * 1000).toLocaleString(LOC)}</td>
      <td><div class="actions"><a class="btn p" href="/api/p/s${url(f.name)}" download="${esc(f.name)}">${L('Scarica', 'Download')}</a><button class="btn danger" type="button" data-del="${esc(f.name)}">${L('Elimina', 'Delete')}</button></div></td></tr>`).join('')}</tbody></table>
      ${r.free != null ? `<p class="meta">${L('Spazio libero sul server:', 'Free space on the server:')} ${size(r.free)}</p>` : ''}`
      : `<div class="empty">${L('Ancora nessun file. Caricane uno o mandalo dal telefono.', 'No files yet. Upload one or send it from a phone.')}</div>`;
    $('#sh-list').querySelectorAll('[data-del]').forEach((b) => (b.onclick = async () => {
      if (!(await sure(L(`Eliminare «${b.dataset.del}» per tutti?`, `Delete “${b.dataset.del}” for everyone?`)))) return;
      await act(() => srv(url(b.dataset.del), { method: 'DELETE' }), L('File eliminato', 'File deleted'));
      draw();
    }));
  }
  async function send(f) {
    const row = document.createElement('div');
    row.className = 'xfer';
    row.innerHTML = `<div class="row"><span class="name" style="flex:1">⬆ ${esc(f.name)}</span><span class="meta" data-st></span></div><div class="bar"><i style="width:0%"></i></div>`;
    $('#sh-up').prepend(row);
    const bar = row.querySelector('.bar > i'), st = row.querySelector('[data-st]');
    const CH = 16 << 20, t0 = performance.now();
    let off = 0, tries = 0;
    try {
      do {
        const end = Math.min(f.size, off + CH);
        const r = await fetch(`/api/p/s${url(f.name)}?offset=${off}&total=${f.size}`, { method: 'PUT', body: f.slice(off, end), headers: { 'content-type': 'application/octet-stream' }, credentials: 'same-origin' }).catch(() => null);
        if (r && r.ok) { off = (await r.json()).size; tries = 0; }
        else if (r && r.status === 409) { off = (await r.json()).size; }
        else if (r && r.status < 500) { let m = r.statusText; try { m = (await r.json()).error || m; } catch (_) {} throw new Error(m); }
        else { if (++tries > 6) throw new Error(L('la rete continua a cadere', 'the network keeps dropping')); await new Promise((ok) => setTimeout(ok, 2000 * tries)); try { off = (await srv(url(f.name) + '?partial=1', { fresh: true })).size; } catch (_) {} }
        const secs = (performance.now() - t0) / 1000;
        bar.style.width = ((off / Math.max(1, f.size)) * 100).toFixed(1) + '%';
        st.textContent = `${size(off)} / ${size(f.size)}${secs > 0.3 ? ` · ${size(off / secs)}/s` : ''}`;
      } while (off < f.size);
      st.textContent = '✓ ' + size(f.size);
      setTimeout(() => row.remove(), 4000);
    } catch (e) {
      st.innerHTML = `<span class="bad">${esc(e.message)}</span>`;
    }
    draw();
  }
  $('#sh-pick').onchange = async (e) => { const fs = [...e.target.files]; e.target.value = ''; for (const f of fs) await send(f); };
  main.ondragover = (e) => e.preventDefault();
  main.ondrop = async (e) => { e.preventDefault(); for (const f of [...e.dataTransfer.files]) await send(f); };
  await draw();
  every(5000, () => { if (!document.hidden) { draw().catch(() => {}); drawSend().catch(() => {}); } });
}

async function pageActivity(main, arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  main.innerHTML = `<div class="head"><div><h1>${L('Attività e code', 'Activity and queues')}</h1><p class="sub">${L('Scansioni e stampe sui dispositivi di', 'Scans and prints on the devices of')} ${esc(S.current.name)}</p></div></div><div id="jobs"></div><div id="rp"></div><div id="pq"></div>`;
  let again = null;
  features().then((l) => (l.includes('reprint') && alive() ? reprintBox($('#rp'), alive) : null)).then((f) => { again = f; if (arg === 'ristampa' && alive()) $('#rp').scrollIntoView({ block: 'start' }); });
  async function draw() {
    const all = await srv('/devices');
    const devs = all.filter((d) => d.mode === 'auto_share' && (d.kind === 'scanner' || d.kind === 'printer' || (d.functions || []).includes('scan')));
    // Code di stampa del sistema (Windows/CUPS), qualunque sia la modalità:
    // si vedono anche le stampe mandate da altri programmi e postazioni.
    const seen = new Set();
    const printers = all.filter((d) => d.kind === 'printer' && d.printer_queue && !seen.has(d.printer_queue) && seen.add(d.printer_queue));
    const [lists, queues] = await Promise.all([
      Promise.all(devs.map((d) => srv(`/devices/${enc(d.key)}/jobs`).catch(() => []))),
      Promise.all(printers.map((d) => srv(`/devices/${enc(d.key)}/print-queue`, { fresh: true }).then((q) => ({ d, q }), (e) => ({ d, err: e.message })))),
    ]);
    if (!alive()) return;
    drawJobs(lists.flat());
    if (again) again();
    drawQueues(queues);
  }
  function drawJobs(jobs) {
    if (!jobs.length) {
      $('#jobs').innerHTML = `<div class="empty">${L('Nessun lavoro AutoShare in coda. Le scansioni e le stampe chieste da qui compaiono in questa pagina.', 'No AutoShare jobs in the queue. Scans and prints requested from here appear on this page.')}</div>`;
      return;
    }
    $('#jobs').innerHTML = `<table><thead><tr><th>${L('Lavoro', 'Job')}</th><th>${L('Dispositivo', 'Device')}</th><th>${L('Client', 'Client')}</th><th>${L('Stato', 'State')}</th><th></th></tr></thead><tbody>${jobs
      .map((j) => {
        let [l, c] = JOB_STATE[j.state] || [j.state, ''];
        if (j.state === 'running' && j.note) c = 'warn';
        const mine = j.client === S.me.name;
        const pos = j.state === 'queued' && j.position ? ` · ${L(`${nth(j.position)} in coda`, `${nth(j.position)} in the queue`)}` : '';
        const a = [];
        if (mine && j.needs_confirm) a.push(`<button class="btn p" type="button" data-confirm="${esc(j.id)}">${L('Originale posizionato', 'Original placed')}</button>`);
        const files = j.files || [];
        if (j.has_result) a.push(`<a class="btn p" href="/api/p/s/jobs/${enc(j.id)}/result" download="${esc(j.result_name || L('scansione', 'scan'))}">${files.length ? L(`Scarica ${files.length} foto (ZIP)`, `Download ${files.length} photos (ZIP)`) : L('Scarica', 'Download')}</a>`);
        const each = files.length ? `<div class="meta">${L('Una alla volta', 'One at a time')}: ${files.map((n, i) => `<a href="/api/p/s/jobs/${enc(j.id)}/result/${i + 1}" download="${esc(n)}">${i + 1}</a>`).join(' · ')}</div>` : '';
        // Una stampa ferma per un problema la può togliere chiunque, anche
        // se l'ha mandata un'altra postazione: altrimenti blocca la coda.
        if ((mine || j.blocked) && !['done', 'failed', 'cancelled'].includes(j.state)) a.push(`<button class="btn danger" type="button" data-cancel="${esc(j.id)}" data-other="${mine ? '' : esc(j.client)}">${L('Annulla', 'Cancel')}</button>`);
        return `<tr><td><b>${esc(j.title)}</b>${each}${j.error ? `<div class="meta">${esc(j.error)}</div>` : ''}${j.note ? `<div class="meta warn">⚠ ${esc(j.note)}</div>` : ''}</td><td>${esc(j.device_name)}</td><td>${esc(j.client)}${mine ? L(' (tu)', ' (you)') : ''}</td>
          <td><span class="pill ${c}">${esc(l)}</span><span class="meta">${pos}</span></td><td><div class="actions">${a.join('')}</div></td></tr>`;
      })
      .join('')}</tbody></table>`;
    $('#jobs').querySelectorAll('[data-confirm]').forEach((b) => (b.onclick = async () => { await act(() => srv(`/jobs/${b.dataset.confirm}/confirm`, { method: 'POST' }), L('Scansione avviata', 'Scan started')); draw(); }));
    $('#jobs').querySelectorAll('[data-cancel]').forEach((b) => (b.onclick = async () => {
      if (b.dataset.other && !(await sure(L(`La stampa è di ${b.dataset.other} ed è ferma. Annullarla per sbloccare la coda?`, `The print belongs to ${b.dataset.other} and is stuck. Cancel it to unblock the queue?`)))) return;
      await act(() => srv(`/jobs/${b.dataset.cancel}`, { method: 'DELETE' }), L('Lavoro annullato', 'Job cancelled'));
      draw();
    }));
  }
  function drawQueues(queues) {
    const box = $('#pq');
    if (!queues.length) { box.innerHTML = ''; return; }
    box.innerHTML = queues
      .map(({ d, q, err }) => {
        const title = `<h2>${L('Coda di stampa', 'Print queue')} — ${esc((q && q.device_name) || d.name || d.printer_queue)} <span class="meta">${esc(d.printer_queue)}</span></h2>`;
        if (err) return title + `<div class="notice">${/404|not found/i.test(err) ? L('Il server va aggiornato a LanUSB 0.4.2 per vedere la coda di stampa.', 'The server needs LanUSB 0.4.2 to show the print queue.') : esc(err)}</div>`;
        let html = title;
        if (q.loaned) html += `<div class="notice">${L('La stampante è in prestito in USB fisico: la coda riparte quando torna al server.', 'The printer is lent in physical USB: the queue restarts when it comes back to the server.')}</div>`;
        if (q.blocked) html += `<div class="notice"><b>${L('Coda bloccata', 'Queue stuck')}:</b> ${esc(q.reason || '')}${q.can_unblock ? ` <button class="btn p" type="button" data-unblock="${esc(d.key)}" data-deleting="${q.jobs.some((j) => j.problem === 'deleting') ? 1 : ''}">${L('Sblocca', 'Unblock')}</button>` : ''}</div>`;
        if (!q.jobs.length) return html + `<div class="empty">${L('Nessun documento in coda.', 'No documents in the queue.')}</div>`;
        html += `<table><thead><tr><th>${L('Documento', 'Document')}</th><th>${L('Da', 'From')}</th><th>${L('Stato', 'State')}</th><th></th></tr></thead><tbody>${q.jobs
          .map((j) => {
            const who = j.client || j.owner || '—';
            const mine = j.client && j.client === S.me.name;
            const st = j.problem ? [j.problem_text || j.problem, j.stuck || j.problem !== 'paused' ? 'bad' : 'warn'] : j.printing ? [L('In stampa', 'Printing'), 'blue'] : [L('In attesa', 'Waiting'), ''];
            const pages = j.total_pages ? ` · ${L('pagine', 'pages')} ${j.pages_printed}/${j.total_pages}` : '';
            const age = j.age_secs != null ? ` · ${j.age_secs < 90 ? L('ora', 'now') : j.age_secs < 5400 ? L(`da ${Math.round(j.age_secs / 60)} min`, `${Math.round(j.age_secs / 60)} min ago`) : L(`da ${Math.round(j.age_secs / 3600)} h`, `${Math.round(j.age_secs / 3600)} h ago`)}` : '';
            const del = j.can_delete ? `<button class="btn danger" type="button" data-pqdel="${esc(d.key)}" data-id="${j.id}" data-doc="${esc(j.document)}" data-other="${mine || !j.client ? '' : esc(who)}">${L('Elimina', 'Delete')}</button>` : '';
            return `<tr><td><b>${esc(j.document || L('(senza nome)', '(untitled)'))}</b>${j.lanusb_job ? ` <span class="pill">AutoShare</span>` : ''}</td><td>${esc(who)}${mine ? L(' (tu)', ' (you)') : ''}</td>
              <td><span class="pill ${st[1]}">${esc(st[0])}</span><span class="meta">${pages}${age}</span></td><td><div class="actions">${del}</div></td></tr>`;
          })
          .join('')}</tbody></table>`;
        return html;
      })
      .join('');
    box.querySelectorAll('[data-pqdel]').forEach((b) => (b.onclick = async () => {
      const q = b.dataset.other ? L(`«${b.dataset.doc}» è di ${b.dataset.other}. Eliminarlo dalla coda?`, `“${b.dataset.doc}” belongs to ${b.dataset.other}. Delete it from the queue?`) : L(`Eliminare «${b.dataset.doc}» dalla coda?`, `Delete “${b.dataset.doc}” from the queue?`);
      if (!(await sure(q))) return;
      b.disabled = true;
      await act(() => srv(`/devices/${enc(b.dataset.pqdel)}/print-queue/${b.dataset.id}`, { method: 'DELETE' }), L('Documento eliminato', 'Document deleted'));
      draw();
    }));
    box.querySelectorAll('[data-unblock]').forEach((b) => (b.onclick = async () => {
      if (b.dataset.deleting && !(await sure(L('Alcuni documenti sono rimasti «in eliminazione»: per toglierli si riavvia il servizio di stampa del server (pochi secondi, le altre stampe restano). Continuare?', 'Some documents are stuck “deleting”: removing them restarts the server print service (a few seconds, other prints stay). Continue?')))) return;
      b.disabled = true;
      const r = await act(() => srv(`/devices/${enc(b.dataset.unblock)}/print-queue/unblock`, { method: 'POST' }));
      if (r) toast(r.done && r.done.length ? r.done.join(' · ') : L('Niente da sbloccare', 'Nothing to unblock'));
      draw();
    }));
  }
  await draw();
  every(3000, () => { if (!document.hidden) draw().catch(() => {}); });
}

// ------------------------------------------------------------ principali

async function pageServers(main, _arg, alive) {
  await loadState();
  // Sul PC server la pagina mostra le impostazioni del server; l'elenco dei
  // server abbinati resta (chiuso in fondo) solo se il PC è anche client.
  // Finché il server non offre /admin (versioni precedenti) resta l'elenco.
  if (S.local && (await pageServerAdmin(main, alive)) !== false) return;
  main.innerHTML = `<div class="head"><div><h1>${L('Server', 'Servers')}</h1><p class="sub">${L('I PC che condividono i dispositivi. Questo client è', 'The PCs that share the devices. This client is')} <b>${esc(S.me.name)}</b> · ${L('identificativo', 'ID')} ${esc(S.me.id || '—')}</p></div></div><div id="srv-list"></div>`;
  serverList($('#srv-list'), alive);
}

// Server abbinati e ricerca in rete. Se la ricerca non trova nulla si può
// cercare su un'altra porta (cambiata sul server) e poi indicare nome o
// indirizzo a mano.
function serverList(box, alive) {
  const known = S.known;
  box.innerHTML = `<div class="actions"><button class="btn p" type="button" id="search">${L('Cerca in rete', 'Search the network')}</button></div>
    <h2>${L('Abbinati', 'Paired')}</h2>
    ${known.length ? `<table><thead><tr><th>${L('Nome', 'Name')}</th><th>${L('Identificativo', 'ID')}</th><th>${L('Ultimo indirizzo', 'Last address')}</th><th></th></tr></thead><tbody>${known
      .map((k) => `<tr><td><b>${esc(k.name)}</b>${S.current && S.current.id === k.id ? ` <span class="pill ok">${L('in uso', 'in use')}</span>` : ''}</td><td class="meta">${esc(k.id)}</td><td>${esc(k.last_addr)}</td>
        <td><div class="actions"><button class="btn" type="button" data-use="${esc(k.id)}">${L('Usa questo', 'Use this one')}</button><button class="btn danger" type="button" data-forget="${esc(k.id)}">${L('Dimentica', 'Forget')}</button></div></td></tr>`)
      .join('')}</tbody></table>` : `<div class="empty">${L('Nessun server abbinato. Cerca in rete e abbinane uno: il server deve accettare questo client.', 'No server paired. Search the network and pair one: the server has to accept this client.')}</div>`}
    <h2>${L('In rete', 'On the network')}</h2><div id="found"><p class="meta">${L('Premi «Cerca in rete».', 'Press “Search the network”.')}</p></div>`;
  box.querySelectorAll('[data-use]').forEach((b) => (b.onclick = async () => { if (await ensureConnected(b.dataset.use)) { toast(L(`Collegato a ${S.current.name}`, `Connected to ${S.current.name}`)); location.hash = '#/dispositivi'; } else toast(S.lastError, true); }));
  box.querySelectorAll('[data-forget]').forEach((b) => (b.onclick = async () => {
    if (!(await sure(L('Dimenticare questo server? Per riusarlo servirà un nuovo abbinamento.', 'Forget this server? Using it again will need a new pairing.')))) return;
    await act(() => call('/api/forget', { method: 'POST', json: { server: b.dataset.forget } }), L('Server dimenticato', 'Server forgotten'));
    S.current = null; route();
  }));
  let tries = 0;
  async function search(port) {
    const f = $('#found');
    f.innerHTML = `<p class="meta">${port ? L(`Ricerca sulla porta ${port}…`, `Searching on port ${port}…`) : L('Ricerca nella rete locale…', 'Searching the local network…')}</p>`;
    const found = await act(() => call('/api/discover' + (port ? `?port=${port}` : ''), { fresh: true }));
    if (!alive() || !found) return;
    tries++;
    if (found.length) {
      f.innerHTML = `<table><thead><tr><th>${L('Nome', 'Name')}</th><th>${L('Indirizzo', 'Address')}</th><th>${L('Versione', 'Version')}</th><th></th></tr></thead><tbody>${found
        .map((x) => `<tr><td><b>${esc(x.name)}</b><div class="meta">${esc(x.id)}</div></td><td>${esc(x.addr)}</td><td>${esc(x.version)}</td>
          <td><div class="actions">${x.known ? `<button class="btn" type="button" data-use="${esc(x.id)}">${L('Usa questo', 'Use this one')}</button>` : `<button class="btn p" type="button" data-pair="${esc(x.addr)}">${L('Abbina', 'Pair')}</button>`}</div></td></tr>`)
        .join('')}</tbody></table>`;
      f.querySelectorAll('[data-pair]').forEach((b) => (b.onclick = () => pairFlow(b.dataset.pair)));
      f.querySelectorAll('[data-use]').forEach((b) => (b.onclick = async () => { if (await ensureConnected(b.dataset.use)) location.hash = '#/dispositivi'; }));
      return;
    }
    // Primo giro a vuoto: la porta della ricerca può essere stata cambiata
    // sul server. Dal secondo: anche nome o indirizzo a mano.
    const manual = tries >= 2 ? `<div class="set-row"><div class="set-lbl">${L('Nome o indirizzo del server', 'Server name or address')}<small>${L('es. 192.168.1.20 oppure PC-UFFICIO:7340', 'e.g. 192.168.1.20 or OFFICE-PC:7340')}</small></div><div class="set-ctl row"><input id="man-addr" placeholder="192.168.1.20"><button class="btn p" type="button" id="man-go">${L('Abbina', 'Pair')}</button></div></div>` : '';
    f.innerHTML = `<div class="empty">${L('Nessun server risponde. È acceso con LanUSB in funzione? Se sul server è stata cambiata la porta della ricerca, scrivila qui e riprova.', 'No server answers. Is it on with LanUSB running? If the search port was changed on the server, enter it here and try again.')}
      <div class="set-row"><div class="set-lbl">${L('Porta della ricerca (UDP)', 'Search port (UDP)')}<small>${L('di fabbrica 7341', 'default 7341')}</small></div><div class="set-ctl row"><input type="number" id="disc-port" min="1024" max="65535" value="${port || 7341}"><button class="btn" type="button" id="disc-again">${L('Cerca di nuovo', 'Search again')}</button></div></div>
      ${manual}</div>`;
    $('#disc-again').onclick = () => { const v = +$('#disc-port').value; search(v >= 1024 && v <= 65535 && v !== 7341 ? v : 0); };
    const go = $('#man-go');
    if (go) {
      const pair = () => { const v = $('#man-addr').value.trim(); if (v) pairFlow(v); };
      go.onclick = pair;
      $('#man-addr').onkeydown = (e) => { if (e.key === 'Enter') pair(); };
    }
  }
  $('#search').onclick = () => search(0);
}

// ------------------------------------------------------------ impostazioni del server

// Solo sul PC server: porte, protocolli, VPN, proxy, cartelle, log,
// backup e ripristino. Stesso schema a riquadri delle impostazioni dei
// dispositivi.
async function pageServerAdmin(main, alive) {
  let a;
  try { a = await loc('/admin', { fresh: true }); } catch { return false; }
  if (!alive()) return;
  const port = (name, v, proto, fixed) => `<div class="port"><input type="number" name="${name}" min="1024" max="65535" value="${v}" ${fixed ? 'disabled' : ''}><span class="pill">${proto}</span></div>`;
  const dir = (id, path) => `<div class="dir"><code title="${esc(path)}">${esc(path)}</code><button class="btn" type="button" data-open="${id}">${L('Apri', 'Open')}</button></div>`;
  const P = a.ports, V = a.services, ts = a.vpn.tailscale || {};
  const bk = [['devices', L('Impostazioni dei dispositivi', 'Device settings')], ['clients', L('Client e telefoni abbinati, chiavi e certificato', 'Paired clients and phones, keys and certificate')],
    ['identity', L('Identità del server (chiave privata)', 'Server identity (private key)')], ['programs', L('Programmi trovati e programmi remoti', 'Found programs and remote programs')],
    ['state', L('Stato: code dei lavori e internet condiviso', 'State: job queues and shared internet')], ['server', L('Queste impostazioni del server', 'These server settings')]];
  main.innerHTML = `<div class="head"><div><h1>${L('Server', 'Server')} · ${esc(a.running_name)}</h1><p class="sub">${L('Impostazioni di questo server', 'Settings of this server')} · LanUSB ${esc(a.version)} · ${L('identificativo', 'ID')} ${esc(a.id)}</p></div>
      <div class="actions"><button class="btn" type="button" id="sa-restart">${L('Riavvia il servizio', 'Restart the service')}</button></div></div>
    ${a.restart_pending ? `<div class="notice">${L('Alcune impostazioni salvate valgono dal prossimo riavvio del servizio.', 'Some saved settings apply from the next service restart.')} <button class="btn p" type="button" id="sa-restart2">${L('Riavvia ora', 'Restart now')}</button></div>` : ''}
    <form class="setpage" id="sa">
      <section class="set"><h4>${L('Generale', 'General')}</h4>
        ${setRow(L('Nome', 'Name'), `<input name="name" value="${esc(a.name)}" placeholder="${esc(a.host)}">`, '', 'sname')}
        ${(a.addresses || []).length ? setRow(L('Indirizzi in rete', 'Network addresses'), `<span>${a.addresses.map((x) => `<code>${esc(x)}</code>`).join(' ')}</span>`, '', 'addrs') : ''}
        ${setRow(L('Stato', 'Status'), `<span><span class="pill ok">${L('In funzione', 'Running')}</span> <span class="meta">${L('da', 'for')} ${esc(a.uptime)} · ${a.clients} ${L('client collegati', 'clients connected')}</span></span>`)}
        ${setSw(L('I client possono cambiare le impostazioni dei dispositivi', 'Clients can change the device settings'), 'clients_manage', a.clients_manage !== false, 'cmanage')}
        ${a.virtual_screen == null ? '' : setSw(L('Schermo virtuale per i programmi nascosti', 'Virtual screen for hidden programs'), 'virtual_screen', a.virtual_screen, 'vscreen')}
      </section>
      <section class="set"><h4>${L('Cosa offre ai client', 'What it offers to the clients')}</h4>
        ${setSw(L('Telefoni e tablet', 'Phones and tablets'), 'portal_on', V.portal !== false, 'phones')}
        ${setSw(L('Dischi come unità di rete', 'Disks as network drives'), 'webdav', V.webdav, 'webdav')}
        ${setSw(L('Scanner di rete senza driver', 'Driverless network scanners'), 'escl', V.escl, 'sescl')}
      </section>
      ${a.hooks ? `<section class="set"><h4>${L('Avvisi ad altri programmi', 'Alerts to other programs')}</h4><div id="sa-hooks"></div></section>` : ''}
      <section class="set"><h4>${L('Backup', 'Backup')}${tip('backup')}</h4>
        ${setRow(L('Backup automatico', 'Automatic backup'), selectHtml('auto_backup', [['off', L('Spento', 'Off')], ['daily', L('Ogni giorno', 'Every day')], ['weekly', L('Ogni settimana', 'Every week')]], a.backup.auto), a.backup.last ? L(`ultimo: ${esc(a.backup.last)}`, `last: ${esc(a.backup.last)}`) : '', 'bkauto')}
        ${setRow(L('Password', 'Password'), `<input type="password" name="bk_pass" autocomplete="new-password" placeholder="${L('consigliata', 'recommended')}">`, '', 'bkpass')}
        <details class="sub-set"><summary>${L('Cosa salvare', 'What to save')}</summary><div class="bk-list">${bk.map(([k, t]) => `<label class="check"><input type="checkbox" name="bk_${k}" checked> ${t}</label>`).join('')}</div></details>
        <div class="actions"><button class="btn p" type="button" id="bk-make">${L('Crea backup…', 'Create backup…')}</button><button class="btn" type="button" id="bk-restore">${L('Ripristina da file…', 'Restore from file…')}</button><input type="file" id="bk-file" accept=".lanusb-backup" hidden></div>
      </section>
      <details class="set" id="sa-logs-box"><summary><h4>${L('Log e assistenza', 'Logs and help')}</h4></summary>
        ${setRow(L('Conserva i log per', 'Keep logs for'), `<div class="dur"><input type="number" name="log_days" min="1" max="365" value="${a.logs.days}"><span class="unit">${L('giorni', 'days')}</span></div>`, '', 'logdays')}
        ${setRow(L('Dettaglio', 'Detail'), selectHtml('log_level', [['info', L('Normale', 'Normal')], ['debug', L('Dettagliato', 'Detailed')]], a.logs.level), '', 'loglevel')}
        <div id="sa-logs"></div>
        <h5>${L('Cartelle', 'Folders')}${tip('dirs')}</h5>
        ${setRow(L('Programma', 'Program'), dir('program', a.dirs.program))}
        ${setRow(L('Dati', 'Data'), dir('data', a.dirs.data))}
        ${setRow('Log', dir('logs', a.dirs.logs))}
      </details>
      <details class="set"><summary><h4>${L('Rete (avanzate)', 'Network (advanced)')}</h4></summary>
        ${setRow(L('Raggiungibile da', 'Reachable from'), selectHtml('listen', [['lan', L('Solo rete locale e VPN', 'Local network and VPN only')], ['all', L('Tutte le reti', 'All networks')], ['local', L('Solo questo PC', 'This PC only')]], a.listen), '', 'listen')}
        ${setSw(L('I client lo trovano da soli', 'Clients find it by themselves'), 'discovery_on', V.discovery, 'discovery')}
        ${setSw(L('USB fisico cifrato', 'Encrypted physical USB'), 'tunnel_on', V.tunnel, 'tunnel')}
        ${setSw(L('Anche USB/IP non cifrato', 'Plain USB/IP too'), 'direct_usbip', V.direct_usbip, 'direct')}
        ${setSw(L('Compressione dei dati', 'Data compression'), 'compression', V.compression, 'compress')}
        ${setRow('Tailscale', ts.active ? `<span><span class="pill ok">${L('Attivo', 'Active')}</span> <code>${esc(ts.ip || '')}</code></span>` : `<span class="pill">${L('Non trovato', 'Not found')}</span>`, '', 'tailscale')}
        ${setRow(L('Altre VPN', 'Other VPNs'), `<textarea name="vpn_networks" rows="2" placeholder="10.8.0.0/24">${esc((a.vpn.networks || []).join('\n'))}</textarea>`, '', 'vpn')}
        ${setRow(L('Proxy per gli aggiornamenti', 'Proxy for updates'), selectHtml('upstream', [['system', L('Quello di sistema', 'The system one')], ['none', L('Nessuno', 'None')], ['manual', L('Indicato qui', 'Set here')]], a.proxy.upstream), '', 'upstream')}
        <div class="set-row" id="up-addr" ${a.proxy.upstream === 'manual' ? '' : 'hidden'}><div class="set-lbl">${L('Indirizzo del proxy', 'Proxy address')}<small>host:porta</small></div><div class="set-ctl"><input name="upstream_addr" value="${esc(a.proxy.upstream_addr || '')}" placeholder="proxy.azienda.it:8080"></div></div>
        <h5>${L('Porte', 'Ports')}${tip('ports')}</h5>
        <div class="ports">${[[L('Controllo', 'Control'), port('control', P.control, 'TCP')], [L('USB cifrato', 'Encrypted USB'), port('tunnel', P.tunnel, 'TCP')], ['Internet', port('internet', P.internet, 'TCP')], [L('Telefoni', 'Phones'), port('portal', P.portal || 7346, 'TCP')], [L('Ricerca', 'Search'), port('discovery', P.discovery, 'UDP')], ['USB/IP', port('usbip', P.usbip, 'TCP', true)]].map(([t, c]) => `<label><span>${t}</span>${c}</label>`).join('')}</div>
      </details>
      ${a.also_client ? `<details class="set"><summary><h4>${L('Altri server (come client)', 'Other servers (as a client)')}</h4></summary><div id="sa-client"></div></details>` : ''}
      <div class="actions sa-save"><span class="meta" id="sa-msg"></span><button class="btn p" type="submit">${L('Salva', 'Save')}</button></div>
    </form>`;
  const f = $('#sa');
  f.upstream.onchange = () => { $('#up-addr').hidden = f.upstream.value !== 'manual'; };
  main.querySelectorAll('[data-open]').forEach((b) => (b.onclick = () => act(() => call('/api/open-dir', { method: 'POST', json: { dir: b.dataset.open } }))));
  const restart = async (ask = true) => {
    if (ask && !(await sure(L('Riavviare il servizio? I client collegati aspettano qualche secondo.', 'Restart the service? Connected clients wait a few seconds.')))) return;
    if (!(await act(() => loc('/admin/restart', { method: 'POST' }), L('Servizio in riavvio…', 'Service restarting…')))) return;
    // Si aspetta che torni (la GUI ritrova la porta nuova da sola).
    for (let i = 0; i < 30 && alive(); i++) {
      await new Promise((r) => setTimeout(r, 1000));
      if (i < 2) continue;
      try { await loc('/admin', { fresh: true }); toast(L('Servizio riavviato', 'Service restarted')); route(); return; } catch (_) {}
    }
  };
  $('#sa-restart').onclick = () => restart();
  if ($('#sa-restart2')) $('#sa-restart2').onclick = () => restart(false);
  if (a.also_client) serverList($('#sa-client'), alive);
  logDest($('#sa-logs'));
  $('#bk-make').onclick = async () => {
    const include = bk.map(([k]) => k).filter((k) => f['bk_' + k].checked);
    if (!include.length) return toast(L('Scegli cosa salvare', 'Choose what to save'), true);
    if (include.includes('identity') && !f.bk_pass.value && !(await sure(L('Il backup conterrà la chiave privata del server senza password. Continuare?', 'The backup will hold the server private key without a password. Continue?')))) return;
    const r = await act(() => loc('/admin/backup', { method: 'POST', json: { include, password: f.bk_pass.value || null } }));
    if (r) { const u = URL.createObjectURL(await r.blob()); const l = document.createElement('a'); l.href = u; l.download = `${a.running_name}-${new Date().toISOString().slice(0, 10)}.lanusb-backup`; l.click(); setTimeout(() => URL.revokeObjectURL(u), 5000); toast(L('Backup creato: è nella cartella Download', 'Backup created: it is in the Downloads folder')); }
  };
  $('#bk-restore').onclick = () => $('#bk-file').click();
  $('#bk-file').onchange = async (e) => {
    const file = e.target.files[0];
    if (!file || !(await sure(L(`Ripristinare «${file.name}»? Le impostazioni scelte vengono sostituite e il servizio si riavvia.`, `Restore “${file.name}”? The chosen settings are replaced and the service restarts.`)))) return;
    const pass = (await typed(L('Password del backup (vuota se non ne ha):', 'Backup password (empty if none):')));
    if (pass === null) return;
    e.target.value = '';
    const r = await act(() => loc(`/admin/restore?password=${enc(pass)}`, { method: 'POST', body: file }));
    if (!r) return;
    if (r.restart) { toast(L('Ripristino fatto: il servizio si riavvia', 'Restored: the service restarts')); setTimeout(() => restart(false), 1500); }
    else toast(L('Ripristino fatto: riavvia il server per usarlo', 'Restored: restart the server to use it'));
  };
  if (a.hooks) hooksBox($('#sa-hooks'), a.hooks, loc);
  f.onsubmit = async (e) => {
    e.preventDefault();
    const n = (k) => +f[k].value;
    const body = { name: f.name.value.trim(), listen: f.listen.value,
      ports: { control: n('control'), tunnel: n('tunnel'), internet: n('internet'), discovery: n('discovery'), portal: n('portal') },
      services: Object.fromEntries(['discovery_on', 'tunnel_on', 'direct_usbip', 'escl', 'webdav', 'compression', 'portal_on'].map((k) => [k.replace(/_on$/, ''), f[k].checked])),
      vpn_networks: f.vpn_networks.value.split(/[\s,;]+/).filter(Boolean),
      upstream: f.upstream.value, upstream_addr: f.upstream_addr.value.trim(), log_days: n('log_days'), log_level: f.log_level.value, auto_backup: f.auto_backup.value, clients_manage: f.clients_manage.checked };
    if (f.virtual_screen) body.virtual_screen = f.virtual_screen.checked;
    const r = await act(() => loc('/admin', { method: 'PUT', json: body }), L('Impostazioni del server salvate', 'Server settings saved'));
    if (r && r.warning) toast(r.warning, true);
    if (!r || !r.restart) return;
    if (r.supervised && (await sure(L('Alcune modifiche valgono dopo il riavvio del servizio. Riavviarlo adesso?', 'Some changes apply after the service restarts. Restart it now?')))) return restart(false);
    $('#sa-msg').textContent = L('Le modifiche valgono dal prossimo riavvio del servizio.', 'The changes apply from the next service restart.');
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
    toast(L(`Abbinato a ${first.server_name}`, `Paired with ${first.server_name}`));
    await ensureConnected(first.server_id);
    location.hash = '#/dispositivi';
    return;
  }
  let stop = false;
  const p = dialog(`<h3>${L('Abbinamento con', 'Pairing with')} ${esc(first.server_name)}</h3>
    <p>${L(`Sul server compare la richiesta di <b>${esc(first.name)}</b>. Controlla che il codice sia lo stesso e fai accettare:`, `The request from <b>${esc(first.name)}</b> appears on the server. Check that the code is the same and have it accepted:`)}</p>
    <div class="code">${esc(first.code)}</div>
    <p class="meta" id="pair-state">${L('In attesa di approvazione…', 'Waiting for approval…')}</p>
    <div class="dlg-actions"><button class="btn" value="">${L('Chiudi', 'Close')}</button></div>`);
  p.then(() => (stop = true));
  const deadline = Date.now() + 10 * 60 * 1000;
  while (!stop && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 2500));
    if (stop) break;
    let r;
    try { r = await call('/api/pair', { method: 'POST', json: { addr } }); } catch (e) { const s = $('#pair-state'); if (s) s.textContent = e.message; continue; }
    if (r.status === 'approved') {
      closeDialog();
      toast(L(`${r.server_name} ha accettato questo client`, `${r.server_name} accepted this client`));
      await ensureConnected(r.server_id);
      location.hash = '#/dispositivi';
      route();
      return;
    }
    if (r.status === 'rejected') {
      const s = $('#pair-state');
      if (s) s.textContent = L('Il server ha rifiutato questo client.', 'The server refused this client.');
      return;
    }
  }
}

// ------------------------------------------------------------ postazioni (sul principale)

const CLIENT_STATE = { pending: [L('In attesa', 'Waiting'), 'warn'], approved: [L('Accettata', 'Accepted'), 'ok'], rejected: [L('Rifiutata', 'Refused'), 'bad'] };

async function pageClients(main, _arg, alive) {
  main.innerHTML = `<div class="head"><div><h1>${L('Client', 'Clients')}</h1><p class="sub">${L('I PC che possono usare i dispositivi di questo server. Accetta solo quelli che riconosci (stesso codice sul client).', 'The PCs that can use the devices of this server. Only accept the ones you recognise (same code on the client).')}</p></div></div><div id="clients"></div>
    <div class="head" style="margin-top:24px"><div><h2>${L('Telefoni e tablet', 'Phones and tablets')}</h2><p class="sub">${L('Dal browser del telefono, solo in rete locale: file condivisi, webcam e microfoni del server, fotocamera e microfono del telefono come webcam e microfono dei PC.', 'From the phone browser, local network only: shared files, server webcams and microphones, phone camera and microphone as webcam and microphone of the PCs.')}</p></div></div><div id="phones"></div>`;
  let qrFor = '';
  async function drawPhones() {
    const [info, list] = await Promise.all([loc('/m/info').catch(() => null), loc('/m/devices').catch(() => null)]);
    if (!alive()) return 0;
    const box = $('#phones');
    if (!info || !list) { box.innerHTML = `<div class="empty">${L('Il servizio di questo PC non ha ancora la pagina per telefoni (LanUSB 0.4).', 'This PC service does not have the phone page yet (LanUSB 0.4).')}</div>`; return 0; }
    if (!info.enabled) { box.innerHTML = `<div class="empty">${L('Pagina per telefoni spenta: si accende in «Server» → Servizi.', 'Phone page off: turn it on in “Server” → Services.')}</div>`; return 0; }
    const url = info.urls[0] || '';
    const order = { pending: 0, approved: 1, rejected: 2 };
    list.sort((a, b) => order[a.status] - order[b.status] || a.name.localeCompare(b.name));
    const until = (t) => new Date(t * 1000).toLocaleString([], { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
    const rows = list.map((p) => {
      const [l, cls] = CLIENT_STATE[p.status] || [p.status, ''];
      const a = [];
      if (p.status !== 'approved') a.push(`<button class="btn p" type="button" data-ph="approve" data-id="${esc(p.id)}">${L('Accetta', 'Accept')}</button><button class="btn" type="button" data-ph="guest" data-id="${esc(p.id)}">${L('Ospite…', 'Guest…')}</button>`);
      if (p.status !== 'rejected') a.push(`<button class="btn" type="button" data-ph="reject" data-id="${esc(p.id)}">${L('Rifiuta', 'Refuse')}</button>`);
      a.push(`<button class="btn" type="button" data-ph="rename" data-id="${esc(p.id)}">${L('Rinomina', 'Rename')}</button><button class="btn danger" type="button" data-ph="remove" data-id="${esc(p.id)}">${L('Rimuovi', 'Remove')}</button>`);
      const live = (p.live || []).map((k) => (k.endsWith('-cam') ? '📷' : '🎙️')).join(' ');
      const guest = p.expires ? ` · ${L('ospite fino a', 'guest until')} ${until(p.expires)}` : '';
      return `<tr><td><b>📱 ${esc(p.name)}</b> ${live}<div class="meta">${esc(p.agent || '')} · ${esc(p.last_ip || '')}</div></td><td><b>${esc(p.code)}</b></td><td><span class="pill ${cls}">${l}</span><div class="meta">${guest}</div></td><td class="meta">${p.last_seen ? until(p.last_seen) : ''}</td><td><div class="actions">${a.join('')}</div></td></tr>`;
    }).join('');
    if (qrFor !== url || !$('#qr-box')) {
      qrFor = url;
      box.innerHTML = `<div class="card" style="flex-direction:row;gap:20px;flex-wrap:wrap;align-items:center;margin-bottom:12px">
        <div id="qr-box">${url ? `<img alt="QR" width="180" height="180" style="background:#fff;border-radius:8px" src="/api/p/local/m/qr?text=${enc(url)}">` : ''}</div>
        <div style="flex:1;min-width:240px">
          <p><b>${L('Inquadra il codice con il telefono', 'Scan the code with the phone')}</b> ${L('(stessa rete Wi‑Fi) oppure apri:', '(same Wi‑Fi network) or open:')}</p>
          ${info.urls.map((u) => `<div><code>${esc(u)}</code></div>`).join('') || `<p class="meta">${L('Nessun indirizzo di rete locale trovato.', 'No local network address found.')}</p>`}
          <p class="meta">${L('Per mandare fotocamera e microfono dal telefono serve l\'HTTPS', 'Sending camera and microphone from the phone needs HTTPS')}${info.https_port ? ` (${L('porta', 'port')} ${info.https_port}): ${L('la pagina spiega come installare una volta il certificato di questo server.', 'the page explains how to install this server certificate once.')}` : `: ${L('non attivo su questo server.', 'not active on this server.')}`}</p>
          ${info.ca_fingerprint ? `<p class="meta">${L('Impronta del certificato:', 'Certificate fingerprint:')}<br><code style="font-size:11px">${esc(info.ca_fingerprint)}</code></p>` : ''}
          <p class="meta">${L('File condivisi in:', 'Shared files in:')} <code>${esc(info.files_dir)}</code></p>
        </div></div><div id="phone-list"></div>`;
    }
    $('#phone-list').innerHTML = list.length ? `<table><thead><tr><th>${L('Telefono', 'Phone')}</th><th>${L('Codice', 'Code')}</th><th>${L('Stato', 'State')}</th><th>${L('Ultimo contatto', 'Last seen')}</th><th></th></tr></thead><tbody>${rows}</tbody></table>` : `<div class="empty">${L('Nessun telefono ha ancora chiesto l\'accesso.', 'No phone has asked for access yet.')}</div>`;
    $('#phone-list').querySelectorAll('[data-ph]').forEach((b) => (b.onclick = async () => {
      const id = enc(b.dataset.id);
      const what = b.dataset.ph;
      if (what === 'approve') await act(() => loc(`/m/devices/${id}/approve`, { method: 'POST', json: {} }), L('Telefono accettato', 'Phone accepted'));
      if (what === 'guest') {
        const h = (await typed(L('Accesso da ospite: per quante ore?', 'Guest access: for how many hours?'), '4'));
        if (h && +h > 0) await act(() => loc(`/m/devices/${id}/approve`, { method: 'POST', json: { hours: Math.round(+h) } }), L('Telefono accettato come ospite', 'Phone accepted as guest'));
      }
      if (what === 'reject') await act(() => loc(`/m/devices/${id}/reject`, { method: 'POST' }), L('Telefono rifiutato', 'Phone refused'));
      if (what === 'remove' && (await sure(L("Rimuovere il telefono? Dovrà chiedere di nuovo l'accesso.", 'Remove the phone? It will have to ask for access again.')))) await act(() => loc(`/m/devices/${id}`, { method: 'DELETE' }), L('Telefono rimosso', 'Phone removed'));
      if (what === 'rename') { const n = (await typed(L('Nuovo nome del telefono:', 'New name of the phone:'))); if (n) await act(() => loc(`/m/devices/${id}/rename`, { method: 'POST', json: { name: n } }), L('Nome cambiato', 'Name changed')); }
      draw();
    }));
    return list.filter((p) => p.status === 'pending').length;
  }
  async function draw() {
    const list = await loc('/clients');
    if (!alive()) return;
    const order = { pending: 0, approved: 1, rejected: 2 };
    list.sort((a, b) => order[a.status] - order[b.status] || a.name.localeCompare(b.name));
    const pend = list.filter((c) => c.status === 'pending').length + (await drawPhones().catch(() => 0));
    if (!alive()) return;
    const badge = $('#pending-badge'); badge.hidden = !pend; badge.textContent = pend;
    $('#clients').innerHTML = list.length ? `<table><thead><tr><th>${L('Client', 'Client')}</th><th>${L('Codice', 'Code')}</th><th>${L('Stato', 'State')}</th><th>${L('Ultimo contatto', 'Last seen')}</th><th></th></tr></thead><tbody>${list
      .map((c) => {
        const [l, cls] = CLIENT_STATE[c.status] || [c.status, ''];
        const a = [];
        if (c.status !== 'approved') a.push(`<button class="btn p" type="button" data-do="approve" data-id="${esc(c.id)}">${L('Accetta', 'Accept')}</button>`);
        if (c.status !== 'rejected') a.push(`<button class="btn" type="button" data-do="reject" data-id="${esc(c.id)}">${L('Rifiuta', 'Refuse')}</button>`);
        a.push(`<button class="btn" type="button" data-do="rename" data-id="${esc(c.id)}">${L('Rinomina', 'Rename')}</button><button class="btn danger" type="button" data-do="remove" data-id="${esc(c.id)}">${L('Rimuovi', 'Remove')}</button>`);
        return `<tr><td><b>${esc(c.name)}</b><div class="meta">${esc(c.id)} · ${esc(c.last_ip)}</div></td><td><b>${esc(c.code)}</b></td><td><span class="pill ${cls}">${l}</span></td><td class="meta">${esc((c.last_seen || '').replace('T', ' ').slice(0, 16))}</td><td><div class="actions">${a.join('')}</div></td></tr>`;
      })
      .join('')}</tbody></table>` : `<div class="empty">${L('Nessun client ha ancora chiesto di collegarsi.', 'No client has asked to connect yet.')}</div>`;
    $('#clients').querySelectorAll('[data-do]').forEach((b) => (b.onclick = async () => {
      const id = enc(b.dataset.id);
      if (b.dataset.do === 'approve') await act(() => loc(`/clients/${id}/approve`, { method: 'POST' }), L('Client accettato', 'Client accepted'));
      if (b.dataset.do === 'reject') await act(() => loc(`/clients/${id}/reject`, { method: 'POST' }), L('Client rifiutato', 'Client refused'));
      if (b.dataset.do === 'remove' && (await sure(L("Rimuovere il client? Dovrà chiedere di nuovo l'abbinamento.", 'Remove the client? It will have to ask for pairing again.')))) await act(() => loc(`/clients/${id}`, { method: 'DELETE' }), L('Client rimosso', 'Client removed'));
      if (b.dataset.do === 'rename') { const n = (await typed(L('Nuovo nome del client:', 'New name of the client:'))); if (n) await act(() => loc(`/clients/${id}/rename`, { method: 'POST', json: { name: n } }), L('Nome cambiato', 'Name changed')); }
      draw();
    }));
  }
  await draw();
  every(3000, () => { if (!document.hidden) draw().catch(() => {}); });
}

// ------------------------------------------------------------ aggiornamenti (sul principale)

// Durante l'aggiornamento: i passi, seguiti davvero. L'installer su Windows
// chiude LanUSB: se questa finestra resta senza risposte lo si dice.
function updateScene(version) {
  const steps = [L('Scarico', 'Download'), L('Installo', 'Install'), L('Riavvio', 'Restart'), L('Pronto', 'Ready')];
  const box = document.createElement('div');
  box.className = 'upd';
  box.setAttribute('role', 'status');
  box.innerHTML = `<div class="upd-box"><div class="upd-ring"><svg viewBox="0 0 132 132"><circle class="trk" cx="66" cy="66" r="60"/><circle class="arc" pathLength="1" cx="66" cy="66" r="60"/><circle class="run" pathLength="1" cx="66" cy="66" r="60"/></svg><img src="/icon.svg" alt=""></div>
    <h2>LanUSB ${esc(version)}</h2><ol class="upd-steps">${steps.map((x) => `<li>${x}</li>`).join('')}</ol><p class="meta" id="upd-msg">${L('Non spegnere il PC.', 'Do not switch the PC off.')}</p></div>`;
  document.body.appendChild(box);
  const at = (n) => {
    box.querySelector('.arc').style.strokeDashoffset = 1 - [0.2, 0.55, 0.8, 1][n];
    box.querySelectorAll('li').forEach((l, i) => (l.className = i < n || n === 3 ? 'ok' : i === n ? 'now' : ''));
    box.classList.toggle('done', n === 3);
  };
  at(0);
  return {
    at,
    close: () => box.remove(),
    async run() {
      at(1);
      const end = Date.now() + 5 * 60000;
      let down = 0;
      while (Date.now() < end) {
        await fxSleep(1500);
        try {
          const st = await loc('/update/status', { fresh: true });
          const now = typeof st.current === 'string' ? st.current : [].concat(st.current.major ?? st.current, st.current.minor ?? [], st.current.patch ?? []).join('.');
          if (now === version) { at(3); await fxSleep(1200); location.reload(); return; }
          if (!st.installing && st.last_error) { toast(st.last_error, true); return; }
          if (down) at(1);
          down = 0;
        } catch (_) {
          at(2);
          if (++down === 6) { const m = box.querySelector('#upd-msg'); m.textContent = L('LanUSB si è chiuso per aggiornarsi: tra un minuto riaprilo dalla sua icona.', 'LanUSB closed to update itself: open it again from its icon in a minute.'); }
        }
      }
    },
  };
}

async function pageUpdates(main, _arg, alive) {
  async function draw() {
    let st;
    try { st = await loc('/update/status'); } catch (e) { main.innerHTML = `<div class="head"><div><h1>${L('Aggiornamenti', 'Updates')}</h1></div></div><div class="empty">${esc(e.message)}</div>`; return; }
    if (!alive()) return;
    const v = (x) => (x ? (typeof x === 'string' ? x : x.join ? x.join('.') : `${x.major}.${x.minor}.${x.patch}`) : '—');
    const newer = st.latest && v(st.latest) !== v(st.current);
    const beta = !newer && st.official ? esc(v(st.official)) : '';
    main.innerHTML = `<div class="head"><div><h1>${L('Aggiornamenti', 'Updates')}</h1><p class="sub">${L('Le versioni arrivano da GitHub sul server; i client si allineano da sole.', 'New versions come from GitHub to the server; clients follow on their own.')}</p></div></div>
      <div class="card up-card"><div class="row"><div class="up-ic ${newer ? 'new' : ''}"><img src="/icon.svg" alt=""></div><div style="flex:1"><div class="name">LanUSB ${esc(v(st.current))}</div>
        <div class="meta">${st.last_check ? L('Ultimo controllo: ', 'Last check: ') + esc(st.last_check.replace('T', ' ').slice(0, 16)) : L('Mai controllato', 'Never checked')}</div></div>
        <span class="pill ${newer || beta ? 'warn' : 'ok'}">${newer ? L('Disponibile ', 'Available ') + esc(v(st.latest)) : beta ? L('Versione di prova', 'Test version') : L('Aggiornato', 'Up to date')}</span></div>
        ${beta ? `<div class="up-beta"><p>${L(`Hai la <b>${esc(v(st.current))}</b>, una versione di prova più avanti dell’ultima ufficiale, la <b>${beta}</b>. Quando ne esce una ufficiale più nuova LanUSB la trova da solo.`, `You have <b>${esc(v(st.current))}</b>, a test version ahead of the latest official one, <b>${beta}</b>. When a newer official one comes out LanUSB finds it by itself.`)}</p><button class="btn" type="button" id="u-back" ${st.installing ? 'disabled' : ''}>${st.installing ? L('Installazione…', 'Installing…') : L(`Torna alla ${beta}…`, `Go back to ${beta}…`)}</button></div>` : ''}
        ${st.last_error ? `<div class="pill bad">${esc(st.last_error)}</div>` : ''}
        ${newer && st.notes ? `<div class="text" style="white-space:pre-wrap">${esc(st.notes)}</div>` : ''}
        <div class="actions"><button class="btn" type="button" id="u-check">${L('Controlla ora', 'Check now')}</button>${newer ? `<button class="btn p" type="button" id="u-install" ${st.installing ? 'disabled' : ''}>${st.installing ? L('Installazione…', 'Installing…') : L('Aggiorna ora', 'Update now')}</button>` : ''}</div></div>`;
    $('#u-check').onclick = async () => { await act(() => loc('/update/check', { method: 'POST' }), L('Controllo fatto', 'Checked')); draw(); };
    const back = $('#u-back');
    if (back) back.onclick = async () => {
      if (!(await sure(L(`Tornare alla ${beta} ufficiale? Prima salvo un backup completo delle impostazioni. Le funzioni arrivate dopo la ${beta} spariscono finché non aggiorni di nuovo; i client accesi tornano indietro da soli. Il servizio si riavvia: i client collegati aspettano qualche minuto.`, `Go back to the official ${beta}? A full settings backup is saved first. Functions added after ${beta} disappear until you update again; clients that are on go back by themselves. The service restarts: connected clients wait a few minutes.`)))) return;
      const show = updateScene(beta); show.at(0); if (await act(() => loc('/update/back', { method: 'POST' }))) await show.run(); show.close(); draw();
    };
    const i = $('#u-install');
    if (i) i.onclick = async () => { if ((await sure(L('Aggiornare ora? Il servizio si riavvia: i client collegati aspettano qualche secondo.', 'Update now? The service restarts: connected clients wait a few seconds.')))) { const show = updateScene(v(st.latest)); if (await act(() => loc('/update/install', { method: 'POST' }))) await show.run(); show.close(); draw(); } };
  }
  await draw();
}

// ------------------------------------------------------------ impostazioni (di questo PC)

// Il tema sta nel foglio di stile (lo adatta lanusb): si ricarica quello, con
// una dissolvenza, anche nelle altre finestre aperte.
const THEME = new BroadcastChannel('lanusb-theme');
THEME.onmessage = (e) => paintTheme(e.data);
function paintTheme(t) {
  const swap = () => new Promise((ok) => {
    const old = $('#css'), n = old.cloneNode();
    n.href = `/style.css?t=${t}-${Date.now()}`;
    n.onload = n.onerror = () => { old.remove(); ok(); };
    old.after(n);
    document.querySelector('meta[name=theme-color][media]').media = { auto: '(prefers-color-scheme: dark)', light: 'not all', dark: 'all' }[t];
  });
  if (document.startViewTransition && !fxCalm()) document.startViewTransition(swap);
  else swap();
}

async function pageSettings(main, _arg, alive) {
  const st = await call('/api/settings');
  if (!alive()) return;
  const role = st.role || '';
  const hasServer = role === 'server' || role === 'both';
  const hasClient = role === 'client' || role === 'both';
  const admin = { windows: L('Windows chiederà il permesso di amministratore.', 'Windows will ask for administrator permission.'), linux: L('Verrà chiesta la password di amministratore.', 'The administrator password will be asked.'), macos: L('macOS chiederà la password di amministratore.', 'macOS will ask for the administrator password.') }[S.os] || '';
  const cur = (st.autostart.client ? 'c' : '') + (st.autostart.server ? 's' : '');
  const opt = (v, t, d) => `<label class="choice"><input type="radio" name="as" value="${v}"><span><b>${t}${v === cur ? ` <span class="pill ok">${L('attivo', 'active')}</span>` : ''}</b><span class="meta">${d}</span></span></label>`;
  main.innerHTML = `<div class="head"><div><h1>${L('Impostazioni', 'Settings')}</h1><p class="sub">${L('Solo per questo PC', 'Only for this PC')} · LanUSB ${esc(S.version || '')}</p></div></div>
    <div class="card"><div class="name">${L('Aspetto', 'Appearance')}${tip('theme')}</div>
      <div class="themes" id="th" role="radiogroup" aria-label="${L('Tema', 'Theme')}">${[['auto', S.os === 'windows' ? L('Come Windows', 'Like Windows') : L('Come il sistema', 'Like the system')], ['light', L('Chiaro', 'Light')], ['dark', L('Scuro', 'Dark')]].map(([v, t]) => `<label class="theme ${v}"><input type="radio" name="th" value="${v}" ${(st.theme || 'auto') === v ? 'checked' : ''}><span class="th-win" aria-hidden="true"><i></i><i></i><i></i></span><b>${t}</b></label>`).join('')}</div></div>
    <div class="card"><div class="name">${L('Avvio automatico', 'Start automatically')}${tip('auto')}</div>
      ${st.installed ? `<p class="meta">${admin}</p>
      <div class="choices" id="as">
        ${opt('cs', L('Client e server', 'Client and server'), L('Usa e condivide i dispositivi.', 'Uses and shares the devices.'))}
        ${opt('c', L('Solo client', 'Client only'), L('Usa i dispositivi del server.', 'Uses the server devices.'))}
        ${opt('s', L('Solo server', 'Server only'), L('Condivide i dispositivi con gli altri PC.', 'Shares the devices with the other PCs.'))}
        ${opt('', L('Nessuno', 'None'), L('LanUSB parte solo quando lo apri.', 'LanUSB only starts when you open it.'))}
      </div>
      <div class="actions"><button class="btn p" type="button" id="as-save" disabled>${L('Salva', 'Save')}</button></div>
      ${st.window === null || st.window === undefined ? '' : `<label class="choice"><input type="checkbox" id="as-win" ${st.window ? 'checked' : ''} ${cur ? '' : 'disabled'}><span><b>${L('Apri anche la finestra di LanUSB', 'Also open the LanUSB window')}</b><span class="meta">${L('A ogni accesso. Senza, parte solo l’icona vicino all’orologio.', 'At every sign-in. Without it only the icon near the clock starts.')}</span></span></label>`}`
      : `<p class="meta">${L("LanUSB non è installato su questo PC (avviato dalla riga di comando): l'avvio automatico si sceglie dopo l'installazione.", 'LanUSB is not installed on this PC (started from the command line): automatic start can be chosen after installation.')}</p>`}
    </div>
    <div class="card" id="sc-card"><div class="name">${L('Scorciatoie', 'Shortcuts')}</div><p class="meta">${L('Lettura…', 'Reading…')}</p></div>
    <div class="card"><div class="name">${L('Pacchetto dei log', 'Log package')}${tip('logpack')}</div>
      <div class="actions"><button class="btn p" type="button" id="lp-make">${L('Crea pacchetto dei log…', 'Create log package…')}</button>${S.local ? `<a class="btn" href="#/principali">${L('Dove inviarlo…', 'Where to send it…')}</a>` : ''}</div></div>
    <div class="card"><div class="name"><label for="lingua">${L('Lingua', 'Language')}</label></div><p class="meta">${L('Della finestra di LanUSB su questo PC.', 'Of the LanUSB window on this PC.')}</p>
      <select id="lingua">${[['', L('Come il sistema', 'Like the system')], ...LINGUE].map(([v, t]) => `<option value="${v}"${v ? ` lang="${v}"` : ''} ${(st.language || '') === v ? 'selected' : ''}>${t}</option>`).join('')}</select></div>`;
  $('#lp-make').onclick = logPack;
  $('#lingua').onchange = async (e) => { if (await act(() => call('/api/settings/language', { method: 'POST', json: { language: e.target.value || null } }))) location.reload(); };
  main.querySelectorAll('input[name=th]').forEach((x) => (x.onchange = async () => {
    if (await act(() => call('/api/settings/theme', { method: 'POST', json: { theme: x.value } }))) { paintTheme(x.value); THEME.postMessage(x.value); }
  }));
  shortcutsCard($('#sc-card'), alive);
  if (!st.installed) return;
  const radios = [...main.querySelectorAll('input[name=as]')];
  const sel = radios.find((r) => r.value === cur);
  if (sel) sel.checked = true;
  const win = $('#as-win');
  if (win) win.onchange = async () => {
    if (!(await act(() => call('/api/settings/window', { method: 'POST', json: { on: win.checked } }), L('Salvato', 'Saved')))) win.checked = !win.checked;
  };
  const save = $('#as-save');
  radios.forEach((r) => (r.onchange = () => (save.disabled = r.value === cur)));
  save.onclick = async () => {
    const v = (radios.find((r) => r.checked) || {}).value || '';
    const wider = (v.includes('c') && !hasClient) || (v.includes('s') && !hasServer);
    const ask = [];
    if (v.includes('c') && !hasClient) ask.push(L('Questo PC diventa anche client: LanUSB aggiunge quello che serve per usare i dispositivi degli altri PC.', 'This PC also becomes a client: LanUSB adds what is needed to use the devices of other PCs.'));
    if (v.includes('s') && !hasServer) ask.push(L('Questo PC diventa anche server: i dispositivi USB collegati qui si potranno usare dagli altri PC. Da quel momento LanUSB non segue più la versione dell’altro server: si aggiorna per conto suo.', 'This PC also becomes a server: the USB devices plugged in here can be used from other PCs. From then on LanUSB no longer follows the version of the other server: it updates on its own.'));
    if (cur.includes('s') && !v.includes('s')) ask.push(L('Dal prossimo avvio gli altri PC non vedranno più i dispositivi collegati a questo.', 'From the next start the other PCs will no longer see the devices plugged into this one.'));
    if (wider) ask.push(L('Può volerci un minuto. I collegamenti in corso si interrompono per qualche secondo.', 'It can take a minute. Current connections stop for a few seconds.'));
    if (ask.length && !(await sure(ask.join('\n\n')))) return;
    save.disabled = true;
    save.textContent = wider ? L('Preparazione…', 'Preparing…') : L('Salvataggio…', 'Saving…');
    const r = await act(() => call('/api/settings/autostart', { method: 'POST', json: { client: v.includes('c'), server: v.includes('s') } }), L('Avvio automatico salvato', 'Automatic start saved'));
    if (r && r.problems) toast(L('Salvato, ma non tutto è andato a posto: ', 'Saved, but not everything went well: ') + r.problems, true);
    // La preparazione dura anche un minuto: via le copie lette nel frattempo.
    if (r) { CACHE.clear(); route(); }
    else { save.disabled = false; save.textContent = L('Salva', 'Save'); }
  };
}

// Scorciatoie di questo client: di default nessuna, ognuna si sceglie qui.
async function shortcutsCard(box, alive) {
  let data;
  try { data = await call('/api/shortcuts'); } catch (e) { box.innerHTML = `<div class="name">${L('Scorciatoie', 'Shortcuts')}</div><p class="meta">${esc(e.message)}</p>`; return; }
  if (!alive()) return;
  const av = data.available || {};
  let p = data.prefs || {};
  const menu = S.os === 'windows' ? L('menu Start', 'Start menu') : L('menu delle applicazioni', 'applications menu');
  // «Ctrl+Alt+Shift+U» → in italiano «Ctrl+Alt+Maiusc+U».
  const keyLabel = (k) => (k ? k.split('+').map((x) => (x === 'Shift' ? L('Maiusc', 'Shift') : x)).join('+') : L('nessuna', 'none'));
  const check = (id, on, t, d) => `<label class="choice"><input type="checkbox" id="${id}" ${on ? 'checked' : ''}><span><b>${t}</b>${d ? `<span class="meta">${d}</span>` : ''}</span></label>`;
  box.innerHTML = `<div class="name">${L('Scorciatoie', 'Shortcuts')}${tip('keys')}</div>
    ${av.hotkey ? `<div class="row"><span>${L('«Scollega tutto» da qualunque programma', '"Disconnect all" from any program')}</span>
      <input class="in" id="sc-key" readonly style="max-width:14em" value="${esc(keyLabel(p.disconnect_all))}" title="${L('Clicca e premi la combinazione (es. Ctrl+Alt+Maiusc+U). Canc per nessuna.', 'Click and press the combination (e.g. Ctrl+Alt+Shift+U). Delete for none.')}">
      <button class="btn" type="button" id="sc-key-none">${L('Nessuna', 'None')}</button></div>` : ''}
    <div class="choices">
      ${av.app_icon ? check('sc-app-menu', p.app_menu, L(`LanUSB nel ${menu}`, `LanUSB in the ${menu}`), '') : ''}
      ${av.app_icon ? check('sc-app-desktop', p.app_desktop, L('LanUSB sul desktop', 'LanUSB on the desktop'), '') : ''}
      ${av.print_menu ? check('sc-print', p.print_menu, L('«Stampa con LanUSB» nel tasto destro delle immagini', '"Print with LanUSB" in the right-click menu of pictures'), '') : ''}
      ${av.send_menu ? check('sc-send', p.send_menu, S.os === 'windows' ? L('«Un altro PC (LanUSB)» nel menu «Invia a» dei file', '"Another PC (LanUSB)" in the "Send to" menu of files') : L('«Invia con LanUSB» nel menu «Apri con» dei file', '"Send with LanUSB" in the "Open with" menu of files'), '') : ''}
      ${check('sc-apps-menu', p.remote_apps_menu, L(`Programmi remoti nel ${menu}`, `Remote programs in the ${menu}`), '')}
      ${check('sc-apps-desktop', p.remote_apps_desktop, L('Programmi remoti sul desktop', 'Remote programs on the desktop'), '')}
    </div>
    <div class="actions"><button class="btn p" type="button" id="sc-save" disabled>${L('Salva', 'Save')}</button></div>`;
  const save = box.querySelector('#sc-save');
  let key = p.disconnect_all || '';
  const dirty = () => (save.disabled = false);
  box.querySelectorAll('input[type=checkbox]').forEach((c) => (c.onchange = dirty));
  const keyIn = box.querySelector('#sc-key');
  if (keyIn) {
    keyIn.onkeydown = (e) => {
      e.preventDefault();
      if (e.key === 'Escape') { keyIn.blur(); return; }
      if (e.key === 'Delete' || e.key === 'Backspace') { key = ''; keyIn.value = keyLabel(''); dirty(); return; }
      const m = /^(Key([A-Z])|Digit([0-9])|(F[0-9]{1,2}))$/.exec(e.code);
      if (!m) return; // solo modificatori, o un tasto che non si può usare
      if (!(e.ctrlKey || e.altKey || e.metaKey)) { toast(L('Serve anche Ctrl, Alt o Win.', 'Ctrl, Alt or Win is needed too.'), true); return; }
      key = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Win', m[2] || m[3] || m[4]].filter(Boolean).join('+');
      keyIn.value = keyLabel(key);
      dirty();
    };
    box.querySelector('#sc-key-none').onclick = () => { key = ''; keyIn.value = keyLabel(''); dirty(); };
  }
  const val = (id) => { const c = box.querySelector('#' + id); return c ? c.checked : false; };
  save.onclick = async () => {
    save.disabled = true;
    const body = { disconnect_all: key, app_menu: val('sc-app-menu'), app_desktop: val('sc-app-desktop'), print_menu: val('sc-print'), send_menu: val('sc-send'), remote_apps_menu: val('sc-apps-menu'), remote_apps_desktop: val('sc-apps-desktop') };
    const r = await act(() => call('/api/shortcuts', { method: 'POST', json: body }));
    if (!r) { save.disabled = false; return; }
    p = r.prefs;
    if (r.errors && r.errors.length) toast(L('Salvate, con errori: ', 'Saved, with errors: ') + r.errors.join(' · '), true);
    else toast(L('Scorciatoie salvate', 'Shortcuts saved'));
  };
}

// ------------------------------------------------------------ diagnostica

async function pageDoctor(main, _arg, alive) {
  main.innerHTML = `<div class="head"><div><h1>${L('Diagnostica', 'Diagnostics')}</h1><p class="sub" id="doc-sub">${L('Quello che serve a LanUSB su questo PC, e cosa fare quando manca qualcosa.', 'What LanUSB needs on this PC, and what to do when something is missing.')}</p></div>
    <div class="actions doc-bar"><button class="btn" type="button" id="doc-export" disabled>${L('Esporta pacchetto diagnostico', 'Export diagnostic package')}</button>
    <button class="btn" type="button" id="doc-log" title="${L('Operazioni eseguite ed errori comparsi su questo PC nelle ultime 72 ore', 'Operations and errors on this PC in the last 72 hours')}">${L('Registro del client', 'Client log')}</button>
    <button class="btn" type="button" id="doc-fixall" hidden></button>
    <button class="btn" type="button" id="doc-notify" title="${L('Mostra una notifica di prova e controlla che l\'agente (icona nell\'area di notifica) sia attivo', 'Shows a test notification and checks that the agent (notification area icon) is running')}">${L('Prova notifica', 'Test notification')}</button>
    <button class="btn" type="button" id="doc-net" title="${L('Ritardo e velocità verso il server, e per che cosa bastano', 'Latency and speed to the server, and what they are enough for')}">${L('Prova la rete', 'Test the network')}</button>
    <button class="btn" type="button" id="doc-again">${L('Ripeti controlli', 'Run checks again')}</button></div></div><div id="doc"><p class="meta">${L('Controllo in corso (qualche secondo)…', 'Checking (a few seconds)…')}</p></div>`;
  $('#doc-again').onclick = () => { CACHE.delete('/api/doctor'); route(); };
  $('#doc-log').onclick = clientLog;
  $('#doc-net').onclick = async () => { if (await ensureConnected()) netTestDialog(); else toast(L('Nessun server collegato.', 'No server connected.'), true); };
  $('#doc-notify').onclick = async () => {
    const r = await act(() => call('/api/notify-test', { method: 'POST' }));
    if (!r) return;
    if (!r.ok) toast(L(`Notifica non mostrata: ${r.error}`, `Notification not shown: ${r.error}`), true);
    else toast(L('Notifica inviata. Se non compare, controlla «Non disturbare» nelle impostazioni di Windows.', 'Notification sent. If it does not appear, check "Do not disturb" in the Windows settings.'));
    if (!r.agent) toast(L("L'agente (icona nell'area di notifica, notifiche, richieste dei client) non era attivo: avviato ora.", 'The agent (notification area icon, notifications, client requests) was not running: started now.'), true);
  };
  const t0 = Date.now();
  const list = await call('/api/doctor');
  if (!alive()) return;
  // Dati in memoria: l'ora è quella del controllo vero.
  const c = CACHE.get('/api/doctor');
  if (c && c.t < t0) paintDoctor(list, c.secs || 0, c.t);
  else {
    const secs = (Date.now() - t0) / 1000;
    if (c) c.secs = secs;
    paintDoctor(list, secs, Date.now());
  }
}

function paintDoctor(list, secs, at = Date.now()) {
  const MARK = { ok: ['✓', 'ok'], warn: ['!', 'warn'], fail: ['✗', 'bad'] };
  const areas = [...new Set(list.map((c) => c.area))];
  const bad = list.filter((c) => c.status === 'fail').length;
  const warn = list.filter((c) => c.status === 'warn').length;
  const ok = list.length - bad - warn;
  const fixes = [...new Map(list.filter((c) => c.status !== 'ok' && c.fix && !c.fix.id.startsWith('page:')).map((c) => [c.fix.id, c.fix])).values()];
  const when = new Date(at).toLocaleTimeString(LOC, { hour: '2-digit', minute: '2-digit' });
  $('#doc-sub').textContent = L(`Ultimo controllo: oggi ${when}${secs ? ` · durata ${secs.toFixed(1).replace('.', ',')} s` : ''} · ${S.me.name}`, `Last check: today ${when}${secs ? ` · took ${secs.toFixed(1)} s` : ''} · ${S.me.name}`);
  // Riepilogo come nel mockup: stato generale, rete verso il principale, versione.
  const server = list.find((c) => / · \d+ ms$/.test(c.detail || ''));
  const inst = list.find((c) => /^LanUSB \d/.test(c.detail || ''));
  const tile = (title, big, small, cls) => `<div class="card tile"><div class="meta">${esc(title)}</div><div class="big ${cls || ''}">${esc(big)}</div><div class="meta">${esc(small)}</div></div>`;
  const tiles = [
    tile(L('Stato generale', 'Overall status'), bad ? L(`${bad} problemi`, `${bad} problems`) : warn ? L(`${warn} avvisi`, `${warn} warnings`) : L('Tutto a posto', 'All good'), L(`${ok} controlli ok, ${bad} errori, ${warn} avvisi`, `${ok} checks ok, ${bad} errors, ${warn} warnings`), bad ? 'bad' : warn ? 'warn' : 'ok'),
    server ? tile(L('Rete verso il server', 'Network to the server'), server.detail.split(' · ').pop(), server.name, server.status) : '',
    inst ? tile(L('Versione LanUSB', 'LanUSB version'), inst.detail.split(' · ')[0].replace('LanUSB ', ''), inst.detail.split(' · ').slice(1).join(' · '), '') : '',
    '<div class="card tile" id="doc-day" hidden></div>',
  ].join('');
  const fixAll = $('#doc-fixall');
  fixAll.hidden = fixes.length < 2;
  fixAll.className = 'btn p';
  fixAll.textContent = L(`Ripara tutto (${fixes.length})`, `Repair all (${fixes.length})`);
  fixAll.onclick = () => runFixes(fixes.map((f) => f.id), fixes.some((f) => f.admin));
  const exp = $('#doc-export');
  exp.disabled = false;
  exp.onclick = () => exportDoctor(list);
  // Due colonne come nel mockup, riempite in modo equilibrato.
  const h = [0, 0], side = areas.map((a) => { const n = list.filter((c) => c.area === a).length + 1.5, k = h[1] < h[0] ? 1 : 0; h[k] += n; return k; });
  const sum = (a) => { const n = list.filter((c) => c.area === a && c.status !== 'ok').length, f = list.some((c) => c.area === a && c.status === 'fail'); return n ? `<span class="pill ${f ? 'bad' : 'warn'}">${n} ${L('da vedere', 'to check')}</span>` : `<span class="pill ok">${L('a posto', 'fine')}</span>`; };
  $('#doc').innerHTML = `<div class="tiles">${tiles}</div>` +
    `<div class="doc-cols">${[0, 1].map((col) => `<section>${areas.filter((_, i) => side[i] === col).map((a) => `<h2 class="doc-t">${esc(a)} ${sum(a)}</h2><table><tbody>${list.filter((c) => c.area === a).map((c) => {
      const [m, cls] = MARK[c.status] || ['?', ''];
      const fx = c.status !== 'ok' && c.fix ? `<button class="btn" type="button" data-fix="${esc(c.fix.id)}" data-admin="${c.fix.admin ? 1 : ''}" title="${c.fix.admin ? esc(L('Chiede i permessi di amministratore', 'Asks for administrator rights')) : ''}">${c.fix.admin ? '🛡 ' : ''}${esc(c.fix.label)}</button>` : '';
      return `<tr><td style="width:2em"><span class="pill ${cls}">${m}</span></td><td><b>${esc(c.name)}</b><div class="meta">${esc(c.detail)}</div>${c.hint ? `<div class="hint">→ ${esc(c.hint)}</div>` : ''}</td><td class="fix-cell">${fx}</td></tr>`;
    }).join('')}</tbody></table>`).join('')}</section>`).join('')}</div>`;
  dayTile();
  document.querySelectorAll('[data-fix]').forEach((b) => (b.onclick = () => {
    const id = b.dataset.fix;
    if (id.startsWith('page:')) { location.hash = '#/' + id.slice(5); return; }
    runFixes([id], !!b.dataset.admin);
  }));
}

// Ultime 24 ore: lavori e passaggi annotati dal server.
async function dayTile() {
  const p = S.current && S.current.connected !== false ? await srv('/events?since=0').catch(() => null) : null;
  const box = $('#doc-day');
  if (!p || !box) return;
  const day = p.events.filter((e) => Date.now() - e.at < 86400000), n = (k) => day.filter((e) => e.event === k).length, failed = n('job_failed');
  box.innerHTML = `<div class="meta">${L('Ultime 24 ore', 'Last 24 hours')}</div><div class="big ${failed ? 'warn' : ''}">${n('granted')} ${L('usi', 'uses')} · ${n('job_done')} ${L('lavori', 'jobs')}</div><div class="meta">${failed ? L(`${failed} lavori non riusciti`, `${failed} failed jobs`) : L('Nessun lavoro fallito', 'No failed jobs')}</div>`;
  box.hidden = false;
}

async function runFixes(ids, admin) {
  document.querySelectorAll('[data-fix], #doc-fixall, #doc-again').forEach((b) => (b.disabled = true));
  toast(admin ? L('Riparazione in corso: conferma la richiesta di amministratore…', 'Repairing: confirm the administrator request…') : L('Riparazione in corso…', 'Repairing…'));
  const t0 = Date.now();
  try {
    const r = await call('/api/doctor/fix', { method: 'POST', json: { ids } });
    if (r.ok) toast(L('Riparato. Controlli ripetuti.', 'Repaired. Checks run again.'));
    else toast(r.error || L('Riparazione non riuscita', 'Repair failed'), true);
    if ($('#doc')) {
      CACHE.set('/api/doctor', { t: Date.now(), data: structuredClone(r.checks), secs: (Date.now() - t0) / 1000 });
      paintDoctor(r.checks, (Date.now() - t0) / 1000);
    }
  } catch (e) {
    toast(e.message, true);
  } finally {
    document.querySelectorAll('[data-fix], #doc-fixall, #doc-again').forEach((b) => (b.disabled = false));
  }
}

// Pacchetto dei log di tutti i PC: lo prepara il server, qui se ne segue
// la raccolta e si scarica.
async function logPack() {
  const r = await act(() => call('/api/logpack', { method: 'POST', json: { send: true } }));
  if (!r) return;
  const base = `/api/p/${r.target}/logs`;
  let open = true;
  const done = dialog(`<h3>${L('Pacchetto dei log', 'Log package')}</h3>
    <p id="lp-state">${L('Raccolta dei log dai PC accesi… (al massimo mezzo minuto)', 'Collecting the logs of the PCs that are on… (half a minute at most)')}</p>
    <div id="lp-list"></div><p id="lp-send"></p>
    <p class="meta">${L('Contiene nomi dei PC, indirizzi della rete locale e nomi dei lavori di stampa: non pubblicarlo. Nomi utente nei percorsi, e-mail e token vengono tolti.', 'It contains PC names, local network addresses and print job names: do not publish it. User names in paths, e-mails and tokens are removed.')}</p>
    <div class="dlg-actions"><button class="btn" value="">${L('Chiudi', 'Close')}</button><a class="btn p" id="lp-get" hidden>${L('Scarica lo ZIP', 'Download the ZIP')}</a></div>`).then(() => (open = false));
  let bad = 0;
  while (open) {
    let s = null;
    try { s = await call(base, { fresh: true }); bad = 0; } catch (e) { if (++bad > 5) { if ($('#lp-state')) $('#lp-state').textContent = e.message; break; } }
    const p = s && s.pack;
    if (!open || !$('#lp-state')) break;
    if (p && p.id !== r.id) { $('#lp-state').textContent = L('È stato chiesto un altro pacchetto: riprova.', 'Another package was requested: try again.'); break; }
    if (p) {
      const row = (n, cls, t) => `<tr><td><b>${esc(n)}</b></td><td><span class="pill ${cls}">${t}</span></td></tr>`;
      $('#lp-list').innerHTML = `<table><tbody>${row(L('Server', 'Server'), 'ok', L('raccolti', 'collected'))}${p.got.map((n) => row(n, 'ok', L('raccolti', 'collected'))).join('')}${p.waiting.map((n) => row(n, '', L('in attesa…', 'waiting…'))).join('')}${p.missing.map(([n]) => row(n, 'warn', L('non ha risposto (spento o da aggiornare)', 'no answer (off or to be updated)'))).join('')}</tbody></table>`;
      if (p.state === 'failed') { $('#lp-state').textContent = L('Pacchetto non riuscito: ', 'Package failed: ') + p.error; break; }
      if (p.state === 'ready') {
        $('#lp-state').innerHTML = `<b>${L('Pronto', 'Ready')}</b>: ${esc(p.file)} (${size(p.size)})`;
        const a = $('#lp-get');
        a.hidden = false;
        a.href = `${base}/${p.id}/file`;
        a.download = p.file;
        const t = $('#lp-send');
        if (p.send === 'sending') t.textContent = L('Invio in corso…', 'Sending…');
        else {
          if (p.send === 'sent') t.innerHTML = `<span class="pill ok">${L('Inviato', 'Sent')}</span> ${esc(s.dest || '')}`;
          else if (p.send === 'failed') t.innerHTML = `<span class="pill bad">${L('Non inviato', 'Not sent')}</span> ${esc(p.error || '')}`;
          else t.innerHTML = `<span class="meta">${L('Nessuna destinazione impostata sul server: scaricalo e mandalo tu.', 'No destination set on the server: download it and send it yourself.')}</span>`;
          break;
        }
      }
    }
    await new Promise((x) => setTimeout(x, 800));
  }
  await done;
}

// Destinazione dei pacchetti dei log: solo sul server, dove resta il token.
async function logDest(box) {
  let d;
  try { d = await loc('/admin/logs', { fresh: true }); } catch (_) { box.hidden = true; return; }
  const link = (u, t) => `<a href="${u}" target="_blank" rel="noopener noreferrer">${t}</a>`;
  box.innerHTML = `<h5>${L('Invio dei log', 'Sending the logs')}${tip('logs')}</h5>
    <ol class="meta">
      <li>${link('https://github.com/new?name=LanUSB-log&visibility=private', L('Crea un repository privato', 'Create a private repository'))} ${L('(es. LanUSB-log).', '(e.g. LanUSB-log).')}</li>
      <li>${link('https://github.com/settings/personal-access-tokens/new', L('Crea un token', 'Create a token'))}: ${L('«Only select repositories» → quel repository; permesso «Contents» → «Read and write».', '“Only select repositories” → that repository; permission “Contents” → “Read and write”.')}</li>
      <li>${L('Scrivili qui e premi «Prova e salva».', 'Enter them here and press “Test and save”.')}</li></ol>
    ${setRow('Repository', `<input id="ld-repo" value="${esc(d.repo)}" placeholder="${L('nome-utente/LanUSB-log', 'user-name/LanUSB-log')}">`, L('vuoto = non inviare', 'empty = do not send'))}
    ${setRow('Token', `<input type="password" id="ld-token" autocomplete="new-password" placeholder="${d.token_set ? L('già salvato', 'already saved') : 'github_pat_…'}">`)}
    ${setRow(L('Invio automatico', 'Automatic sending'), selectHtml('ld-auto', [['off', L('Solo quando creo un pacchetto', 'Only when I create a package')], ['daily', L('Ogni giorno', 'Every day')], ['weekly', L('Ogni settimana', 'Every week')]], d.auto), d.last_sent ? L(`ultimo invio: ${esc(d.last_sent)}`, `last sent: ${esc(d.last_sent)}`) : '', 'lauto')}
    <div class="actions"><button class="btn" type="button" id="ld-save">${L('Prova e salva', 'Test and save')}</button><button class="btn" type="button" id="ld-make">${L('Crea pacchetto adesso…', 'Create a package now…')}</button></div>`;
  $('#ld-make').onclick = logPack;
  $('#ld-save').onclick = async () => {
    const b = $('#ld-save');
    b.disabled = true;
    const body = { repo: $('#ld-repo').value.trim(), token: $('#ld-token').value.trim(), auto: box.querySelector('[name=ld-auto]').value };
    const ok = await act(() => loc('/admin/logs', { method: 'PUT', json: body }), body.repo ? L('Provato e salvato', 'Tested and saved') : L('Invio dei log spento', 'Log sending off'));
    b.disabled = false;
    if (ok) logDest(box);
  };
}

// Registro del client: ultime 72 ore, le righe più recenti in alto.
async function clientLog() {
  const get = async () => (await fetch('/api/client-log', { credentials: 'same-origin' })).text();
  let text = await get().catch(() => '');
  dialog(`<h2>${L('Registro del client', 'Client log')}</h2>
    <p class="meta">${L('Operazioni eseguite ed errori comparsi su questo PC. Si conservano solo le ultime 72 ore.', 'Operations and errors on this PC. Only the last 72 hours are kept.')}</p>
    <div class="cam-bar"><label><input type="checkbox" id="log-bad"> ${L('Solo avvisi ed errori', 'Only warnings and errors')}</label>
      <input type="search" id="log-find" placeholder="${L('Cerca…', 'Search…')}">
      <button class="btn" type="button" id="log-again">${L('Aggiorna', 'Refresh')}</button>
      <button class="btn" type="button" id="log-save">${L('Salva', 'Save')}</button>
      <button class="btn" type="button" id="log-dir">${L('Apri la cartella', 'Open the folder')}</button></div>
    <pre class="log-view" id="log-view" tabindex="0"></pre>
    <div class="dlg-actions"><button class="btn" value="">${L('Chiudi', 'Close')}</button></div>`, { wide: true, onOpen: () => {
    const paint = () => {
      const find = $('#log-find').value.trim().toLowerCase();
      // Una voce può avere più righe (traccia di un errore interno).
      const items = text.split(/\n(?=\d{4}-\d\d-\d\d )/).filter((x) => x.trim());
      const show = items.filter((x) => (!$('#log-bad').checked || /\] +(WARN|ERROR|CRASH) /.test(x)) && (!find || x.toLowerCase().includes(find)));
      $('#log-view').innerHTML = show.slice(-2000).reverse().map((x) => `<span class="${/\] +(ERROR|CRASH) /.test(x) ? 'l-bad' : /\] +WARN /.test(x) ? 'l-warn' : ''}">${esc(x.trimEnd())}</span>`).join('\n') || L('Nessuna voce.', 'No entries.');
    };
    $('#log-bad').onchange = paint;
    $('#log-find').oninput = paint;
    $('#log-find').onkeydown = (e) => { if (e.key === 'Enter') e.preventDefault(); };
    $('#log-again').onclick = async () => { text = await get().catch(() => text); paint(); };
    $('#log-dir').onclick = () => act(() => call('/api/open-dir', { method: 'POST', json: { dir: 'client-logs' } }));
    $('#log-save').onclick = () => {
      const a = document.createElement('a');
      a.href = URL.createObjectURL(new Blob([text], { type: 'text/plain;charset=utf-8' }));
      a.download = `lanusb-client-${new Date().toISOString().slice(0, 16).replace(/[:T]/g, '-')}.log`;
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 5000);
    };
    paint();
  } });
}

async function exportDoctor(list) {
  const mark = { ok: '✓', warn: '!', fail: '✗' };
  let txt = `LanUSB · ${L('pacchetto diagnostico', 'diagnostic package')}\n${new Date().toISOString()}\n${S.me.name} (${S.me.id})\n${navigator.userAgent}\n`;
  let area = '';
  for (const c of list) {
    if (c.area !== area) { area = c.area; txt += `\n${area}\n`; }
    txt += `  ${mark[c.status] || '?'} ${c.name}: ${c.detail}\n`;
    if (c.hint) txt += `      → ${c.hint}\n`;
    if (c.fix) txt += `      ⚙ lanusb doctor --fix ${c.fix.id}\n`;
  }
  txt += `\n--- JSON ---\n${JSON.stringify(list, null, 2)}\n`;
  // Log di questo PC (servizio, finestra, agente, comandi).
  try {
    const r = await fetch('/api/logs', { credentials: 'same-origin' });
    if (r.ok) txt += `\n--- LOG ---\n${await r.text()}\n`;
  } catch (_) {}
  const a = document.createElement('a');
  a.href = URL.createObjectURL(new Blob([txt], { type: 'text/plain;charset=utf-8' }));
  a.download = `lanusb-diagnostica-${(S.me.name || 'pc').replace(/[^\w.-]+/g, '_')}-${new Date().toISOString().slice(0, 16).replace(/[:T]/g, '-')}.txt`;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 5000);
}

// ------------------------------------------------------------ avvio

$('#conn').onclick = () => (location.hash = '#/principali');
$('#qs').onclick = palette;
window.addEventListener('hashchange', route);
// Segni di vita di questa finestra; alla chiusura lo si dice subito, così
// l'interfaccia non resta accesa e non si chiude mentre la finestra è solo
// nascosta (Chromium rallenta i timer delle finestre nascoste).
const WIN = Math.random().toString(36).slice(2) + Date.now().toString(36);
const ping = () => fetch(`/api/ping?w=${WIN}`, { method: 'POST', credentials: 'same-origin' }).catch(() => {});
setInterval(ping, 5000);
ping();
// Collegamento che dura quanto la finestra: dice a LanUSB che è aperta anche
// quando il browser ne ferma i timer, e alla finestra se LanUSB si chiude.
let leaving = false, lostBox = null, checking = false;
function lifeline() {
  const ws = new WebSocket(`ws://${location.host}/api/window?w=${WIN}`);
  ws.onmessage = (e) => {
    if (e.data !== 'close') return;
    lost(true);
    window.close();
  };
  ws.onclose = () => { if (!leaving && !lostBox) { checkAlive(); setTimeout(() => { if (!lostBox && !leaving) lifeline(); }, 3000); } };
}
const isAlive = async () => { try { return (await fetch('/api/alive', { credentials: 'same-origin', cache: 'no-store' })).ok; } catch { return false; } };
async function checkAlive() {
  if (checking || lostBox || leaving) return;
  checking = true;
  // Tre prove: un attimo di ritardo non è una chiusura.
  for (let i = 0; i < 3; i++) {
    if (await isAlive()) { checking = false; return; }
    await new Promise((r) => setTimeout(r, 700));
  }
  checking = false;
  if (!leaving) lost(false);
}
function lost(closed) {
  if (lostBox) return;
  const win = /Windows/.test(navigator.userAgent);
  const b = lostBox = document.createElement('dialog');
  b.className = 'lost';
  b.oncancel = (e) => e.preventDefault();
  b.innerHTML = `<div class="lost-box" role="alertdialog"><h2>${closed ? L('LanUSB è stato chiuso', 'LanUSB has been closed') : L('LanUSB si è chiuso o si sta aggiornando', 'LanUSB closed or is being updated')}</h2>
    <p>${win ? L('Appena riparte questa finestra si ricollega da sola.', 'As soon as it starts again this window reconnects by itself.') : L('Riaprilo dalla sua icona: questa finestra si ricollega da sola.', 'Open it again from its icon: this window reconnects by itself.')}</p>
    ${win ? `<div class="actions"><button class="btn p" type="button">${L('Riapri LanUSB', 'Open LanUSB again')}</button></div>` : ''}</div>`;
  document.body.append(b);
  b.showModal();
  let asked = 0;
  const btn = b.querySelector('button');
  if (btn) { btn.onclick = () => { asked = Date.now(); btn.disabled = true; btn.textContent = L('Apertura…', 'Opening…'); location.href = 'lanusb://open'; setTimeout(() => { btn.disabled = false; btn.textContent = L('Riapri LanUSB', 'Open LanUSB again'); }, 8000); }; btn.focus(); }
  const t = setInterval(async () => {
    if (!(await isAlive())) return;
    clearInterval(t);
    // Riaperto con il pulsante: c'è già la finestra nuova.
    if (asked) window.close();
    setTimeout(() => location.reload(), asked ? 400 : 0);
  }, 1500);
}
// Foto del dispositivo che non arriva: torna il modellino del tipo.
document.addEventListener('error', (e) => {
  const t = e.target;
  if (t && t.tagName === 'IMG' && t.dataset.kind && t.parentNode) {
    t.parentNode.classList.replace('photo', 'model');
    t.outerHTML = M3.html({ kind: t.dataset.kind });
  }
}, true);
document.addEventListener('visibilitychange', () => { if (!document.hidden) { ping(); checkAlive(); } });
lifeline();
window.addEventListener('pagehide', () => { leaving = true; }, { once: true });
window.addEventListener('pagehide', () => navigator.sendBeacon(`/api/bye?w=${WIN}`));
// Sul principale: avviso delle postazioni in attesa in ogni pagina.
setInterval(async () => {
  if (!S.local || document.hidden) return;
  try {
    let n = (await loc('/clients')).filter((c) => c.status === 'pending').length;
    try { n += (await loc('/m/devices')).filter((c) => c.status === 'pending').length; } catch (_) {}
    const b = $('#pending-badge'); b.hidden = !n; b.textContent = n;
  } catch (_) {}
}, 5000);

// Apertura: mentre i dispositivi si collegano al server la prima pagina è già
// disegnata, in piccolo, nello schermo del portatile in basso; poi la scena si
// ingrandisce attorno a quello schermo finché la pagina riempie la finestra.
// Dura quanto serve: lo schermo si accende solo a pagina pronta (`ready`), e
// intanto Wi‑Fi e dati continuano a correre; dopo 8 secondi si apre comunque.
function splashEnd(ready) {
  const s = $('#splash');
  if (!s) return;
  const app = $('.app'), root = document.documentElement;
  const drop = () => { s.remove(); root.classList.remove('boot'); app.getAnimations().forEach((a) => a.cancel()); };
  if (!root.classList.contains('boot')) return drop();
  const v = $('#sp-view').getBoundingClientRect(), W = innerWidth, H = innerHeight;
  const k = Math.min(v.width / W, v.height / H);
  // Angolo della pagina rimpicciolita e punto fermo dello zoom.
  const x = v.left + (v.width - W * k) / 2, y = v.top + (v.height - H * k) / 2, fx = x / (1 - k), fy = y / (1 - k);
  const scene = [], page = [], N = 48, SCENE = 900, ZOOM = 1120;
  for (let i = 0; i <= N; i++) {
    const t = i / N, e = (1 - Math.cos(Math.PI * t)) / 2, z = k ** -e;
    scene.push({ transform: `scale(${z})` });
    page.push({ transform: `translate(${fx + z * (x - fx)}px, ${fy + z * (y - fy)}px) scale(${z * k})` });
  }
  const svg = s.firstElementChild, r = svg.getBoundingClientRect(), t0 = performance.now();
  svg.style.transformOrigin = `${fx - r.left}px ${fy - r.top}px`;
  app.style.transformOrigin = '0 0';
  s.classList.add('go');
  const pics = () => Promise.all([...document.querySelectorAll('#view img')].map((i) => i.decode().catch(() => null)));
  Promise.race([ready.then(() => Promise.race([pics(), fxSleep(1500)])), fxSleep(8000)]).then(() => fxSleep(SCENE - (performance.now() - t0))).then(() => {
    if (innerWidth !== W || innerHeight !== H) return drop();
    const o = { duration: ZOOM, delay: 160, fill: 'both' };
    s.classList.add('on');
    app.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 140, fill: 'both' });
    app.animate(page, o);
    svg.animate(scene, o).finished.then(() => { drop(); app.style.transformOrigin = ''; });
  });
}
async function preload() {
  const quiet = (p) => p.catch(() => null);
  await Promise.all([quiet(call('/api/settings')), quiet(call('/api/shortcuts'))]);
  if (S.local) await Promise.all(['/admin', '/clients', '/update/status'].map((x) => quiet(loc(x))));
  // L'elenco dei programmi remoti e la rete solo con un server collegato.
  if (S.current) await Promise.all([quiet(srv(`/apps?client=${enc(S.me.name)}`)), quiet(srv(`/network?client=${enc(S.me.name)}`))]);
}
splashEnd(loadState().then(() => { const p = parseHash().page; const r = route(); if (!/^(float|app|stampa)$/.test(p)) r.then(() => setTimeout(preload, 50)); return r; }).catch((e) => ($('#view').innerHTML = `<div class="empty">${esc(e.message)}</div>`)));
