// LanUSB: pagina di un cliente. Manda le sue foto, oppure guarda quelle
// preparate per lui, sceglie e scarica. Niente da installare, niente accesso.
'use strict';

const LANGS = ['it', 'en', 'de', 'fr', 'es'];
const LN = Math.max(0, LANGS.indexOf((navigator.languages || [navigator.language]).map((l) => l.slice(0, 2).toLowerCase()).find((l) => LANGS.includes(l)) || 'en'));
document.documentElement.lang = LANGS[LN];
/** Un testo nelle cinque lingue, nell'ordine di LANGS. */
const T = (...t) => t[LN];
const $ = (s, r = document) => r.querySelector(s);
const esc = (s) => String(s == null ? '' : s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const main = $('#main'), ID = location.pathname.split('/').pop(), API = '/api/v1/c/' + encodeURIComponent(ID);
let I = null;

function toast(t) { const b = $('#toast'); b.textContent = t; b.classList.add('on'); clearTimeout(toast.t); toast.t = setTimeout(() => b.classList.remove('on'), 4000); }

const store = { get: (k) => { try { return localStorage.getItem('lanusb-c-' + ID + k) || ''; } catch (_) { return ''; } }, set: (k, v) => { try { localStorage.setItem('lanusb-c-' + ID + k, v); } catch (_) { /* navigazione privata */ } } };
const newId = () => [...crypto.getRandomValues(new Uint8Array(8))].map((x) => x.toString(16).padStart(2, '0')).join('');
let who = store.get('id'); if (!/^[0-9a-f]{16}$/.test(who)) { who = newId(); store.set('id', who); }

async function api(path, o = {}) {
  const r = await fetch(API + path, { method: o.method || 'GET', headers: { 'x-lanusb': '1', ...(o.json ? { 'content-type': 'application/json' } : {}) }, body: o.json ? JSON.stringify(o.json) : undefined });
  if (!r.ok) { const e = new Error((await r.json().catch(() => ({}))).error || r.statusText); e.status = r.status; throw e; }
  return r.status === 204 ? null : r.json();
}

(async () => {
  try { I = await api(''); } catch (e) {
    $('#gt').textContent = 'LanUSB'; main.innerHTML = `<div class="fine"><div class="ok">⌛</div><h2>${T('Collegamento non disponibile', 'Link not available', 'Link nicht verfügbar', 'Lien indisponible', 'Enlace no disponible')}</h2><p class="muted">${esc(e.status ? e.message : T('Il telefono è collegato al Wi‑Fi giusto?', 'Is the phone on the right Wi‑Fi?', 'Ist das Telefon im richtigen WLAN?', 'Le téléphone est-il sur le bon Wi‑Fi ?', '¿El teléfono está en el Wi‑Fi correcto?'))}</p></div>`; return;
  }
  document.title = I.title; $('#gt').textContent = I.title; $('#gs').textContent = I.server;
  // Chi riapre la pagina ritrova il suo ordine.
  const o = await api('/done/' + who).catch(() => ({}));
  if (o.done) end(o.name, o.number); else if (I.kind === 'take') take(); else give();
})();

const who2 = () => `<label class="f">${T('Il tuo nome', 'Your name', 'Ihr Name', 'Votre nom', 'Tu nombre')}<input type="text" id="nm" maxlength="60" autocomplete="name" value="${esc(store.get('nm'))}"></label>`;
const note = (ph) => `<label class="f">${T('Richieste (facoltativo)', 'Requests (optional)', 'Wünsche (optional)', 'Demandes (facultatif)', 'Peticiones (opcional)')}<textarea id="nt" rows="2" maxlength="1000" placeholder="${esc(ph)}"></textarea></label>`;

// --------------------------------------------------------- formato e copie

const money = (c) => `${(c / 100).toLocaleString(LANGS[LN], { minimumFractionDigits: 2, maximumFractionDigits: 2 })} ${I.currency || '€'}`;
/** Formato e copie: una scelta per tutte, e quella diversa di qualche foto. */
function ordering(paint) {
  const F = I.formats, all = { f: F.length ? F[0].name : '', n: 1 }, by = new Map();
  const opts = (v) => F.map((x) => `<option ${x.name === v ? 'selected' : ''} value="${esc(x.name)}">${esc(x.name)}${x.price ? ` · ${money(x.price)}` : ''}</option>`).join('');
  const box = (c) => `<div class="fc"><label class="f">${T('Formato', 'Size', 'Format', 'Format', 'Formato')}<select>${opts(c.f)}</select></label><div class="f">${T('Copie', 'Copies', 'Abzüge', 'Tirages', 'Copias')}<div class="stp"><button type="button" data-n="-1" aria-label="−">−</button><b aria-live="polite">${c.n}</b><button type="button" data-n="1" aria-label="+">+</button></div></div></div>`;
  const wire = (r, c, ch) => { r.querySelector('select').onchange = (e) => { c.f = e.target.value; ch(); }; r.querySelectorAll('[data-n]').forEach((b) => (b.onclick = () => { c.n = Math.max(1, Math.min(99, c.n + +b.dataset.n)); r.querySelector('.stp b').textContent = c.n; ch(); })); };
  return {
    on: F.length > 0, of: (k) => by.get(k) || all, drop: (k) => by.delete(k),
    html: F.length ? `<div class="card" id="fa"><b>${T('Per tutte le foto', 'For all photos', 'Für alle Fotos', 'Pour toutes les photos', 'Para todas las fotos')}</b>${box(all)}<p class="small muted" id="tot"></p></div>` : '',
    wire() { if (F.length) wire($('#fa'), all, paint); },
    total(keys) { if (!F.length) return; const n = keys.reduce((a, k) => a + this.of(k).n, 0), c = keys.reduce((a, k) => a + this.of(k).n * ((F.find((x) => x.name === this.of(k).f) || {}).price || 0), 0); $('#tot').textContent = `${n} ${n === 1 ? T('stampa', 'print', 'Abzug', 'tirage', 'copia') : T('stampe', 'prints', 'Abzüge', 'tirages', 'copias')}${c ? ` · ${money(c)} ${T('da pagare al banco', 'to pay at the counter', 'am Tresen zu zahlen', 'à régler au comptoir', 'a pagar en el mostrador')}` : ''}`; },
    tag(k) { const c = this.of(k); return `${c.f} ×${c.n}`; },
    /** Una foto con formato o copie sue. */
    edit(k, src) {
      const c = { ...this.of(k) }, w = document.createElement('div'); w.className = 'shade'; w.innerHTML = `<div class="sheet" role="dialog" aria-modal="true"><div class="row">${src ? `<img src="${src}" alt="">` : ''}<b class="grow">${T('Solo questa foto', 'Only this photo', 'Nur dieses Foto', 'Seulement cette photo', 'Solo esta foto')}</b></div>${box(c)}<button class="btn primary block">OK</button></div>`; document.body.append(w);
      wire(w, c, () => {}); w.querySelector('.btn').onclick = () => { by.set(k, c); w.remove(); paint(); }; w.onclick = (e) => { if (e.target === w) w.remove(); }; w.querySelector('.btn').focus();
    },
  };
}

// ------------------------------------------------------------- manda foto

const fmt = (b) => (b >= 1e6 ? (b / 1e6).toFixed(1) + ' MB' : Math.max(1, Math.round(b / 1e3)) + ' KB');

function take() {
  const list = []; let busy = false, lock = null; const ord = ordering(() => paint());
  main.innerHTML = `<label class="pickbox"><span class="big">📷</span><b>${T('Scegli le foto', 'Choose photos', 'Fotos auswählen', 'Choisir les photos', 'Elige las fotos')}</b><span class="small muted">${T('Anche tante insieme, e PDF', 'Many at once, and PDFs too', 'Auch viele auf einmal, auch PDF', 'Plusieurs à la fois, et des PDF', 'Muchas a la vez, y también PDF')}</span><input type="file" id="fl" multiple accept="${/iP(hone|ad|od)|Macintosh/.test(navigator.userAgent) ? 'image/jpeg,image/png' : 'image/*'},application/pdf,video/mp4,video/quicktime"></label>
    <div class="gg" id="gg"></div><p class="small muted center" id="st"></p>${ord.html}<div class="card">${who2()}${note(T('Es. 10×15, 2 copie di ognuna, lucide', 'E.g. 4×6 in, 2 copies each, glossy', 'Z. B. 10×15, je 2 Abzüge, glänzend', 'Ex. 10×15, 2 tirages de chaque, brillant', 'Ej. 10×15, 2 copias de cada una, brillo'))}</div>
    <p class="small muted center">${T(`Le tue foto restano in negozio e si cancellano dopo ${I.keep_days} giorni.`, `Your photos stay in the shop and are deleted after ${I.keep_days} days.`, `Ihre Fotos bleiben im Geschäft und werden nach ${I.keep_days} Tagen gelöscht.`, `Vos photos restent au magasin et sont effacées après ${I.keep_days} jours.`, `Tus fotos se quedan en la tienda y se borran a los ${I.keep_days} días.`)}</p>
    <div class="cbar"><button class="btn primary" id="go" disabled></button></div>`;
  const good = () => list.filter((x) => x.done && !x.gone), wait = () => list.filter((x) => !x.done && !x.bad && !x.gone);
  const paint = () => {
    const g = good().length, w = wait().length, b = $('#go'); if (!b) return;
    b.disabled = !g || w > 0; b.textContent = w ? T(`Invio… ne restano ${w}`, `Sending… ${w} left`, `Senden… noch ${w}`, `Envoi… reste ${w}`, `Enviando… quedan ${w}`) : g ? T(`Ho finito (${g})`, `I'm done (${g})`, `Fertig (${g})`, `J'ai fini (${g})`, `He terminado (${g})`) : T('Prima scegli le foto', 'Choose photos first', 'Zuerst Fotos wählen', "D'abord, choisissez les photos", 'Primero elige las fotos');
    if (ord.on) { list.forEach((x) => { const t = x.el.querySelector('.tag'); if (t) t.textContent = ord.tag(x); }); ord.total(good()); }
    $('#st').textContent = g ? `${g} ✓ · ${fmt(good().reduce((a, x) => a + x.f.size, 0))}` : '';
  };
  /** Un pezzo, con l'avanzamento. */
  const piece = (x, from, blob) => new Promise((ok, no) => {
    const r = new XMLHttpRequest(); x.req = r; r.open('PUT', `${API}/up/${who}/${encodeURIComponent(x.name)}?offset=${from}&total=${x.f.size}`); r.setRequestHeader('x-lanusb', '1');
    r.upload.onprogress = (e) => { x.el.querySelector('.pb').style.width = `${(from + e.loaded) / Math.max(1, x.f.size) * 100}%`; };
    r.onload = () => { let j = {}; try { j = JSON.parse(r.responseText); } catch (_) { /* risposta vuota */ } if (r.status < 300) ok(j); else no(Object.assign(new Error(j.error || r.statusText), { status: r.status, size: j.size })); };
    r.onerror = r.ontimeout = () => no(new Error('rete')); r.onabort = () => no(Object.assign(new Error('tolto'), { status: 1 })); r.send(blob);
  });
  const send = async (x) => {
    let at = 0;
    for (let tries = 0; ;) {
      try {
        const j = await piece(x, at, x.f.slice(at, at + Math.min(I.max_chunk, 8 << 20))); tries = 0; at = j.size;
        if (j.done) { x.name = j.name; return; }
      } catch (e) {
        if (x.gone) return;
        if (e.status === 409 && e.size !== undefined) { at = e.size; if (++tries < 9) continue; }
        if (e.status || ++tries > 8) throw e;
        // Wi‑Fi andato via un momento: si riprende da dove era.
        await new Promise((ok) => setTimeout(ok, 700 * tries));
        at = await api(`/up/${who}/${encodeURIComponent(x.name)}`).then((j) => j.size, () => at);
      }
    }
  };
  const work = async () => {
    if (busy) return; busy = true; window.onbeforeunload = () => true;
    try { lock = navigator.wakeLock && await navigator.wakeLock.request('screen'); } catch (_) { /* non serve */ }
    for (let x; (x = wait()[0]);) {
      try { await send(x); x.done = true; } catch (e) { x.bad = true; x.el.classList.add('bad'); if (!x.gone) toast(`${x.f.name}: ${e.status ? e.message : T('rete assente, tocca per riprovare', 'no network, tap to retry', 'kein Netz, zum Wiederholen tippen', 'pas de réseau, touchez pour réessayer', 'sin red, toca para reintentar')}`); }
      x.el.classList.remove('up'); x.el.querySelector('.pb').style.width = x.done ? '100%' : 0; paint();
    }
    busy = false; window.onbeforeunload = null; if (lock) { lock.release().catch(() => {}); lock = null; }
  };
  // Le HEIC degli iPhone: dove il browser le sa aprire diventano JPEG, che si
  // stampano ovunque. Le altre partono come sono.
  const plain = async (f) => {
    if (!/\.hei[cf]$/i.test(f.name) && !/hei[cf]/.test(f.type)) return f;
    const u = URL.createObjectURL(f);
    try { const im = new Image(); im.src = u; await im.decode(); const c = document.createElement('canvas'); c.width = im.naturalWidth; c.height = im.naturalHeight; if (c.width * c.height > 16.7e6) return f; c.getContext('2d').drawImage(im, 0, 0); const b = await new Promise((ok) => c.toBlob(ok, 'image/jpeg', 0.95)); return b && b.size > 20000 ? new File([b], f.name.replace(/\.\w+$/, '') + '.jpg', { type: 'image/jpeg' }) : f; } catch (_) { return f; } finally { URL.revokeObjectURL(u); }
  };
  $('#fl').onchange = async (e) => {
    const got = [...e.target.files]; e.target.value = '';
    for (const one of got) {
      const f = await plain(one);
      const name = f.name.replace(/[\\/:*?"<>|\u0000-\u001f]/g, '_').replace(/^\.+/, '').slice(-120) || 'foto.jpg', ext = (name.split('.').pop() || '').toLowerCase();
      if (!I.types.includes(ext) || f.size > I.max_file || !f.size) { toast(`${f.name}: ${T('non si può mandare', 'cannot be sent', 'kann nicht gesendet werden', "ne peut pas être envoyé", 'no se puede enviar')}`); continue; }
      const el = document.createElement('div'); el.className = 'gp up'; el.innerHTML = `<span class="nm">${esc(f.name)}</span><i class="pb"></i><button class="x" aria-label="${T('Togli', 'Remove', 'Entfernen', 'Retirer', 'Quitar')}">✕</button>${ord.on ? '<span class="tag"></span>' : ''}`;
      const x = { f, name, el }; list.push(x); $('#gg').append(el);
      if (/^image\//.test(f.type)) { const im = new Image(), u = URL.createObjectURL(f); im.onload = () => { el.prepend(im); }; im.onerror = () => URL.revokeObjectURL(u); im.src = u; im.alt = ''; }
      el.querySelector('.x').onclick = (ev) => { ev.stopPropagation(); const sent = x.done; x.gone = true; if (x.req) x.req.abort(); el.remove(); paint(); if (sent || x.req) api(`/up/${who}/${encodeURIComponent(x.name)}`, { method: 'DELETE' }).catch(() => {}); };
      el.onclick = () => { if (x.bad) { x.bad = false; el.classList.remove('bad'); el.classList.add('up'); paint(); work(); } else if (ord.on) ord.edit(x, el.querySelector('img') && el.querySelector('img').src); };
      paint(); work();
    }
  };
  $('#go').onclick = async () => {
    const n = $('#nm').value.trim(); if (!n) { $('#nm').focus(); return toast(T('Scrivi il tuo nome: serve al banco per trovarti', 'Write your name so the shop can find you', 'Bitte Namen angeben, damit wir Sie finden', 'Écrivez votre nom pour vous retrouver', 'Escribe tu nombre para encontrarte')); }
    store.set('nm', n); $('#go').disabled = true;
    let o; try { o = await api('/done/' + who, { method: 'POST', json: { name: n, note: $('#nt').value, order: ord.on ? good().map((x) => ({ file: x.name, format: ord.of(x).f, copies: ord.of(x).n })) : [] } }); } catch (e) { toast(e.message); return paint(); }
    end(n, o.number);
  };
  ord.wire(); paint();
}

function end(n, number) {
  $('#toast').classList.remove('on');
  const title = I.kind === 'take' ? T('Foto arrivate', 'Photos received', 'Fotos angekommen', 'Photos reçues', 'Fotos recibidas') : T('Scelta mandata', 'Choice sent', 'Auswahl gesendet', 'Choix envoyé', 'Selección enviada');
  scrollTo(0, 0);
  main.innerHTML = `<div class="fine"><div class="ok">✓</div><h2>${title}</h2>${number ? `<div class="num"><span>${T('Ordine', 'Order', 'Auftrag', 'Commande', 'Pedido')}</span><b>${number}</b></div>` : ''}<p>${T('Grazie', 'Thank you', 'Danke', 'Merci', 'Gracias')}, <b>${esc(n)}</b>. ${T('Tieni aperta questa pagina: ti dice quando è pronto.', 'Keep this page open: it tells you when it is ready.', 'Lassen Sie diese Seite offen: Sie sagt Ihnen, wann alles fertig ist.', 'Gardez cette page ouverte : elle vous dira quand ce sera prêt.', 'Deja esta página abierta: te avisará cuando esté listo.')}</p></div>
    <div class="stack"><button class="btn block primary" id="more">${I.kind === 'take' ? T('Aggiungi altre foto', 'Add more photos', 'Weitere Fotos hinzufügen', "Ajouter d'autres photos", 'Añadir más fotos') : T('Torna alle foto', 'Back to the photos', 'Zurück zu den Fotos', 'Retour aux photos', 'Volver a las fotos')}</button><button class="btn block" id="nuovo">${T('Un altro cliente', 'Another customer', 'Anderer Kunde', 'Un autre client', 'Otro cliente')}</button></div>`;
  // Il negozio preme «Pronto».
  const box = $('.fine'), watch = async () => { if (!box.isConnected) return; const o = await api('/done/' + who).catch(() => null); if (o && o.ready && box.isConnected) { box.classList.add('rdy'); box.querySelector('.ok').textContent = '🎉'; box.querySelector('h2').textContent = T('È tutto pronto!', 'All ready!', 'Alles fertig!', 'Tout est prêt !', '¡Todo listo!'); box.querySelector('p').textContent = T('Passa al banco a ritirare.', 'Come to the counter to collect.', 'Bitte am Tresen abholen.', 'Venez retirer au comptoir.', 'Pasa por el mostrador a recogerlo.'); document.title = '🎉 ' + I.title; if (navigator.vibrate) navigator.vibrate([200, 100, 200]); return; } setTimeout(watch, 6000); };
  watch(); document.onvisibilitychange = () => { if (!document.hidden && !box.classList.contains('rdy') && box.isConnected) watch(); };
  $('#more').onclick = () => (I.kind === 'take' ? take() : give());
  $('#nuovo').onclick = () => { who = newId(); store.set('id', who); store.set('nm', ''); store.set('sel', ''); if (I.kind === 'take') take(); else give(); };
}

// --------------------------------------------------------- guarda e scegli

function give() {
  let sel; try { sel = new Set(JSON.parse(store.get('sel') || '[]')); } catch (_) { sel = new Set(); }
  const ord = I.choose ? ordering(() => paint()) : { on: false, html: '' }, f = I.files, src = (n, big) => `${API}/file/${encodeURIComponent(n)}?${big && I.download && /\.(jpe?g|png|webp|gif|avif)$/i.test(n) ? 'inline=1' : big && I.mark ? 'thumb=3' : 'thumb=1'}`;
  main.innerHTML = `${f.length ? '' : `<div class="fine"><h2>${T('Ancora nessuna foto', 'No photos yet', 'Noch keine Fotos', 'Pas encore de photos', 'Todavía no hay fotos')}</h2></div>`}${I.choose && f.length ? `<p class="note">${T('Tocca il cuore sulle foto che vuoi, poi manda la scelta.', 'Tap the heart on the photos you want, then send your choice.', 'Tippen Sie auf das Herz der gewünschten Fotos und senden Sie die Auswahl.', 'Touchez le cœur des photos voulues, puis envoyez votre choix.', 'Toca el corazón de las fotos que quieras y envía la selección.')}</p>` : ''}
    ${I.download && f.length ? `<p><a class="btn block" id="all" href="${API}/zip" download>⬇ ${T('Scarica tutte', 'Download all', 'Alle herunterladen', 'Tout télécharger', 'Descargar todas')} (${f.length} · ${fmt(f.reduce((a, x) => a + x.size, 0))})</a></p>` : ''}
    <div class="gg">${f.map((x, i) => `<div class="cellg"><button class="gp" data-i="${i}" aria-label="${esc(x.name)}"><img loading="lazy" src="${esc(src(x.name))}" alt=""><span class="nm">${esc(x.name)}</span></button>${I.choose ? `<button class="h ${sel.has(x.name) ? 'on' : ''}" data-h="${i}" aria-pressed="${sel.has(x.name)}" aria-label="${T('Scegli', 'Choose', 'Wählen', 'Choisir', 'Elegir')} ${esc(x.name)}">♥</button>${ord.on ? `<span class="tag" data-t="${i}" hidden></span>` : ''}` : ''}</div>`).join('')}</div>
    ${I.choose ? `<div class="gap"></div>${ord.html}<div class="card">${who2()}${note(T('Es. la seconda in bianco e nero', 'E.g. the second one in black and white', 'Z. B. das zweite in Schwarzweiß', 'Ex. la deuxième en noir et blanc', 'Ej. la segunda en blanco y negro'))}</div><div class="cbar"><button class="btn primary" id="go"></button></div>` : ''}`;
  main.querySelectorAll('.gp > img').forEach((im) => (im.onerror = () => im.remove()));
  const paint = () => {
    store.set('sel', JSON.stringify([...sel])); main.querySelectorAll('[data-h]').forEach((b) => { const on = sel.has(f[b.dataset.h].name); b.classList.toggle('on', on); b.setAttribute('aria-pressed', on); });
    const b = $('#go'), n = f.filter((x) => sel.has(x.name)).length; if (ord.on) { main.querySelectorAll('[data-t]').forEach((t) => { const k = f[t.dataset.t].name; t.hidden = !sel.has(k); t.textContent = ord.tag(k); }); ord.total(f.filter((x) => sel.has(x.name)).map((x) => x.name)); const vf = $('#vf'); if (vf && vf.dataset.k) vf.textContent = ord.tag(vf.dataset.k); } if (b) { b.disabled = !n; b.textContent = n ? T(`Manda la scelta (${n})`, `Send choice (${n})`, `Auswahl senden (${n})`, `Envoyer le choix (${n})`, `Enviar selección (${n})`) : T('Scegli almeno una foto', 'Choose at least one photo', 'Mindestens ein Foto wählen', 'Choisissez au moins une photo', 'Elige al menos una foto'); }
  };
  const flip = (n) => { if (sel.has(n)) sel.delete(n); else sel.add(n); if (navigator.vibrate) navigator.vibrate(15); paint(); };
  main.querySelectorAll('[data-h]').forEach((b) => (b.onclick = () => flip(f[b.dataset.h].name)));
  main.querySelectorAll('[data-i]').forEach((b) => (b.onclick = () => view(+b.dataset.i)));
  const view = (i) => {
    const v = document.createElement('div'); v.className = 'view'; v.setAttribute('role', 'dialog'); v.innerHTML = `<div class="cnt"></div><div class="pic"><img alt=""></div><div class="ctl"><button class="btn" data-g="-1" aria-label="${T('Precedente', 'Previous', 'Zurück', 'Précédente', 'Anterior')}">‹</button>${I.choose ? '<button class="btn" id="vh">♥</button>' : ''}${ord.on ? '<button class="btn" id="vf" hidden></button>' : ''}${I.download ? `<a class="btn" id="vd" download>⬇</a>` : ''}<button class="btn" id="vx">✕</button><button class="btn" data-g="1" aria-label="${T('Successiva', 'Next', 'Weiter', 'Suivante', 'Siguiente')}">›</button></div>`; document.body.append(v);
    const show = () => { const n = f[i].name; v.querySelector('.cnt').textContent = `${i + 1} / ${f.length}`; const im = v.querySelector('img'); im.src = src(n); const big = src(n, true); if (big !== im.getAttribute('src')) { const j = new Image(); j.onload = () => { if (f[i].name === n) im.src = big; }; j.src = big; } const h = $('#vh', v); if (h) { h.classList.toggle('on', sel.has(n)); h.setAttribute('aria-label', T('Scegli', 'Choose', 'Wählen', 'Choisir', 'Elegir')); } const vf = $('#vf', v); if (vf) { vf.hidden = !sel.has(n); vf.dataset.k = n; vf.textContent = ord.tag(n); vf.onclick = () => ord.edit(n, src(n)); } const d = $('#vd', v); if (d) d.href = `${API}/file/${encodeURIComponent(n)}`; };
    const go = (k) => { i = (i + k + f.length) % f.length; show(); }, close = () => { v.remove(); removeEventListener('keydown', key); removeEventListener('popstate', close); }, back = () => { history.back(); };
    const key = (e) => { if (e.key === 'Escape') back(); if (e.key === 'ArrowLeft') go(-1); if (e.key === 'ArrowRight') go(1); };
    // Il tasto «indietro» del telefono chiude la foto, non la pagina.
    history.pushState(1, ''); addEventListener('popstate', close); addEventListener('keydown', key);
    v.querySelectorAll('[data-g]').forEach((b) => (b.onclick = () => go(+b.dataset.g))); $('#vx', v).onclick = back; if ($('#vh', v)) $('#vh', v).onclick = () => { flip(f[i].name); show(); };
    let x0 = null; const p = v.querySelector('.pic'); p.ontouchstart = (e) => { x0 = e.touches.length === 1 ? e.touches[0].clientX : null; }; p.ontouchend = (e) => { if (x0 === null || (window.visualViewport && visualViewport.scale > 1.05)) return; const d = e.changedTouches[0].clientX - x0; if (Math.abs(d) > 50) go(d < 0 ? 1 : -1); x0 = null; };
    show(); $('#vx', v).focus();
  };
  if ($('#go')) $('#go').onclick = async () => {
    const n = $('#nm').value.trim(); if (!n) { $('#nm').focus(); return toast(T('Scrivi il tuo nome', 'Write your name', 'Bitte Namen angeben', 'Écrivez votre nom', 'Escribe tu nombre')); }
    store.set('nm', n); $('#go').disabled = true;
    let o; try { o = await api('/done/' + who, { method: 'POST', json: { name: n, note: $('#nt').value, picks: f.filter((x) => sel.has(x.name)).map((x) => x.name), order: ord.on ? f.filter((x) => sel.has(x.name)).map((x) => ({ file: x.name, format: ord.of(x.name).f, copies: ord.of(x.name).n })) : [] } }); } catch (e) { toast(e.message); return paint(); }
    end(n, o.number);
  };
  if (I.choose) { if (ord.on && f.length) ord.wire(); paint(); }
}
