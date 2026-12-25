// LanUSB: tablet del negozio. Aspetta un lavoro dal PC, il cliente sceglie le
// foto, conferma, e il tablet torna libero. La scelta si salva sul server
// mentre si fa: se si spegne o cade la rete, riparte da dov'era.
'use strict';

const $ = (s, r = document) => r.querySelector(s), app = $('#app');
const ID = location.pathname.split('/').pop(), API = '/api/v1/t/' + encodeURIComponent(ID);
const esc = (s) => String(s == null ? '' : s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
/** Cose del tablet, non del cliente: la lingua scelta e la grandezza della griglia. */
const keep = { get: (k) => { try { return localStorage.getItem('lanusb-t-' + k) || ''; } catch (_) { return ''; } }, set: (k, v) => { try { localStorage.setItem('lanusb-t-' + k, v); } catch (_) { /* navigazione privata */ } } };

// I testi arrivano prima di tutto il resto, nella lingua scelta sul tablet.
const words = document.createElement('script'); words.src = '/m/lang.js?l=' + encodeURIComponent(keep.get('lang')); words.onload = () => start(); words.onerror = () => setTimeout(() => location.reload(), 5000); document.head.append(words);
const T = (it, en) => (LINGUA === 'it' ? it : LX(en, it));

const ICON = { y: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 20s-7.5-4.6-7.5-10.2A4.3 4.3 0 0 1 12 7.2a4.3 4.3 0 0 1 7.5 2.6C19.500 15.400 12 20 12 20z"/></svg>', m: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8.800 9a3.300 3.300 0 1 1 5 2.800c-1.200.8-1.800 1.400-1.800 2.900M12 18.500v.01"/></svg>', n: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18"/></svg>', back: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M15 5l-7 7 7 7"/></svg>', grid: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 4h6.500v6.500H4zM13.500 4H20v6.500h-6.500zM4 13.500h6.500V20H4zM13.500 13.500H20V20h-6.500z"/></svg>', cmp: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3.500 5h7v14h-7zM13.500 5h7v14h-7z"/></svg>' };

let J = null, key = '', where = '', name = '', sign = '';
/** Il giudizio di ogni foto ('y', 'm', 'n'), le copie per formato, le richieste. */
let vote = new Map(), copies = new Map(), notes = new Map(), who = '', note = '';
let filter = 'all', view = null, endTimer = 0;

function toast(t) { const b = $('#toast'); b.textContent = t; b.classList.add('on'); clearTimeout(toast.t); toast.t = setTimeout(() => b.classList.remove('on'), 3500); }
async function api(path, o = {}) {
  const r = await fetch(API + path, { method: o.method || 'GET', headers: { 'x-lanusb': '1', ...(o.json ? { 'content-type': 'application/json' } : {}) }, body: o.json ? JSON.stringify(o.json) : undefined, keepalive: !!o.last });
  if (!r.ok) { const e = new Error((await r.json().catch(() => ({}))).error || r.statusText); e.status = r.status; throw e; }
  return r.status === 204 ? null : r.json();
}
const src = (f, big) => `${API}/file/${encodeURIComponent(f.name)}?thumb=${big ? 3 : 1}&v=${J.turn}.${f.size}`;

// ------------------------------------------------------------ conti e scelta

const money = (c) => `${(c / 100).toLocaleString(LOC, { minimumFractionDigits: 2, maximumFractionDigits: 2 })} ${J.currency || '€'}`;
const of = (v) => J.files.filter((f) => vote.get(f.name) === v);
/** Senza un numero di foto compreso ogni foto scelta è una stampa: la prima misura, una copia. */
const needs = () => !J.quota && J.formats.length > 0;
const lines = (n) => copies.get(n) || (needs() ? new Map([[J.formats[0].name, 1]]) : new Map());
function sums() {
  const y = of('y'), over = J.quota ? Math.max(0, y.length - J.quota) : 0, by = J.formats.map((f) => ({ ...f, n: y.reduce((a, x) => a + (lines(x.name).get(f.name) || 0), 0) })).filter((f) => f.n);
  return { n: y.length, over, by, sum: over * (J.extra || 0) + by.reduce((a, f) => a + f.n * (f.price || 0), 0) };
}
const tag = (n) => (vote.get(n) !== 'y' ? '' : [...lines(n)].filter(([, k]) => k).map(([f, k]) => `${f} ×${k}`).join(', ')) + (notes.get(n) ? ' ✎' : '');
const data = () => ({ turn: J.turn, rev: J.rev, name: who, note, picks: of('y').map((f) => f.name), maybe: of('m').map((f) => f.name), no: of('n').map((f) => f.name), notes: Object.fromEntries(notes), order: of('y').flatMap((f) => [...lines(f.name)].filter(([, k]) => k).map(([format, k]) => ({ file: f.name, format, copies: k }))) });

// Si salva poco dopo ogni tocco; senza rete si riprova finché va.
const save = { timer: 0, dirty: false, busy: false };
function changed() { save.dirty = true; clearTimeout(save.timer); save.timer = setTimeout(flush, 500); }
async function flush() {
  clearTimeout(save.timer); if (!save.dirty || save.busy || !J) return; save.busy = true; save.dirty = false;
  try { await api('/draft', { method: 'PUT', json: data() }); } catch (e) { if (e.status !== 410 && e.status !== 404) { save.dirty = true; save.timer = setTimeout(flush, 2500); } } finally { save.busy = false; }
  if (save.dirty) { clearTimeout(save.timer); save.timer = setTimeout(flush, 500); }
}
addEventListener('pagehide', () => { if (save.dirty && J) api('/draft', { method: 'PUT', json: data(), last: true }).catch(() => {}); });

function choose(n, v) { if (vote.get(n) === v) vote.delete(n); else vote.set(n, v); changed(); }

// ------------------------------------------------------------- dal negozio

let misses = 0;
async function poll() {
  try {
    const r = await api('?key=' + encodeURIComponent(key)); misses = 0; net('');
    if (!r.same) news(r);
  } catch (e) {
    if (e.status === 404) { J = null; key = 'x'; where = ''; closeAll(); app.innerHTML = `<div class="stage idle"><div><img class="logo" src="/m/icon.svg" alt=""><h1>${T('Tablet scollegato', 'Tablet disconnected')}</h1><p>${esc(e.message)}</p></div></div>`; } else if (++misses > 2) net(e.status ? e.message : T('Senza rete: le scelte si salvano appena torna', 'No network: your choices are saved as soon as it is back'));
  }
}
function net(t) { const b = $('#net'); b.hidden = !t; b.textContent = t; }

function news(r) {
  key = r.key; name = r.name; sign = r.sign;
  if (!r.job) { J = null; save.dirty = false; clearTimeout(endTimer); closeAll(); return idle(); }
  const same = J && J.turn === r.job.turn, had = J; J = r.job;
  if (same) {
    // Il negozio ha aggiunto foto o cambiato i prezzi: la scelta resta com'è.
    const f = new Set(J.formats.map((x) => x.name)); copies.forEach((m, n) => { [...m.keys()].forEach((x) => { if (!f.has(x)) m.delete(x); }); if (!m.size && needs()) copies.delete(n); });
    if (had.files.length !== J.files.length) toast(T('Il negozio ha aggiornato le foto', 'The shop has updated the photos')); else if (had.rev !== J.rev) toast(T('Il negozio ha aggiornato formati o prezzi', 'The shop has updated formats or prices'));
    if (!view) ({ hello, home, review }[where] || (() => {}))(); return;
  }
  clearTimeout(endTimer); closeAll(); save.dirty = false; filter = 'all';
  const m = J.mine; vote = new Map([...m.picks.map((n) => [n, 'y']), ...m.maybe.map((n) => [n, 'm']), ...m.no.map((n) => [n, 'n'])]); notes = new Map(Object.entries(m.notes)); who = m.name; note = m.note;
  copies = new Map(); m.order.forEach((o) => { if (!copies.has(o.file)) copies.set(o.file, new Map()); copies.get(o.file).set(o.format, o.copies); });
  if (m.done) end(m.number); else hello();
}
function closeAll() { if (view) view.close(); document.querySelectorAll('.shade').forEach((x) => x.remove()); }

// ---------------------------------------------------------------- le pagine

function idle() {
  where = 'idle'; const app1 = navigator.standalone || matchMedia('(display-mode: standalone), (display-mode: fullscreen)').matches, ios = /iPad|iPhone|Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1, full = document.documentElement.requestFullscreen && !ios;
  app.innerHTML = `<div class="stage idle"><div><img class="logo" src="/m/icon.svg" alt=""><h1>${esc(sign || T('Benvenuto', 'Welcome'))}</h1><p>${T('Le tue foto si aprono qui tra un momento.', 'Your photos will open here in a moment.')}</p></div></div>
    <details class="prep"><summary>⚙ ${esc(name)}</summary><ol>${app1 ? '' : ios ? `<li>${T('Schermo intero: in Safari tocca Condividi, poi «Aggiungi alla schermata Home», e apri LanUSB da lì.', 'Full screen: in Safari tap Share, then “Add to Home Screen”, and open LanUSB from there.')}</li>` : ''}
    <li>${ios ? T('Sempre acceso: Impostazioni › Schermo e luminosità › Blocco automatico › Mai.', 'Always on: Settings › Display & Brightness › Auto-Lock › Never.') : T('Sempre acceso: nelle impostazioni dello schermo scegli il tempo di spegnimento più lungo.', 'Always on: in the display settings choose the longest screen timeout.')}</li>
    <li>${ios ? T('Il cliente non esce da qui: Impostazioni › Accessibilità › Accesso guidato. Poi apri questa pagina e premi tre volte il tasto laterale (o Home).', 'Customers cannot leave this page: Settings › Accessibility › Guided Access. Then open this page and triple-click the side (or Home) button.') : T('Il cliente non esce da qui: usa «Blocco su schermo» nelle impostazioni di sicurezza del tablet.', 'Customers cannot leave this page: use “App pinning” in the tablet’s security settings.')}</li></ol>${full && !app1 ? `<button class="btn" type="button" id="full">${T('Schermo intero', 'Full screen')}</button>` : ''}</details>`;
  if ($('#full')) $('#full').onclick = () => document.documentElement.requestFullscreen().then(idle, () => {});
}

const count = (n) => (n === 1 ? T('1 foto', '1 photo') : T(`${n} foto`, `${n} photos`));
function hello() {
  where = 'hello'; const first = who.split(' ')[0], some = [...J.files].filter((_, i, a) => a.length < 4 || i === 0 || i === a.length >> 1 || i === (a.length * 3) >> 2).slice(0, 3), begun = vote.size > 0;
  app.innerHTML = `<div class="stage"><div class="hello">${some.length === 3 ? `<div class="fan">${some.map((f) => `<img src="${esc(src(f))}" alt="">`).join('')}</div>` : ''}<h1>${first ? T(`Ciao ${esc(first)}!`, `Hello ${esc(first)}!`) : T('Ciao!', 'Hello!')}</h1>
    <p class="sub">${esc(J.title)} · ${count(J.files.length)}${J.quota ? `<br>${T(`Nel tuo servizio ne sono comprese <b>${J.quota}</b>`, `Your package includes <b>${J.quota}</b>`)}${J.extra ? T(`, ogni foto in più ${money(J.extra)}`, `, each extra photo ${money(J.extra)}`) : ''}` : ''}</p>
    <div class="how"><div><span class="bd y">${ICON.y}</span><span>${T('<b>Sì</b>, la voglio', '<b>Yes</b>, I want it')}</span></div><div><span class="bd m">${ICON.m}</span><span>${T('<b>Forse</b>, la riguardo dopo', '<b>Maybe</b>, I’ll look again later')}</span></div><div><span class="bd n">${ICON.n}</span><span>${T('<b>No</b>, questa no', '<b>No</b>, not this one')}</span></div></div>
    <button class="btn primary go" id="go" ${J.files.length ? '' : 'disabled'}>${begun ? T('Riprendi da dove eri', 'Continue where you left off') : T('Comincia', 'Start')}</button>
    <div class="langs">${LINGUE.map(([c, t]) => `<button type="button" lang="${c}" data-l="${c}" aria-pressed="${c === LINGUA}">${t}</button>`).join('')}</div></div></div>`;
  app.querySelectorAll('.fan img').forEach((i) => (i.onerror = () => i.remove()));
  app.querySelectorAll('[data-l]').forEach((b) => (b.onclick = async () => { keep.set('lang', b.dataset.l); await flush(); location.reload(); }));
  $('#go').onclick = () => { home(); const i = begun ? J.files.findIndex((f) => !vote.has(f.name)) : 0; if (i >= 0) open(J.files, i); };
}

const FILTERS = () => [['all', T('Tutte', 'All'), J.files], ['new', T('Da vedere', 'To see'), J.files.filter((f) => !vote.has(f.name))], ['y', T('Sì', 'Yes'), of('y')], ['m', T('Forse', 'Maybe'), of('m')], ['n', T('No', 'No'), of('n')]];
const SIZES = [5, 7, 3];
const cell = (f, i) => `<div class="cell ${vote.get(f.name) || ''}" data-i="${i}"><button type="button" class="ph" data-open="${i}" aria-label="${esc(f.name)}">${esc(f.name)}<img loading="lazy" decoding="async" src="${esc(src(f))}" alt=""></button><span class="tg">${esc(tag(f.name))}</span><button type="button" class="bd ${vote.get(f.name) || ''}" data-y="${i}" aria-pressed="${vote.get(f.name) === 'y'}" aria-label="${T('Sì', 'Yes')}: ${esc(f.name)}">${ICON[vote.get(f.name) || 'y']}</button></div>`;
/** Aggiorna una casella senza rifare la griglia. */
function redo(c, f) { const v = vote.get(f.name) || '', b = c.querySelector('.bd'); c.className = 'cell ' + v; b.className = 'bd ' + v; b.innerHTML = ICON[v || 'y']; b.setAttribute('aria-pressed', v === 'y'); c.querySelector('.tg').textContent = tag(f.name); }

function home() {
  const at = where === 'home' && $('.grid') ? $('.grid').scrollTop : 0; where = 'home'; let list = [];
  app.innerHTML = `<header class="hbar"><img class="logo" src="/m/icon.svg" alt=""><h1>${esc(J.title)}</h1><button class="ico" type="button" id="sz" aria-label="${T('Grandezza delle foto', 'Photo size')}">${ICON.grid}</button></header><nav class="chips"></nav><div class="grid"><div class="gg"></div></div><footer class="foot"><div class="cnt"></div><button class="btn primary" type="button" id="rv">${T('Rivedi e conferma', 'Review and confirm')}</button></footer>`;
  const g = $('.gg'), size = () => g.style.setProperty('--c', +keep.get('size') || 5); size();
  const chips = () => { const F = FILTERS(); $('.chips').innerHTML = F.map(([k, t, l]) => `<button type="button" data-f="${k}" aria-pressed="${k === filter}">${t}<b>${l.length}</b></button>`).join(''); $('.chips').querySelectorAll('button').forEach((b) => (b.onclick = () => { filter = b.dataset.f; fill(); $('.grid').scrollTop = 0; })); return F.find((x) => x[0] === filter)[2]; };
  const fill = () => { list = chips(); foot(); g.innerHTML = list.map(cell).join(''); const e = $('.nil'); if (e) e.remove(); if (!list.length) g.insertAdjacentHTML('afterend', `<p class="nil">${filter === 'new' ? T('Le hai viste tutte 🎉', 'You have seen them all 🎉') : T('Qui non c’è ancora niente', 'Nothing here yet')}</p>`); g.querySelectorAll('img').forEach((i) => (i.onerror = () => i.remove())); };
  g.onclick = (e) => { const y = e.target.closest('[data-y]'), o = e.target.closest('[data-open]'); if (y) { const f = list[y.dataset.y]; choose(f.name, 'y'); redo(y.parentNode, f); chips(); foot(); } else if (o) open(list, +o.dataset.open); };
  $('#sz').onclick = () => { keep.set('size', SIZES[(SIZES.indexOf(+keep.get('size') || 5) + 1) % SIZES.length]); size(); };
  $('#rv').onclick = review; hold($('.hbar .logo')); fill(); $('.grid').scrollTop = at;
}

/** «23 di 40», quante in più, quanto costa. */
function foot() {
  const c = $('.foot .cnt'); if (!c) return; const s = sums(), seen = J.files.filter((f) => vote.has(f.name)).length;
  c.innerHTML = `<b>${J.quota && !s.over ? T(`${s.n} di ${J.quota} scelte`, `${s.n} of ${J.quota} chosen`) : s.n === 1 ? T('1 scelta', '1 chosen') : T(`${s.n} scelte`, `${s.n} chosen`)}</b>${s.over ? `, ${T(`${s.over} in più`, `${s.over} extra`)}` : ''}${s.sum ? ` · <b>${money(s.sum)}</b>` : ''}${J.quota ? `<div class="meter ${s.over ? 'over' : ''}"><i></i></div>` : `<span>${T(`${seen} viste su ${J.files.length}`, `${seen} of ${J.files.length} seen`)}</span>`}`;
  const i = c.querySelector('i'); if (i) i.style.width = `${Math.min(100, s.n / J.quota * 100)}%`; const b = $('#rv'); if (b) b.disabled = !s.n;
}

/** Tenendo premuto il logo il negozio chiude il lavoro senza andare al PC. */
function hold(el) { let t; const off = () => clearTimeout(t); el.onpointerdown = () => { off(); t = setTimeout(leave, 1800); }; el.onpointerup = el.onpointerleave = el.onpointercancel = off; }
function leave() {
  const w = sheet(`<h2>${T('Chiudere questo lavoro?', 'Close this job?')}</h2><p class="muted">${T('La scelta fatta finora resta salvata: dal PC si può riprendere.', 'The choice made so far stays saved: it can be resumed from the PC.')}</p><div class="acts"><button class="btn" type="button" data-x>${T('Continua', 'Continue')}</button><button class="btn primary" type="button" data-ok>${T('Chiudi', 'Close')}</button></div>`);
  w.querySelector('[data-ok]').onclick = async () => { await flush(); free(); };
}
async function free() { const turn = J && J.turn; if (!turn) return; try { await api('/free', { method: 'POST', json: { turn } }); } catch (_) { /* si libera al prossimo giro */ return; } if (J && J.turn === turn) news({ key: '', name, sign, job: null }); }

function sheet(html) { const w = document.createElement('div'); w.className = 'shade'; w.innerHTML = `<div class="sheet" role="dialog" aria-modal="true">${html}</div>`; document.body.append(w); w.onclick = (e) => { if (e.target === w || e.target.closest('[data-x]')) { w.remove(); if (w.gone) w.gone(); } }; return w; }

/** Copie per formato e richieste di una foto. */
function options(f, then) {
  const m = new Map(vote.get(f.name) === 'y' ? lines(f.name) : needs() ? lines(f.name) : copies.get(f.name) || []);
  const w = sheet(`<div class="hd"><img src="${esc(src(f))}" alt=""><h2>${J.formats.length ? T('Copie e richieste', 'Copies and requests') : T('Una richiesta su questa foto', 'A request about this photo')}</h2></div>${J.formats.map((x, i) => `<div class="fr"><span>${esc(x.name)}${x.price ? `<small>${money(x.price)}</small>` : ''}</span><div class="stp"><button type="button" data-k="${i}" data-n="-1" aria-label="${T('Una in meno', 'One less')}: ${esc(x.name)}">−</button><b aria-live="polite"></b><button type="button" data-k="${i}" data-n="1" aria-label="${T('Una in più', 'One more')}: ${esc(x.name)}">+</button></div></div>`).join('')}
    <label class="f">${T('Cosa vorresti cambiare? (facoltativo)', 'What would you like changed? (optional)')}<textarea rows="2" maxlength="300" placeholder="${T('Es. in bianco e nero, più chiara', 'E.g. in black and white, brighter')}">${esc(notes.get(f.name) || '')}</textarea></label><div class="acts"><button class="btn primary" type="button" data-ok>${T('Fatto', 'Done')}</button></div>`);
  const draw = () => w.querySelectorAll('.stp').forEach((s, i) => { const n = m.get(J.formats[i].name) || 0; s.querySelector('b').textContent = n; s.classList.toggle('has', n > 0); s.querySelector('[data-n="-1"]').disabled = !n; }); draw();
  w.querySelectorAll('[data-k]').forEach((b) => (b.onclick = () => { const x = J.formats[b.dataset.k]; if (!x) return; m.set(x.name, Math.max(0, Math.min(99, (m.get(x.name) || 0) + +b.dataset.n))); if (!m.get(x.name)) m.delete(x.name); draw(); }));
  w.querySelector('[data-ok]').onclick = () => {
    const t = w.querySelector('textarea').value.trim(); if (t) notes.set(f.name, t); else notes.delete(f.name);
    if (m.size) { copies.set(f.name, m); vote.set(f.name, 'y'); } else copies.delete(f.name);
    changed(); w.remove(); then();
  };
  return w;
}

// ------------------------------------------------------------- foto grande

/** Due dita, doppio tocco e trascinamento sulle immagini di `imgs()`. */
function gestures(box, imgs, on) {
  const z = { s: 1, x: 0, y: 0 }, P = new Map(); let start = null, tap = 0, tx = 0, ty = 0, moved = false;
  const pane = () => { const i = imgs()[0]; return i ? i.parentNode.getBoundingClientRect() : box.getBoundingClientRect(); };
  const paint = () => { const r = pane(); z.s = Math.max(1, Math.min(6, z.s)); z.x = Math.min(0, Math.max(r.width * (1 - z.s), z.x)); z.y = Math.min(0, Math.max(r.height * (1 - z.s), z.y)); imgs().forEach((i) => (i.style.transform = z.s === 1 ? '' : `translate(${z.x}px, ${z.y}px) scale(${z.s})`)); };
  /** Il punto dentro il riquadro toccato: nel confronto sono due. */
  const local = (x, y) => { const e = imgs().map((i) => i.parentNode.getBoundingClientRect()).find((r) => x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) || pane(); return [x - e.left, y - e.top]; };
  const zoom = (x, y, s) => { const k = Math.max(1, Math.min(6, s)) / z.s; z.x = x - (x - z.x) * k; z.y = y - (y - z.y) * k; z.s *= k; paint(); };
  const mid = () => { const [a, b] = [...P.values()]; return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, d: Math.hypot(a.x - b.x, a.y - b.y) || 1 }; };
  box.onpointerdown = (e) => { if (e.target.closest('button')) return; try { box.setPointerCapture(e.pointerId); } catch (_) { /* puntatore già finito */ } P.set(e.pointerId, { x: e.clientX, y: e.clientY }); moved = P.size > 1; start = P.size === 2 ? { two: mid() } : { x: e.clientX, y: e.clientY, t: e.timeStamp }; if (P.size === 2) on.drag(0, true); };
  box.onpointermove = (e) => {
    const p = P.get(e.pointerId); if (!p) return; const dx = e.clientX - p.x, dy = e.clientY - p.y; p.x = e.clientX; p.y = e.clientY;
    if (P.size === 2) { const m = mid(), o = start.two || m, [x, y] = local(m.x, m.y); z.x += m.x - o.x; z.y += m.y - o.y; zoom(x, y, z.s * m.d / o.d); start = { two: m }; moved = true; return; }
    if (P.size !== 1 || start.x === undefined) return; if (Math.hypot(p.x - start.x, p.y - start.y) > 8) moved = true;
    if (z.s > 1) { z.x += dx; z.y += dy; paint(); } else if (moved) on.drag(p.x - start.x);
  };
  const up = (e) => {
    if (!P.delete(e.pointerId)) return; const s = start;
    if (P.size) { const p = [...P.values()][0]; start = z.s > 1 ? { x: p.x, y: p.y, t: e.timeStamp } : {}; return; }
    if (s.x === undefined) return; const dx = e.clientX - s.x;
    if (moved) { if (z.s === 1) on.drop(e.type === 'pointercancel' ? 0 : dx, e.timeStamp - s.t); return; }
    if (e.timeStamp - tap < 320 && Math.hypot(e.clientX - tx, e.clientY - ty) < 40) { tap = 0; const [x, y] = local(e.clientX, e.clientY); if (z.s > 1) { z.s = 1; paint(); } else zoom(x, y, 2.6); } else { tap = e.timeStamp; tx = e.clientX; ty = e.clientY; if (on.tap) on.tap(e); }
  };
  box.onpointerup = box.onpointercancel = up;
  box.onwheel = (e) => { e.preventDefault(); const [x, y] = local(e.clientX, e.clientY); zoom(x, y, z.s * (e.deltaY < 0 ? 1.2 : 1 / 1.2)); };
  return { reset() { z.s = 1; z.x = z.y = 0; paint(); }, paint, get zoomed() { return z.s > 1; } };
}

/** La foto a tutto schermo, dentro l'elenco `list` com'è adesso. */
function open(list, i) {
  list = [...list]; const v = document.createElement('div'), saw = new Map(); v.className = 'view'; v.setAttribute('role', 'dialog'); v.setAttribute('aria-modal', 'true');
  v.innerHTML = `<div class="top2"><button class="ico" type="button" id="vx" aria-label="${T('Torna alle foto', 'Back to the photos')}">${ICON.back}</button><div class="t"><b></b><small></small></div><button class="ico" type="button" id="vc" aria-pressed="false" aria-label="${T('Confronta due foto', 'Compare two photos')}" title="${T('Confronta due foto', 'Compare two photos')}">${ICON.cmp}</button><button class="pill2" type="button" id="vo"></button></div><div class="pics"></div>
    <div class="vote">${[['n', T('No', 'No')], ['m', T('Forse', 'Maybe')], ['y', T('Sì', 'Yes')]].map(([k, t]) => `<button type="button" class="${k}" data-v="${k}">${ICON[k]}${t}</button>`).join('')}</div><div class="strip">${list.map((f, k) => `<button type="button" data-s="${k}" aria-label="${esc(f.name)}"><img loading="lazy" decoding="async" src="${esc(src(f))}" alt=""></button>`).join('')}</div>`;
  document.body.append(v); const box = $('.pics', v), W = () => box.clientWidth; let cmp = null, G = null, busy = false, shown = null;
  /** Prima la piccola, che c'è già; poi la grande, quando arriva. */
  const load = (im, f) => { im.src = src(f); im.dataset.n = f.name; if (saw.has(f.name)) { im.src = src(f, true); return; } const b = new Image(); b.onload = () => { saw.set(f.name, 1); if (im.dataset.n === f.name) im.src = b.src; }; b.src = src(f, true); };
  const single = () => {
    box.innerHTML = '<div class="track"></div>'; const tr = $('.track', box);
    const put = () => { tr.className = 'track'; tr.style.transform = ''; tr.innerHTML = ''; for (const d of [-1, 0, 1]) { const f = list[i + d]; if (!f) continue; const s = document.createElement('div'); s.className = 'slide'; s.style.transform = `translateX(${d * 100}%)`; const im = new Image(); im.alt = ''; im.onerror = () => { s.innerHTML = `<span class="bad">${esc(f.name)}</span>`; }; s.append(im); tr.append(s); if (d) { im.src = src(f, saw.has(f.name)); im.dataset.n = f.name; } else load(im, f); if (!d) s.id = 'cur'; } G.reset(); [2, -1, 1].forEach((d) => { const f = list[i + d]; if (f && !saw.has(f.name)) { const b = new Image(); b.onload = () => saw.set(f.name, 1); b.src = src(f, true); } }); };
    G = gestures(box, () => [...box.querySelectorAll('#cur img')], {
      drag: (dx, off) => { if (busy) return; const edge = (dx > 0 && !i) || (dx < 0 && i === list.length - 1); tr.className = 'track'; tr.style.transform = off ? '' : `translateX(${edge ? dx / 3 : dx}px)`; },
      drop: (dx, ms) => slide(Math.abs(dx) > W() * 0.22 || (Math.abs(dx) > 40 && ms < 260) ? (dx < 0 ? 1 : -1) : 0),
    });
    const slide = (d) => { if (busy) return; if (!list[i + d]) d = 0; busy = true; G.reset(); tr.className = 'track ease'; void tr.offsetWidth; tr.style.transform = `translateX(${-d * 100}%)`; const fin = () => { if (!busy) return; busy = false; if (!v.isConnected || cmp) return; i += d; if (d) put(); else { tr.className = 'track'; tr.style.transform = ''; } state(); }; tr.addEventListener('transitionend', fin, { once: true }); setTimeout(fin, 300); };
    v.go = slide; put();
  };
  const both = () => {
    box.innerHTML = '<div class="cmp">' + [0, 1].map((k) => `<div class="pane" data-p="${k}"><span class="nn"></span><img alt=""><button type="button" class="bd" data-b="${k}"></button></div>`).join('') + '</div>'; const P = [...box.querySelectorAll('.pane')];
    v.go = (d) => { const n = cmp.at[cmp.on] + d; if (list[n]) { cmp.at[cmp.on] = n; pair(); state(); } };
    const pair = () => P.forEach((p, k) => { const f = list[cmp.at[k]], im = p.querySelector('img'); if (im.dataset.n !== f.name) load(im, f); });
    G = gestures(box, () => P.map((p) => p.querySelector('img')), { drag: () => {}, drop: (dx) => { if (Math.abs(dx) > 60) v.go(dx < 0 ? 1 : -1); }, tap: (e) => { const p = document.elementsFromPoint(e.clientX, e.clientY).find((x) => x.classList.contains('pane')); if (p) { cmp.on = +p.dataset.p; i = cmp.at[cmp.on]; state(); } } });
    box.querySelectorAll('[data-b]').forEach((b) => (b.onclick = () => { cmp.on = +b.dataset.b; i = cmp.at[cmp.on]; choose(list[i].name, 'y'); state(); })); v.pair = pair; pair();
  };
  const state = () => {
    if (cmp) i = cmp.at[cmp.on]; const f = list[i], n = f.name;
    $('.t b', v).textContent = `${i + 1} / ${list.length}`; $('.t small', v).textContent = n; $('#vo', v).textContent = tag(n) || (J.formats.length ? T('Copie e richieste', 'Copies and requests') : T('Richiesta', 'Request')); $('#vc', v).setAttribute('aria-pressed', !!cmp);
    v.querySelectorAll('[data-v]').forEach((b) => { const on = vote.get(n) === b.dataset.v; b.classList.toggle('on', on); b.setAttribute('aria-pressed', on); });
    v.querySelectorAll('.strip button').forEach((b, k) => { b.className = `${vote.get(list[k].name) || ''}${k === i || (cmp && cmp.at.includes(k)) ? ' cur' : ''}`; });
    if (cmp) box.querySelectorAll('.pane').forEach((p, k) => { const x = list[cmp.at[k]].name, b = p.querySelector('.bd'); p.classList.toggle('act', k === cmp.on); p.querySelector('.nn').textContent = `${cmp.at[k] + 1}`; b.className = 'bd ' + (vote.get(x) || ''); b.innerHTML = ICON[vote.get(x) || 'y']; b.setAttribute('aria-label', `${T('Sì', 'Yes')}: ${x}`); });
    const s = $(`[data-s="${i}"]`, v), st = $('.strip', v); if (s && shown !== i) { st.scrollTo({ left: s.offsetLeft - st.clientWidth / 2 + 31, behavior: shown === null || Math.abs(shown - i) > 8 ? 'auto' : 'smooth' }); shown = i; }
  };
  v.querySelectorAll('[data-v]').forEach((b) => (b.onclick = () => {
    if (busy) return; const n = list[i].name, k = b.dataset.v; choose(n, k); state(); if (vote.get(n) !== k || cmp) return;
    const f = document.createElement('span'); f.className = `flash bd ${k}`; f.innerHTML = ICON[k]; box.append(f); setTimeout(() => f.remove(), 450);
    // Dopo il giudizio si passa da soli alla prossima.
    setTimeout(() => { if (!v.isConnected || cmp || list[i].name !== n) return; if (list[i + 1]) v.go(1); else { close(); toast(T('Erano tutte: ora rivedi le tue scelte', 'That was the last one: now review your choices')); } }, 260);
  }));
  $('.strip', v).onclick = (e) => { const b = e.target.closest('[data-s]'); if (!b || busy) return; if (cmp) { cmp.at[cmp.on] = +b.dataset.s; v.pair(); } else { i = +b.dataset.s; single(); } state(); };
  $('#vc', v).onclick = () => { if (list.length < 2 || busy) return; if (cmp) { i = cmp.at[cmp.on]; cmp = null; single(); } else { cmp = { at: list[i + 1] ? [i, i + 1] : [i - 1, i], on: list[i + 1] ? 0 : 1 }; both(); } state(); };
  $('#vo', v).onclick = () => options(list[i], state);
  const keys = (e) => { if ($('.shade')) return; const k = { ArrowLeft: () => v.go(-1), ArrowRight: () => v.go(1), Escape: close }[e.key]; if (k) k(); }, turn = () => G.reset(); addEventListener('keydown', keys); addEventListener('resize', turn);
  const from = where, close = () => { if (!v.isConnected) return; v.remove(); view = null; removeEventListener('keydown', keys); removeEventListener('resize', turn); if (J) { if (from === 'review') review(); else home(); const c = $(`.cell [aria-label="${CSS.escape(list[i].name)}"]`); if (c) c.scrollIntoView({ block: 'nearest' }); } };
  $('#vx', v).onclick = close; view = { close: () => { const k = J; J = null; close(); J = k; } }; single(); state(); $('#vx', v).focus({ preventScroll: true });
}

// ----------------------------------------------------------------- conferma

function review() {
  where = 'review'; const s = sums(), y = of('y'), m = of('m').length; if (!y.length) return home();
  const less = J.quota - s.n;
  app.innerHTML = `<header class="hbar"><button class="ico" type="button" id="bk" aria-label="${T('Torna alle foto', 'Back to the photos')}">${ICON.back}</button><h1>${T('La tua scelta', 'Your choice')}</h1></header><div class="rev"><div>${m ? `<div class="tip">${m === 1 ? T('Hai ancora 1 foto in forse.', 'You still have 1 photo marked as maybe.') : T(`Hai ancora ${m} foto in forse.`, `You still have ${m} photos marked as maybe.`)}<br><button class="btn" type="button" id="mb">${m === 1 ? T('Riguardala', 'Look at it again') : T('Riguardale', 'Look at them again')}</button></div>` : ''}${J.quota && less > 0 ? `<div class="tip">${less === 1 ? T('Ne puoi scegliere ancora 1 senza spendere di più.', 'You can choose 1 more at no extra cost.') : T(`Ne puoi scegliere ancora ${less} senza spendere di più.`, `You can choose ${less} more at no extra cost.`)}</div>` : ''}<div class="gg">${y.map(cell).join('')}</div></div>
    <section class="sum"><div class="ln"><span>${T('Foto scelte', 'Photos chosen')}</span><b>${s.n}${J.quota ? ` / ${J.quota}` : ''}</b></div>${s.over ? `<div class="ln"><span>${T(`${s.over} in più`, `${s.over} extra`)}${J.extra ? ` × ${money(J.extra)}` : ''}</span><b>${J.extra ? money(s.over * J.extra) : ''}</b></div>` : ''}${s.by.map((f) => `<div class="ln"><span>${esc(f.name)} × ${f.n}</span><b>${f.price ? money(f.n * f.price) : ''}</b></div>`).join('')}${s.sum ? `<div class="ln tot"><span>${J.quota ? T('Da aggiungere', 'To add') : T('Totale', 'Total')}</span><span>${money(s.sum)}</span></div>` : ''}
    <label class="f">${T('Il tuo nome', 'Your name')}<input type="text" id="nm" maxlength="60" autocomplete="off" autocorrect="off" value="${esc(who)}"></label><label class="f">${T('Altre richieste (facoltativo)', 'Other requests (optional)')}<textarea id="nt" rows="2" maxlength="1000">${esc(note)}</textarea></label><button class="btn primary" type="button" id="ok">${T('Conferma la scelta', 'Confirm the choice')}</button></section></div>`;
  app.querySelectorAll('.gg img').forEach((i) => (i.onerror = () => i.remove()));
  $('#bk').onclick = home; if ($('#mb')) $('#mb').onclick = () => { filter = 'm'; home(); open(of('m'), 0); };
  $('.rev .gg').onclick = (e) => { const b = e.target.closest('[data-y]'), o = e.target.closest('[data-open]'); if (b) { choose(y[b.dataset.y].name, 'y'); const t = $('.rev').scrollTop; review(); if ($('.rev')) $('.rev').scrollTop = t; } else if (o) open(y, +o.dataset.open); };
  $('#nm').oninput = (e) => { who = e.target.value.trim(); changed(); }; $('#nt').oninput = (e) => { note = e.target.value.trim(); changed(); };
  $('#ok').onclick = async () => {
    if (!who) { $('#nm').focus(); return toast(T('Scrivi il tuo nome: serve al banco per trovarti', 'Write your name so the shop can find you')); }
    const b = $('#ok'); b.disabled = true; clearTimeout(save.timer); save.dirty = false; while (save.busy) await new Promise((r) => setTimeout(r, 50));
    try { const r = await api('/done', { method: 'POST', json: data() }); end(r.number); } catch (e) { save.dirty = true; changed(); if (b.isConnected) b.disabled = false; toast(e.status ? e.message : T('Senza rete: riprova tra un momento', 'No network: try again in a moment')); if (e.status === 409) { key = ''; poll(); } }
  };
}

function end(number) {
  where = 'end'; closeAll(); $('#toast').classList.remove('on'); const turn = J.turn, s = sums();
  app.innerHTML = `<div class="stage"><div class="end"><div class="ok">✓</div><h1>${who ? T(`Grazie ${esc(who.split(' ')[0])}!`, `Thank you ${esc(who.split(' ')[0])}!`) : T('Grazie!', 'Thank you!')}</h1><p>${count(s.n)}${s.sum ? ` · ${money(s.sum)}` : ''}</p>${number ? `<div class="num"><span>${T('Il tuo numero', 'Your number')}</span><b>${number}</b></div>` : ''}<p class="back">${T('Puoi ridare il tablet al banco.', 'You can hand the tablet back at the counter.')}</p><div class="stack"><button class="btn" type="button" id="again">${T('Voglio cambiare qualcosa', 'I want to change something')}</button></div></div></div>`;
  hold($('.end .ok')); $('#again').onclick = () => { clearTimeout(endTimer); home(); };
  // Poi torna libero per il prossimo cliente, senza le foto di questo.
  clearTimeout(endTimer); endTimer = setTimeout(() => { if (J && J.turn === turn && where === 'end') free(); }, 60000);
}

// Doppio tocco e pizzico li usa la foto, non la pagina.
for (const e of ['gesturestart', 'contextmenu', 'dragstart']) document.addEventListener(e, (x) => { if (!/^(INPUT|TEXTAREA)$/.test(x.target.tagName)) x.preventDefault(); }, { passive: false });
let lock = null; const wake = async () => { try { if (!lock || lock.released) lock = navigator.wakeLock && await navigator.wakeLock.request('screen'); } catch (_) { /* solo in HTTPS */ } };
document.addEventListener('visibilitychange', () => { if (!document.hidden) { wake(); poll(); } }); document.addEventListener('pointerdown', wake);
async function start() { document.documentElement.lang = LINGUA; wake(); for (;;) { if (!document.hidden) await poll(); await new Promise((r) => setTimeout(r, 2000)); } }
