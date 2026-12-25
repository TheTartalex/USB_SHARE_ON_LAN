// LanUSB: pagina per telefoni e tablet (dalla 0.4). Solo rete locale.
'use strict';

// La lingua è quella del telefono: /m/lang.js la sceglie il server.
const IT = LINGUA === 'it';
const T = (it, en) => (IT ? it : LX(en, it));
document.documentElement.lang = LINGUA;
const $ = (s, el = document) => el.querySelector(s);
const main = $('#main');
const state = { me: null, tab: 'files', timers: [], viewing: null, sending: { cam: null, mic: null } };

function esc(s) {
  return String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}
function size(n) {
  if (n == null) return '';
  const u = ['B', 'KB', 'MB', 'GB', 'TB'];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return UNIT((i ? n.toFixed(n < 10 ? 1 : 0).replace('.', DOT) : n) + ' ' + u[i]);
}
function when(sec) {
  if (!sec) return '';
  const d = new Date(sec * 1000);
  const today = new Date().toDateString() === d.toDateString();
  return today ? d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }) : d.toLocaleDateString([], { day: 'numeric', month: 'short' }) + ' ' + d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
}
let toastTimer;
function toast(msg) {
  const t = $('#toast');
  t.textContent = msg;
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), 3500);
}
async function api(path, opts = {}) {
  const o = { credentials: 'same-origin', ...opts, headers: { ...(opts.headers || {}) } };
  if (o.method && o.method !== 'GET') o.headers['x-lanusb'] = '1';
  if (o.json !== undefined) {
    o.body = JSON.stringify(o.json);
    o.headers['content-type'] = 'application/json';
    delete o.json;
  }
  const r = await fetch(path, o);
  const ct = r.headers.get('content-type') || '';
  const body = ct.includes('json') ? await r.json().catch(() => ({})) : null;
  if (!r.ok) {
    const e = new Error((body && body.error) || r.status + ' ' + r.statusText);
    e.status = r.status;
    e.body = body;
    throw e;
  }
  return body;
}
function clearTimers() {
  state.timers.forEach(clearInterval);
  state.timers = [];
}
function every(ms, f) {
  state.timers.push(setInterval(f, ms));
}

// ------------------------------------------------------------ accesso

function guessName() {
  const ua = navigator.userAgent;
  if (/iPad/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1)) return 'iPad';
  if (/iPhone/.test(ua)) return 'iPhone';
  const m = ua.match(/Android[^;]*;\s*([^;)]+)/);
  if (m && !/^wv$/.test(m[1])) return m[1].replace(/Build.*/, '').trim();
  if (/Android/.test(ua)) return T('Telefono Android', 'Android phone');
  return T('Telefono', 'Phone');
}

async function boot() {
  clearTimers();
  try {
    state.me = await api('/api/v1/m/me');
  } catch (e) {
    main.innerHTML = `<div class="card"><p class="note bad">${esc(e.message)}</p><button class="btn block" id="retry">${T('Riprova', 'Retry')}</button></div>`;
    $('#retry').onclick = boot;
    return;
  }
  const me = state.me;
  $('#server').textContent = me.server || '';
  const sec = $('#secure');
  sec.hidden = false;
  sec.textContent = isSecureContext ? '🔒 HTTPS' : 'HTTP';
  sec.className = 'chip' + (isSecureContext ? '' : ' warn');
  const p = me.phone;
  if (!p) return pairScreen();
  if (p.status === 'pending') return waitScreen();
  if (p.status === 'rejected') return rejectedScreen();
  if (p.expires && p.expires * 1000 < Date.now()) return expiredScreen();
  $('#tabs').hidden = false;
  if (new URLSearchParams(location.search).has('invia')) state.tab = 'post';
  showTab(state.tab);
  checkMail();
}

function pairScreen() {
  $('#tabs').hidden = true;
  main.innerHTML = `
    <h2>${T('Benvenuto', 'Welcome')}</h2>
    <div class="card stack">
      <p>${T('Questo telefono non è ancora autorizzato su', 'This phone is not yet authorised on')} <b>${esc(state.me.server)}</b>.</p>
      <p class="muted small">${T('Scegli un nome e chiedi l\'accesso: sul server comparirà la richiesta con un codice da confrontare.', 'Choose a name and ask for access: the server will show the request with a code to compare.')}</p>
      <input type="text" id="name" maxlength="40" autocomplete="off" value="${esc(guessName())}">
      <button class="btn primary block" id="ask">${T('Chiedi l\'accesso', 'Ask for access')}</button>
    </div>`;
  $('#ask').onclick = async () => {
    const name = $('#name').value.trim();
    if (!name) return toast(T('Scrivi un nome', 'Type a name'));
    $('#ask').disabled = true;
    try {
      await api('/api/v1/m/pair', { method: 'POST', json: { name } });
      boot();
    } catch (e) {
      toast(e.message);
      $('#ask').disabled = false;
    }
  };
}

function waitScreen() {
  $('#tabs').hidden = true;
  const p = state.me.phone;
  main.innerHTML = `
    <h2>${T('In attesa di approvazione', 'Waiting for approval')}</h2>
    <div class="card">
      <p>${T('Sul PC', 'On the PC')} <b>${esc(state.me.server)}</b> ${T('apri LanUSB → <b>Client</b> e approva', 'open LanUSB → <b>Clients</b> and approve')} «${esc(p.name)}». ${T('Il codice deve essere lo stesso:', 'The code must match:')}</p>
      <div class="code">${esc(p.code)}</div>
      <p class="muted small center">${T('Questa pagina si aggiorna da sola.', 'This page updates by itself.')}</p>
    </div>`;
  every(2000, async () => {
    try {
      const me = await api('/api/v1/m/me');
      if (!me.phone || me.phone.status !== 'pending') boot();
    } catch (_) { /* rete assente: si riprova */ }
  });
}

function rejectedScreen() {
  $('#tabs').hidden = true;
  main.innerHTML = `<div class="card stack"><p class="note bad">${T('La richiesta è stata rifiutata dal server.', 'The request was refused by the server.')}</p><button class="btn block" id="again">${T('Chiedi di nuovo', 'Ask again')}</button></div>`;
  $('#again').onclick = pairScreen;
}

function expiredScreen() {
  $('#tabs').hidden = true;
  main.innerHTML = `<div class="card stack"><p class="note warn">${T('L\'accesso come ospite è scaduto.', 'Guest access has expired.')}</p><button class="btn block" id="again">${T('Chiedi di nuovo', 'Ask again')}</button></div>`;
  $('#again').onclick = pairScreen;
}

// ---------------------------------------------------------------- schede

document.querySelectorAll('#tabs button').forEach((b) => {
  b.onclick = () => showTab(b.dataset.tab);
  const s = b.querySelector('[data-t]');
  if (!IT) s.textContent = T({ Condivisi: 'Condivisi', Camera: 'Camera' }, { Condivisi: 'Shared', Guarda: 'Watch', Invia: 'Send', Comanda: 'Control', Camera: 'Camera', Telefono: 'Phone' })[s.dataset.t] || s.textContent;
});

function showTab(tab) {
  clearTimers();
  stopViewing();
  if (state.desk) state.desk.stop();
  state.tab = tab;
  document.querySelectorAll('#tabs button').forEach((b) => b.classList.toggle('sel', b.dataset.tab === tab));
  ({ files: tabFiles, post: tabPost, desk: tabDesk, watch: tabWatch, send: tabSend, me: tabMe })[tab]();
}

// ---------------------------------------------------------------- file

const ICONS = [
  [/\.(jpe?g|png|gif|webp|heic|heif|bmp|svg)$/i, '🖼️'],
  [/\.(mp4|mov|m4v|webm|mkv|avi)$/i, '🎞️'],
  [/\.(mp3|m4a|wav|aac|flac|ogg|opus)$/i, '🎵'],
  [/\.pdf$/i, '📕'],
  [/\.(zip|7z|rar|tar|gz)$/i, '🗜️'],
  [/\.(docx?|odt|rtf|txt|md)$/i, '📄'],
  [/\.(xlsx?|ods|csv)$/i, '📊'],
  [/\.(pptx?|odp|key)$/i, '📽️'],
];
const iconFor = (n) => (ICONS.find(([r]) => r.test(n)) || [0, '📦'])[1];
const viewable = (n) => /\.(jpe?g|png|gif|webp|svg|pdf|mp4|webm|mov|m4v|mp3|m4a|wav|txt)$/i.test(n);
const fileUrl = (n) => '/api/v1/m/files/' + encodeURIComponent(n);

function tabFiles() {
  main.innerHTML = `
    <h2>${T('File condivisi', 'Shared files')}</h2>
    <div class="card stack">
      <div class="drop" id="drop">
        <p>${T('Manda file al server: li vedono tutte le postazioni e i telefoni autorizzati.', 'Send files to the server: every authorised PC and phone sees them.')}</p>
        <div class="row">
          <label class="btn primary grow">⬆️ ${T('Scegli file', 'Choose files')}<input type="file" id="pick" multiple hidden></label>
          ${shotButton('📸', '')}
        </div>${shotHelp()}
      </div>
      <div id="uploads"></div>
    </div>
    <div class="card"><ul class="list" id="files"><li class="muted">…</li></ul><p class="muted small" id="free"></p></div>`;
  const onPick = (e) => {
    upload([...e.target.files]);
    e.target.value = '';
  };
  $('#pick').onchange = onPick;
  wireShot($('#drop'), (f) => upload([f]));
  const drop = $('#drop');
  drop.ondragover = (e) => e.preventDefault();
  drop.ondrop = (e) => {
    e.preventDefault();
    upload([...e.dataTransfer.files]);
  };
  loadFiles();
  every(5000, loadFiles);
}

async function loadFiles() {
  const ul = $('#files');
  if (!ul) return;
  let r;
  try {
    r = await api('/api/v1/m/files');
  } catch (e) {
    ul.innerHTML = `<li class="note bad">${esc(e.message)}</li>`;
    return;
  }
  state.maxChunk = r.max_chunk;
  $('#free').textContent = r.free != null ? T('Spazio libero sul server: ', 'Free space on the server: ') + size(r.free) : '';
  if (!r.files.length) {
    ul.innerHTML = `<li class="muted">${T('Ancora nessun file.', 'No files yet.')}</li>`;
    return;
  }
  ul.innerHTML = r.files
    .map(
      (f) => `<li>
        ${viewable(f.name) ? `<a class="open" href="${fileUrl(f.name)}?inline=1" target="_blank" rel="noopener">` : '<div class="open">'}<span class="ic">${iconFor(f.name)}${/\.(jpe?g|png|cr2|nef|arw|dng|raf|orf|rw2|pef|srw)$/i.test(f.name) ? `<img class="th" loading="lazy" alt="" src="${fileUrl(f.name)}?thumb=1&t=${f.modified}">` : ''}</span>
        <div class="grow"><div class="name">${esc(f.name)}</div><div class="meta">${size(f.size)} · ${when(f.modified)}</div></div>${viewable(f.name) ? '</a>' : '</div>'}
        <div class="acts">
          <a class="btn small" href="${fileUrl(f.name)}" download="${esc(f.name)}" title="${T('Scarica', 'Download')}">⬇️</a>
          <button class="btn small danger" data-del="${esc(f.name)}" title="${T('Elimina', 'Delete')}">🗑️</button>
        </div></li>`,
    )
    .join('');
  ul.querySelectorAll('img.th').forEach((i) => (i.onerror = () => i.remove()));
  ul.querySelectorAll('[data-del]').forEach((b) => {
    b.onclick = async () => {
      if (!(await sure(T('Eliminare «', 'Delete “') + b.dataset.del + T('» per tutti?', '” for everyone?')))) return;
      try {
        await api(fileUrl(b.dataset.del), { method: 'DELETE' });
        loadFiles();
      } catch (e) {
        toast(e.message);
      }
    };
  });
}

// Caricamento a blocchi: se si interrompe riparte da dove era arrivato.
async function upload(files) {
  for (const f of files) {
    const box = document.createElement('div');
    box.className = 'card';
    box.innerHTML = `<div class="row"><span class="grow name">${esc(f.name)}</span><span class="small muted" data-st>${size(f.size)}</span></div><div class="bar"><i></i></div>`;
    const host = $('#uploads');
    if (host) host.prepend(box);
    const bar = box.querySelector('.bar > i');
    const st = box.querySelector('[data-st]');
    try {
      await sendFile(f, (done, speed) => {
        bar.style.width = ((done / Math.max(1, f.size)) * 100).toFixed(1) + '%';
        st.textContent = `${size(done)} / ${size(f.size)}` + (speed ? ` · ${size(speed)}/s` : '');
      });
      st.textContent = '✓ ' + size(f.size);
      setTimeout(() => box.remove(), 4000);
      loadFiles();
    } catch (e) {
      st.textContent = '⚠️ ' + e.message;
    }
  }
}

async function sendFile(f, progress) {
  const url = fileUrl(f.name);
  const mark = `lanusb-up:${f.name}:${f.size}:${f.lastModified}`;
  const chunk = Math.min(state.maxChunk || 16 << 20, 16 << 20);
  let offset = 0;
  // Ripresa solo se il pezzo sul server è di questo stesso file.
  if (localStorage.getItem(mark)) {
    try {
      const p = await api(url + '?partial=1');
      if (p.size > 0 && p.size < f.size) offset = p.size;
    } catch (_) { /* si riparte da capo */ }
  }
  localStorage.setItem(mark, '1');
  const t0 = performance.now();
  const start = offset;
  let tries = 0;
  if (f.size === 0) {
    await api(url + '?offset=0&total=0', { method: 'PUT', body: new Blob([]) });
  }
  while (offset < f.size) {
    const part = f.slice(offset, Math.min(f.size, offset + chunk));
    try {
      const r = await api(`${url}?offset=${offset}&total=${f.size}`, { method: 'PUT', body: part, headers: { 'content-type': 'application/octet-stream' } });
      offset = r.size;
      tries = 0;
      const secs = (performance.now() - t0) / 1000;
      progress(offset, secs > 0.3 ? (offset - start) / secs : 0);
    } catch (e) {
      if (e.status === 409 && e.body && typeof e.body.size === 'number') {
        offset = e.body.size;
        continue;
      }
      if (e.status && e.status < 500) throw e;
      // Rete persa: si riprova (fino a ~1 minuto).
      if (++tries > 20) throw e;
      await new Promise((ok) => setTimeout(ok, 3000));
      try {
        const p = await api(url + '?partial=1');
        offset = p.size;
      } catch (_) { /* ancora giù */ }
    }
  }
  localStorage.removeItem(mark);
}

// ------------------------------------------------- invia: PC, stampa, codici

let mailTimer;
/** Posta e stampanti; il pallino sulla scheda dice quanto c'è da ritirare. */
async function checkMail() {
  clearTimeout(mailTimer);
  if (document.visibilityState === 'visible') {
    try {
      const m = await api('/api/v1/m/post');
      const before = state.mail ? state.mail.inbox.length : 0;
      state.mail = m;
      const n = m.inbox.length;
      $('#badge').hidden = !n;
      $('#badge').textContent = n;
      const pcs = m.desk || []; $('#tabs [data-tab=desk]').hidden = !pcs.length && state.tab !== 'desk'; if (state.tab === 'desk') deskPcs(pcs);
      if (n > before) { if (navigator.vibrate) navigator.vibrate(60); if (state.tab !== 'post') toast(T('È arrivato qualcosa: guarda in «Invia»', 'Something arrived: look in “Send”')); }
      if (state.tab === 'post') drawMail();
    } catch (e) {
      if (e.status === 401 || e.status === 403) return boot();
    }
  }
  mailTimer = setTimeout(checkMail, 5000);
}
document.addEventListener('visibilitychange', () => { if (document.visibilityState === 'visible' && state.me && state.me.phone && state.me.phone.status === 'approved') checkMail(); });

const mailUrl = (id) => '/api/v1/m/post/' + encodeURIComponent(id);
const plainName = (n) => n.replace(/ 📱$/, '');

function tabPost() {
  const to = (state.to = state.to || new Set());
  main.innerHTML = `
    <div id="inbox"></div>
    <div id="clipbox"></div>
    <h2>${T('Manda a un PC', 'Send to a PC')}</h2>
    <div class="card stack">
      <div class="seg" id="people"><span class="muted small">…</span></div>
      <textarea id="ptext" rows="3" maxlength="20000" placeholder="${T('Testo, link, codice… arriva sul PC con una notifica', 'Text, link, code… it reaches the PC with a notification')}">${esc(state.draft || '')}</textarea>
      <div class="row"><button class="btn primary grow" id="psend">${T('Manda il testo', 'Send the text')}</button><button class="btn" id="pscan" hidden>${T('Leggi un codice', 'Read a code')}</button></div>
      <label class="btn block">${T('Manda foto o file…', 'Send photos or files…')}<input type="file" id="pfiles" multiple hidden></label>
      <div id="uploads"></div>
    </div>
    <div id="docbox"></div>
    <div id="printbox"></div>
    <div id="sent"></div>`;
  $('#ptext').oninput = (e) => { state.draft = e.target.value; ready(); };
  $('#pfiles').onchange = (e) => { const f = [...e.target.files]; e.target.value = ''; if (!to.size) return toast(T('Scegli prima il PC', 'Choose the PC first')); mailFiles(f, [...to]); };
  $('#psend').onclick = async () => {
    const b = $('#psend'); b.disabled = true;
    try {
      await api('/api/v1/m/post', { method: 'POST', json: { to: [...to], text: $('#ptext').value } });
      $('#ptext').value = ''; state.draft = ''; toast(T('Mandato', 'Sent')); checkMail();
    } catch (e) { toast(e.message); }
    ready();
  };
  if ('BarcodeDetector' in window && isSecureContext && navigator.mediaDevices) { $('#pscan').hidden = false; $('#pscan').onclick = () => readCode(); }
  state.drawn = ''; docBox($('#docbox'));
  if (state.mail) drawMail(); else checkMail();
  ready();
}
function ready() { const b = $('#psend'); if (b) b.disabled = !state.to.size || !$('#ptext').value.trim(); }

function drawMail() {
  const m = state.mail; if (!m || !$('#people')) return;
  // Si ridisegna solo se è cambiato qualcosa: non si perdono tocchi e scelte.
  const key = JSON.stringify(m); if (key === state.drawn) return; state.drawn = key;
  const to = state.to; if (m.people.length === 1) to.add(m.people[0].name);
  for (const n of [...to]) if (!m.people.some((p) => p.name === n)) to.delete(n);
  $('#people').innerHTML = m.people.map((p) => `<button data-to="${esc(p.name)}" class="${to.has(p.name) ? 'sel' : ''}" aria-pressed="${to.has(p.name)}"><i class="dot${p.online ? ' on' : ''}"></i>${esc(p.name)}</button>`).join('') || `<span class="muted small">${T('Nessun PC abbinato.', 'No paired PCs.')}</span>`;
  $('#people').querySelectorAll('button').forEach((b) => { b.onclick = () => { const n = b.dataset.to; const on = !to.has(n); on ? to.add(n) : to.delete(n); b.classList.toggle('sel', on); b.setAttribute('aria-pressed', on); ready(); }; });
  $('#inbox').innerHTML = m.inbox.length ? `<h2>${T('Per te', 'For you')}</h2><div class="card"><ul class="list">${m.inbox.map((p) => `<li class="mail">
      <span class="ic">${p.name ? iconFor(p.name) : '💬'}</span><div class="grow">${p.name ? `<div class="name">${esc(p.name)}</div>` : `<div class="msg">${esc(p.text).replace(/https?:\/\/[^\s<]+/g, (u) => `<a href="${u}" target="_blank" rel="noopener noreferrer">${u}</a>`)}</div>`}<div class="meta">${T('da', 'from')} ${esc(plainName(p.from))}${p.name ? ' · ' + size(p.size) : ''} · ${when(p.at)}</div></div>
      <div class="acts">${p.name ? `<a class="btn small primary" href="${mailUrl(p.id)}/file" download="${esc(p.name)}">${T('Salva', 'Save')}</a>` : `<button class="btn small" data-copy="${esc(p.id)}">${T('Copia', 'Copy')}</button>`}<button class="btn small" data-done="${esc(p.id)}" aria-label="${T('Tolto dalla lista', 'Remove from the list')}">✓</button></div></li>`).join('')}</ul><p class="muted small">${T('Quando hai finito tocca ✓: il server lo cancella.', 'When you are done tap ✓: the server deletes it.')}</p></div>` : '';
  $('#inbox').querySelectorAll('[data-done]').forEach((b) => { b.onclick = async () => { b.disabled = true; await api(mailUrl(b.dataset.done) + '/done', { method: 'POST' }).catch((e) => toast(e.message)); checkMail(); }; });
  $('#inbox').querySelectorAll('[data-copy]').forEach((b) => { b.onclick = () => copyText(m.inbox.find((p) => p.id === b.dataset.copy).text); });
  drawPrint(m.printers);
  drawClip(m.clip);
  $('#sent').innerHTML = m.sent.length ? `<h3>${T('Mandati', 'Sent')}</h3><div class="card"><ul class="list">${m.sent.map((p) => `<li><div class="grow"><div class="name">${esc(p.name || (p.text ? p.text.slice(0, 60) : T('Testo', 'Text')))}</div><div class="meta">${esc(p.to.map(plainName).join(', '))} · ${when(p.at)}</div></div><span class="chip${p.got.length < p.to.length ? ' warn' : ''}">${p.got.length < p.to.length ? T('in attesa', 'waiting') : T('arrivato', 'delivered')}</span></li>`).join('')}</ul></div>` : '';
}

/** Appunti condivisi: solo se un PC ha scelto questo telefono. */
function drawClip(c) {
  const box = $('#clipbox'), l = c && c.last;
  if (!c || (!c.with.length && !l)) { box.innerHTML = ''; return; }
  const read = isSecureContext && navigator.clipboard && navigator.clipboard.read;
  box.innerHTML = `<h2>${T('Appunti condivisi', 'Shared clipboard')}</h2><div class="card stack">
    ${l ? `<div class="mail">${l.image ? `<img class="clip-img" alt="${T('Immagine copiata', 'Copied picture')}" src="/api/v1/m/clip/image?${esc(l.id)}">` : `<div class="msg">${esc(l.text.length > 600 ? l.text.slice(0, 600) + '…' : l.text)}</div>`}<div class="meta">${T('copiato su', 'copied on')} ${esc(l.from)} · ${when(l.at)}</div></div>
      <button class="btn primary block" id="cl-copy">${T('Copia sul telefono', 'Copy to this phone')}</button>` : `<p class="muted small">${T(`Quello che copi su ${esc(c.with.join(', '))} compare qui.`, `What you copy on ${esc(c.with.join(', '))} shows up here.`)}</p>`}
    ${c.with.length ? `<button class="btn block" id="cl-send">${T(`Manda gli appunti del telefono a ${esc(c.with.join(', '))}`, `Send this phone's clipboard to ${esc(c.with.join(', '))}`)}</button>` : ''}</div>`;
  if (l) $('#cl-copy').onclick = async () => {
    if (!l.image) return copyText(l.text);
    try {
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': fetch('/api/v1/m/clip/image').then((r) => r.blob()) })]);
      toast(T('Copiata', 'Copied'));
    } catch (_) { toast(T('Tieni premuto sull\'immagine per copiarla', 'Press and hold the picture to copy it')); }
  };
  const push = async (body, type) => { const r = await api('/api/v1/m/clip', { method: 'POST', body, headers: { 'content-type': type } }); toast(T(`Ora puoi incollare su ${r.to.join(', ')}`, `Now you can paste on ${r.to.join(', ')}`)); };
  if ($('#cl-send')) $('#cl-send').onclick = async () => {
    try {
      if (read) {
        for (const it of await navigator.clipboard.read()) {
          if (it.types.includes('image/png')) return await push(await it.getType('image/png'), 'image/png');
          if (it.types.includes('text/plain')) return await push(await (await it.getType('text/plain')).text(), 'text/plain');
        }
        return toast(T('Gli appunti sono vuoti', 'The clipboard is empty'));
      }
    } catch (e) { if (e.status) return toast(e.message); }
    // Il browser non lascia leggere gli appunti: si incolla a mano.
    const t = $('#ptext').value.trim();
    if (!t) { $('#ptext').focus(); return toast(T('Incolla qui sotto, poi tocca di nuovo', 'Paste below, then tap again')); }
    push(t, 'text/plain').catch((e) => toast(e.message));
  };
}

async function copyText(t) {
  try { await navigator.clipboard.writeText(t); } catch (_) {
    // Senza HTTPS gli appunti nuovi non ci sono.
    const a = document.createElement('textarea'); a.value = t; document.body.append(a); a.select(); document.execCommand('copy'); a.remove();
  }
  toast(T('Copiato', 'Copied'));
}

/** Riga con la barra di avanzamento. */
function progressRow(name, total) {
  const box = document.createElement('div');
  box.innerHTML = `<div class="row"><span class="grow name">${esc(name)}</span><span class="small muted" data-st>${size(total)}</span></div><div class="bar"><i></i></div>`;
  const host = $('#uploads'); if (host) host.prepend(box);
  return { set: (done, text) => { box.querySelector('i').style.width = (done / Math.max(1, total) * 100).toFixed(1) + '%'; if (text) box.querySelector('[data-st]').textContent = text; }, end: (ms) => setTimeout(() => box.remove(), ms) };
}

async function mailFiles(files, to) {
  for (const f of files) {
    const row = progressRow(f.name, f.size);
    try {
      const p = await api('/api/v1/m/post', { method: 'POST', json: { to, name: f.name, size: f.size } });
      const chunk = Math.min((state.mail && state.mail.max_chunk) || 8 << 20, 8 << 20);
      let at = 0; let tries = 0; const t0 = performance.now();
      do {
        try {
          const r = await api(`${mailUrl(p.id)}?offset=${at}`, { method: 'PUT', body: f.slice(at, at + chunk), headers: { 'content-type': 'application/octet-stream' } });
          at = r.size; tries = 0; const s = (performance.now() - t0) / 1000;
          row.set(at, `${size(at)} / ${size(f.size)}${s > 0.4 ? ` · ${size(at / s)}/s` : ''}`);
        } catch (e) {
          if (e.status === 409 && e.body && typeof e.body.size === 'number') { at = e.body.size; continue; }
          if ((e.status && e.status < 500) || ++tries > 20) throw e;
          await new Promise((ok) => setTimeout(ok, 3000));
        }
      } while (at < f.size);
      row.set(f.size, '✓ ' + size(f.size)); row.end(4000); checkMail();
    } catch (e) { row.set(0, '⚠️ ' + e.message); row.end(15000); }
  }
}

function drawPrint(printers) {
  const box = $('#printbox'); const o = (state.print = state.print || { key: '', copies: 1, whole: false });
  if (!printers.length) { box.innerHTML = ''; return; }
  if (!printers.some((p) => p.key === o.key)) o.key = printers[0].key;
  box.innerHTML = `<h2>${T('Stampa foto', 'Print photos')}</h2><div class="card stack">
    <select id="prn" aria-label="${T('Stampante', 'Printer')}">${printers.map((p) => `<option value="${esc(p.key)}"${p.key === o.key ? ' selected' : ''}>${esc(p.name)}</option>`).join('')}</select>
    <div class="row"><span class="grow">${T('Copie', 'Copies')}</span><button class="btn" id="cm" aria-label="−">−</button><b id="cn">${o.copies}</b><button class="btn" id="cp" aria-label="+">+</button></div>
    <div class="seg" id="pw"><button data-v="0">${T('Riempi il foglio', 'Fill the sheet')}</button><button data-v="1">${T('Foto intera', 'Whole photo')}</button></div>
    <label class="btn primary block">${T('Scegli le foto e stampa', 'Choose photos and print')}<input type="file" id="pph" accept="image/*" multiple hidden></label><div id="pjobs"></div></div>`;
  const n = (d) => { o.copies = Math.max(1, Math.min(99, o.copies + d)); $('#cn').textContent = o.copies; };
  $('#prn').onchange = (e) => (o.key = e.target.value); $('#cm').onclick = () => n(-1); $('#cp').onclick = () => n(1);
  const paint = () => $('#pw').querySelectorAll('button').forEach((b) => b.classList.toggle('sel', (b.dataset.v === '1') === o.whole));
  $('#pw').querySelectorAll('button').forEach((b) => { b.onclick = () => { o.whole = b.dataset.v === '1'; paint(); }; }); paint();
  $('#pph').onchange = async (e) => { const f = [...e.target.files]; e.target.value = ''; if (f.length && (await sure(T(`Stampare ${f.length === 1 ? 'una foto' : f.length + ' foto'}${o.copies > 1 ? `, ${o.copies} copie ciascuna` : ''}?`, `Print ${f.length === 1 ? T('una foto', 'one photo') : T(`${f.length} foto`, `${f.length} photos`)}${o.copies > 1 ? T(`, ${o.copies} copie ciascuna`, `, ${o.copies} copies each`) : ''}?`)))) printPhotos(f, { ...o }); };
}

/** JPEG e PNG vanno come sono; gli altri (HEIC, WebP) si convertono qui. */
async function printable(f) {
  if (/^image\/(jpeg|png)$/.test(f.type)) return [f, f.name];
  const im = await createImageBitmap(f, { imageOrientation: 'from-image' }).catch(() => { throw new Error(T('questo tipo di foto non si apre: scegline una JPEG', 'this photo type cannot be opened: pick a JPEG')); });
  const c = document.createElement('canvas'); c.width = im.width; c.height = im.height; c.getContext('2d').drawImage(im, 0, 0);
  return [await new Promise((ok) => c.toBlob(ok, 'image/jpeg', 0.95)), f.name.replace(/\.[^.]*$/, '') + '.jpg'];
}
async function printPhotos(files, o) {
  for (const f of files) {
    const li = document.createElement('div'); li.className = 'row'; li.innerHTML = `<span class="grow name">${esc(f.name)}</span><span class="small muted" data-st>${T('invio…', 'sending…')}</span>`;
    const st = li.querySelector('[data-st]'); const host = $('#pjobs'); if (host) host.append(li);
    try {
      const [data, name] = await printable(f);
      const j = await api(`/api/v1/m/print/${encodeURIComponent(o.key)}?name=${encodeURIComponent(name)}&copies=${o.copies}&whole=${o.whole ? 1 : 0}`, { method: 'POST', body: data, headers: { 'content-type': 'application/octet-stream' } });
      st.textContent = T('in coda', 'queued');
      (async () => {
        for (let i = 0; i < 300 && li.isConnected; i++) {
          await new Promise((ok) => setTimeout(ok, 2000));
          const v = await api('/api/v1/m/jobs/' + j.id).catch(() => null); if (!v) continue;
          st.textContent = { queued: T('in coda', 'queued') + (v.position ? ` (${v.position})` : ''), running: T('in stampa…', 'printing…'), done: '✓ ' + T('stampata', 'printed'), failed: '⚠️ ' + (v.error || T('non riuscita', 'failed')), cancelled: T('annullata', 'cancelled') }[v.state] || v.state;
          if (['done', 'failed', 'cancelled'].includes(v.state)) return;
        }
      })();
    } catch (e) { st.textContent = '⚠️ ' + e.message; }
  }
}

/** Una conferma con la grafica di LanUSB: la prima frase fa da titolo. */
function sure(text, o = {}) { return askBox(text, o).then((v) => v !== null); }
/** Chiede un testo; `null` se si annulla. */
function typed(text, value = '', o = {}) { return askBox(text, { ...o, value: value == null ? '' : String(value) }); }
function askBox(text, { value, ok } = {}) {
  const t = String(text).trim(), m = /^([^\n]*?[?:])\s*([\s\S]*)$/.exec(t), head = m ? m[1].replace(/:$/, '') : t, rest = m ? m[2] : '', first = head.split(/\s/)[0];
  const VERB = { Eliminare: 'Elimina', Rimuovere: 'Rimuovi', Togliere: 'Togli', Dimenticare: 'Dimentica', Scollegare: 'Scollega', Collegare: 'Collega', Riavviare: 'Riavvia', Aggiornare: 'Aggiorna', Ripristinare: 'Ripristina', Prendere: 'Prendi', Stampare: 'Stampa', Annullare: 'Conferma', Delete: 'Delete', Remove: 'Remove', Forget: 'Forget', Disconnect: 'Disconnect', Connect: 'Connect', Restart: 'Restart', Update: 'Update', Restore: 'Restore', Take: 'Take', Print: 'Print' };
  const bad = /^(Eliminare|Rimuovere|Togliere|Dimenticare|Delete|Remove|Forget)$/.test(first), field = value !== undefined;
  const d = document.createElement('dialog'); d.className = 'askb'; d.setAttribute('aria-labelledby', 'askb-t');
  d.innerHTML = `<form method="dialog"><h3 id="askb-t">${esc(head)}</h3>${rest ? `<p>${esc(rest).replace(/\n+/g, '<br>')}</p>` : ''}${field ? `<input type="${/password/i.test(head) ? 'password' : 'text'}" name="v" autocomplete="off" aria-labelledby="askb-t">` : ''}<div class="actions"><button class="btn" value="">${T('Annulla', 'Cancel')}</button><button class="btn ${bad ? 'askb-bad' : 'primary'}" value="ok">${esc(ok || (!field && VERB[first]) || (field ? 'OK' : T('Conferma', 'Confirm')))}</button></div></form>`;
  document.body.append(d); const i = d.querySelector('input'), [no, yes] = d.querySelectorAll('button'), was = document.activeElement;
  if (i) { i.value = value; i.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); yes.click(); } }; }
  // I tasti qui dentro non devono comandare la pagina sotto.
  d.addEventListener('keydown', (e) => e.stopPropagation());
  return new Promise((done) => {
    d.onclose = () => { d.remove(); if (was && was.focus && was.isConnected) was.focus({ preventScroll: true }); done(d.returnValue === 'ok' ? (i ? i.value : '') : null); };
    d.showModal(); if (i) { i.focus(); i.select(); } else (bad ? no : yes).focus();
  });
}

/** Una foto con la fotocamera: `null` se si chiude. In HTTPS la apre la pagina,
 *  a colpo sicuro; in HTTP i browser non lo permettono e si passa dal telefono. */
async function camShot() {
  let stream;
  try { stream = await navigator.mediaDevices.getUserMedia({ audio: false, video: { facingMode: 'environment', width: { ideal: 4096 }, height: { ideal: 3072 } } }); } catch (e) {
    tellMedia(e); return null;
  }
  const w = document.createElement('div'); w.className = 'scan shot'; w.innerHTML = `<video playsinline muted autoplay></video><div class="shotb"><button class="btn">${T('Chiudi', 'Close')}</button><button class="shutter" aria-label="${T('Scatta', 'Take the photo')}"></button><span></span></div>`; document.body.append(w);
  const v = w.querySelector('video'), [no, go] = w.querySelectorAll('button'), track = stream.getVideoTracks()[0]; v.srcObject = stream;
  return new Promise((done) => {
    let out = null; const end = () => { removeEventListener('popstate', end); stream.getTracks().forEach((t) => t.stop()); w.remove(); done(out); };
    // Il tasto «indietro» del telefono chiude la fotocamera, non la pagina.
    history.pushState(1, ''); addEventListener('popstate', end); no.onclick = () => history.back();
    go.onclick = async () => {
      go.disabled = true; let b = null;
      // La foto vera, a piena risoluzione, dove il browser la sa fare.
      if (window.ImageCapture) b = await Promise.race([new ImageCapture(track).takePhoto().catch(() => null), new Promise((ok) => setTimeout(ok, 6000, null))]);
      if (!b && v.videoWidth) { const c = document.createElement('canvas'); c.width = v.videoWidth; c.height = v.videoHeight; c.getContext('2d').drawImage(v, 0, 0); b = await new Promise((ok) => c.toBlob(ok, 'image/jpeg', 0.94)); }
      if (!b) { go.disabled = false; return; }
      if (navigator.vibrate) navigator.vibrate(40); const t = new Date(), z = (x) => String(x).padStart(2, '0');
      out = new File([b], `${T('Foto', 'Photo')} ${t.getFullYear()}-${z(t.getMonth() + 1)}-${z(t.getDate())} ${z(t.getHours())}.${z(t.getMinutes())}.${z(t.getSeconds())}.jpg`, { type: b.type || 'image/jpeg' }); history.back();
    };
  });
}
const canShoot = () => isSecureContext && !!(navigator.mediaDevices && navigator.mediaDevices.getUserMedia);
/** Pulsante «scatta»: `use(file)` con la foto. */
const shotButton = (text, cls) => (canShoot() ? `<button class="btn ${cls}" type="button" data-shot>${text}</button>` : `<label class="btn ${cls}">${text}<input type="file" accept="image/*" capture="environment" hidden data-shot></label>`);
function wireShot(host, use) { const b = host.querySelector('[data-shot]'); if (!b) return; if (b.tagName === 'INPUT') b.onchange = () => { const f = b.files[0]; b.value = ''; if (f) use(f); }; else b.onclick = async () => { const f = await camShot(); if (f) use(f); }; }
/** In HTTP decide il browser: se apre i file, ecco cosa fare. */
const shotHelp = () => (canShoot() || !/Android/.test(navigator.userAgent) ? '' : `<details class="small muted shoth"><summary>${T('Si aprono i file e non la fotocamera?', 'Files open instead of the camera?')}</summary><p>${T('Il browser non ha il permesso di usarla. Nel telefono: Impostazioni › App › il tuo browser (per esempio Chrome) › Autorizzazioni › Fotocamera › Consenti. Poi riprova.', 'The browser is not allowed to use it. On the phone: Settings › Apps › your browser (for example Chrome) › Permissions › Camera › Allow. Then try again.')}</p>${httpsUrl() ? `<p>${T('Oppure usa la pagina sicura, dove la fotocamera si apre sempre:', 'Or use the secure page, where the camera always opens:')} <a href="${esc(httpsUrl())}">${esc(httpsUrl())}</a></p>` : ''}</details>`);

/** Codici a barre e QR con la fotocamera. `each`: uno dopo l'altro. */
async function readCode(each) {
  let stream;
  try { stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: 'environment', width: { ideal: 1280 } } }); } catch (e) { return tellMedia(e); }
  const many = typeof each === 'function';
  const w = document.createElement('div'); w.className = 'scan'; w.innerHTML = `<video playsinline muted autoplay></video><div class="aim"></div><div class="got" aria-live="polite"></div><button class="btn">${many ? T('Fine', 'Done') : T('Chiudi', 'Close')}</button>`; document.body.append(w);
  const v = w.querySelector('video'); v.srcObject = stream; let on = true, last = '', at = 0, n = 0;
  const end = () => { on = false; stream.getTracks().forEach((t) => t.stop()); w.remove(); };
  w.querySelector('button').onclick = end;
  const det = new BarcodeDetector();
  while (on) {
    const c = v.readyState >= 2 ? await det.detect(v).catch(() => []) : [];
    if (on && c.length) {
      const t = c[0].rawValue;
      if (many) {
        // Lo stesso codice ancora davanti non si legge due volte.
        if (t !== last || performance.now() - at > 1800) { if (navigator.vibrate) navigator.vibrate(60); n++; w.querySelector('.got').textContent = `${n} · ${t}`; w.classList.remove('hit'); void w.offsetWidth; w.classList.add('hit'); each(t); }
        last = t; at = performance.now();
      } else {
        if (navigator.vibrate) navigator.vibrate(80);
        end(); const box = $('#ptext'); if (!box) return; box.value = (box.value ? box.value.replace(/\s*$/, '\n') : '') + t; state.draft = box.value; ready();
        if (state.to.size) $('#psend').click(); // PC già scelto: parte da solo
        return;
      }
    }
    await new Promise((ok) => setTimeout(ok, 120));
  }
}

// ---------------------------------------------------------- comanda un PC

const canScan = () => 'BarcodeDetector' in window && isSecureContext && navigator.mediaDevices;
// Codici dei tasti (quelli di Linux: il server li passa così al PC).
const KEY = { esc: 1, tab: 15, back: 14, enter: 28, ctrl: 29, shift: 42, alt: 56, win: 125, up: 103, down: 108, left: 105, right: 106, pgup: 104, pgdn: 109, del: 111, f5: 63, b: 48, c: 46, v: 47, z: 44, a: 30, l: 38, play: 164, prev: 165, next: 163, voldn: 114, volup: 115, mute: 113 };

function deskPcs(pcs) {
  const box = $('#dkto'); if (!box) return;
  const d = state.desk; if (!pcs.includes(d.to)) d.to = pcs.includes(localStorage.getItem('lanusb-desk')) ? localStorage.getItem('lanusb-desk') : pcs[0] || '';
  const html = pcs.map((p) => `<button data-to="${esc(p)}" class="${p === d.to ? 'sel' : ''}" aria-pressed="${p === d.to}">${esc(p)}</button>`).join('') || `<span class="muted small">${T('Nessun PC si lascia comandare da questo telefono: su un PC apri LanUSB → Strumenti → «Un mouse e una tastiera per più PC» e scegli questo telefono.', 'No PC can be controlled from this phone: on a PC open LanUSB → Tools → “One mouse and keyboard for several PCs” and choose this phone.')}</span>`;
  if (box.dataset.h !== html) { box.dataset.h = html; box.innerHTML = html; box.querySelectorAll('[data-to]').forEach((b) => (b.onclick = () => { d.to = b.dataset.to; localStorage.setItem('lanusb-desk', d.to); deskPcs(pcs); })); }
}

function tabDesk() {
  const d = (state.desk = { to: '', q: [], dx: 0, dy: 0, wx: 0, wy: 0, busy: false, off: false, bad: 0 });
  // Una richiesta per volta: quello che succede nel frattempo parte insieme.
  const flush = async () => {
    if (d.busy || d.off) return;
    const ev = d.q.splice(0, 300);
    const mx = Math.trunc(d.dx), my = Math.trunc(d.dy), wx = Math.trunc(d.wx), wy = Math.trunc(d.wy);
    if (mx || my) { ev.unshift({ t: 'move', x: mx, y: my }); d.dx -= mx; d.dy -= my; }
    if (wx || wy) { ev.push({ t: 'wheel', x: wx, y: wy }); d.wx -= wx; d.wy -= wy; }
    if (!ev.length || !d.to) return;
    d.busy = true;
    try { await api('/api/v1/m/desk', { method: 'POST', json: { to: d.to, events: ev }, keepalive: true }); d.bad = 0; } catch (e) { if (!d.bad++) toast(e.message); d.q = []; }
    d.busy = false;
    if (d.q.length || Math.abs(d.dx) >= 1 || Math.abs(d.dy) >= 1 || Math.abs(d.wx) >= 1 || Math.abs(d.wy) >= 1) flush();
  };
  const put = (...e) => { move(); d.q.push(...e); flush(); };
  // I movimenti già fatti vengono prima del clic.
  const move = () => { const x = Math.trunc(d.dx), y = Math.trunc(d.dy); if (x || y) { d.q.push({ t: 'move', x, y }); d.dx -= x; d.dy -= y; } };
  const click = (b) => put({ t: 'button', b, down: true }, { t: 'button', b, down: false });
  const combo = (names) => { const k = names.map((n) => KEY[n]); put(...k.map((x) => ({ t: 'key', k: x, down: true })), ...k.slice().reverse().map((x) => ({ t: 'key', k: x, down: false }))); };
  d.stop = () => { d.off = true; state.desk = null; document.body.classList.remove('dk'); api('/api/v1/m/desk', { method: 'DELETE', keepalive: true }).catch(() => {}); };
  document.body.classList.add('dk');
  const key = (n, t, l) => `<button data-k="${n}" aria-label="${esc(l || t)}">${t}</button>`;
  main.innerHTML = `<div class="seg" id="dkto" role="group"></div>
    <div class="pad" id="dkpad" role="application" aria-label="${T('Tavoletta: muovi il puntatore', 'Touchpad: move the pointer')}"><p>${T('Scorri per muovere il puntatore · tocca per fare clic<br>due dita: rotella · tocco con due dita: tasto destro<br>tocca e trascina subito dopo: sposta le cose', 'Slide to move the pointer · tap to click<br>two fingers: scroll · two-finger tap: right click<br>tap then drag at once: move things')}</p></div>
    <div class="mb"><button data-b="1">${T('Sinistro', 'Left')}</button><button data-b="3">${T('Destro', 'Right')}</button></div>
    <div class="row dkt"><input type="text" id="dktext" autocapitalize="off" autocomplete="off" enterkeyhint="send" placeholder="${T('Scrivi sul PC…', 'Type on the PC…')}"><button class="btn primary" id="dksend">${T('Scrivi', 'Type')}</button>${canScan() ? `<button class="btn" id="dkscan" aria-label="${T('Leggi codici', 'Read codes')}">▦</button>` : ''}</div>
    <div class="keys">${key('esc', 'Esc')}${key('tab', 'Tab')}${key('up', '↑', T('Su', 'Up'))}${key('back', '⌫', T('Cancella', 'Backspace'))}${key('enter', T('Invio', 'Enter'))}${key('alt+tab', '⇄', T('Cambia finestra', 'Switch window'))}${key('left', '←', T('Sinistra', 'Left'))}${key('down', '↓', T('Giù', 'Down'))}${key('right', '→', T('Destra', 'Right'))}${key('win', '⊞', T('Tasto Windows', 'Windows key'))}
      ${key('ctrl+c', T('Copia', 'Copy'))}${key('ctrl+v', T('Incolla', 'Paste'))}${key('ctrl+z', T('Annulla', 'Undo'))}${key('ctrl+a', T('Tutto', 'All'))}${key('win+l', '🔒', T('Blocca il PC', 'Lock the PC'))}</div>
    <details><summary>${T('Presentazioni e musica', 'Slides and music')}</summary><div class="keys">${key('pgup', '◀', T('Pagina precedente', 'Previous slide'))}${key('pgdn', '▶', T('Pagina successiva', 'Next slide'))}${key('f5', T('Avvia', 'Start'))}${key('b', T('Nero', 'Black'))}${key('esc', T('Esci', 'Exit'))}${key('prev', '⏮', T('Precedente', 'Previous'))}${key('play', '⏯', T('Riproduci o pausa', 'Play or pause'))}${key('next', '⏭', T('Successivo', 'Next'))}${key('voldn', '🔉', T('Volume giù', 'Volume down'))}${key('volup', '🔊', T('Volume su', 'Volume up'))}</div></details>`;
  deskPcs((state.mail && state.mail.desk) || []);
  const pad = $('#dkpad'), touches = new Map(); let t0 = 0, moved = 0, most = 0, lastTap = 0, drag = false;
  pad.onpointerdown = (e) => {
    e.preventDefault(); try { pad.setPointerCapture(e.pointerId); } catch (_) { /* dito già alzato */ }
    if (!touches.size) { t0 = performance.now(); moved = 0; most = 0; if (t0 - lastTap < 260) { drag = true; put({ t: 'button', b: 1, down: true }); } }
    touches.set(e.pointerId, [e.clientX, e.clientY, performance.now()]); most = Math.max(most, touches.size); pad.classList.add('on');
  };
  pad.onpointermove = (e) => {
    const p = touches.get(e.pointerId); if (!p) return; const x = e.clientX - p[0], y = e.clientY - p[1], now = performance.now(), dt = Math.max(4, now - p[2]); if (!x && !y) return;
    touches.set(e.pointerId, [e.clientX, e.clientY, now]); moved += Math.hypot(x, y);
    if (moved < 3) return;
    if (touches.size >= 2) { d.wx -= x * 4 / touches.size; d.wy += y * 4 / touches.size; }
    // Piano è preciso, veloce attraversa lo schermo.
    else { const f = 1 + Math.min(3, Math.hypot(x, y) / dt * 1.6); d.dx += x * f; d.dy += y * f; }
    flush();
  };
  const up = (e) => {
    if (!touches.delete(e.pointerId) || touches.size) return; pad.classList.remove('on'); const now = performance.now();
    if (drag) { drag = false; put({ t: 'button', b: 1, down: false }); lastTap = 0; return; }
    if (now - t0 < 260 && moved < 9 && e.type !== 'pointercancel') { if (most >= 2) click(3); else { click(1); lastTap = now; } }
  };
  pad.onpointerup = up; pad.onpointercancel = up; pad.oncontextmenu = (e) => e.preventDefault();
  main.querySelectorAll('[data-b]').forEach((b) => { const n = +b.dataset.b; let is = false; b.onpointerdown = (e) => { e.preventDefault(); is = true; b.setPointerCapture(e.pointerId); put({ t: 'button', b: n, down: true }); }; b.onpointerup = b.onpointercancel = () => { if (is) { is = false; put({ t: 'button', b: n, down: false }); } }; b.oncontextmenu = (e) => e.preventDefault(); });
  main.querySelectorAll('[data-k]').forEach((b) => { let rep = 0; const k = b.dataset.k.split('+'), again = ['up', 'down', 'left', 'right', 'back', 'voldn', 'volup'].includes(b.dataset.k); b.onpointerdown = (e) => { e.preventDefault(); if (navigator.vibrate) navigator.vibrate(12); combo(k); if (again) rep = setTimeout(function f() { combo(k); rep = setTimeout(f, 70); }, 420); }; b.onpointerup = b.onpointerleave = b.onpointercancel = () => clearTimeout(rep); b.onkeydown = (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); combo(k); } }; b.oncontextmenu = (e) => e.preventDefault(); });
  const text = () => { const t = $('#dktext').value; if (t) put({ t: 'text', s: t }); else combo(['enter']); $('#dktext').value = ''; };
  $('#dksend').onclick = text; $('#dktext').onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); text(); } };
  if ($('#dkscan')) $('#dkscan').onclick = () => readCode((t) => put({ t: 'text', s: t + '\n' }));
}

// ---------------------------------------------------------- guarda

/** Perché fotocamera o microfono non partono, e cosa fare. */
function whyNoMedia(e, mic) {
  const what = mic ? T('il microfono', 'the microphone') : T('la fotocamera', 'the camera');
  if (e.name === 'NotAllowedError') {
    const app = /iPhone|iPad|Macintosh/.test(navigator.userAgent) ? T(`Impostazioni › Safari › ${mic ? 'Microfono' : 'Fotocamera'} › Consenti`, `Settings › Safari › ${mic ? 'Microphone' : 'Camera'} › Allow`) : T(`Impostazioni › App › il tuo browser (per esempio Chrome) › Autorizzazioni › ${mic ? 'Microfono' : 'Fotocamera'} › Consenti`, `Settings › Apps › your browser (for example Chrome) › Permissions › ${mic ? 'Microphone' : 'Camera'} › Allow`);
    return T(`Il telefono non permette al browser di usare ${what}`, `The phone does not let the browser use ${what}`) + `|1. ${app}|2. ${T('Tocca il simbolo a sinistra dell’indirizzo della pagina › Autorizzazioni › Consenti', 'Tap the symbol to the left of the page address › Permissions › Allow')}|3. ${T('Ricarica la pagina e riprova', 'Reload the page and try again')}`;
  }
  if (e.name === 'NotReadableError') return T(`Un’altra app sta usando ${what}`, `Another app is using ${what}`) + `|${T('Chiudila e riprova', 'Close it and try again')}`;
  if (e.name === 'NotFoundError') return T(`Il browser non trova ${what}`, `The browser cannot find ${what}`);
  return `${T('Non parte', 'Cannot start')}: ${e.message}`;
}
/** Un avviso che resta finché non lo si chiude: qui servono dei passaggi. */
function tellMedia(e, mic) {
  const [head, ...rest] = whyNoMedia(e, mic).split('|'), d = document.createElement('dialog'); d.className = 'askb';
  d.innerHTML = `<form method="dialog"><h3>${esc(head)}</h3>${rest.map((r) => `<p>${esc(r)}</p>`).join('')}<div class="actions"><button class="btn primary">OK</button></div></form>`; document.body.append(d); d.onclose = () => d.remove(); d.showModal();
}

function stopViewing() {
  const v = state.viewing;
  if (!v) return;
  state.viewing = null;
  if (v.img) { v.img.onload = v.img.onerror = null; v.img.removeAttribute('src'); }
  if (v.abort) v.abort.abort();
  if (v.ctx) v.ctx.close().catch(() => {});
}

async function tabWatch() {
  main.innerHTML = `<h2>${T('Webcam e microfoni', 'Webcams and microphones')}</h2><div id="srcs"><p class="muted">…</p></div><div id="player"></div><div id="now"></div>`;
  devicesNow(); every(5000, () => { if (!document.hidden && !state.viewing) devicesNow(); });
  let s;
  try {
    s = await api('/api/v1/m/sources');
  } catch (e) {
    $('#srcs').innerHTML = `<p class="note bad">${esc(e.message)}</p>`;
    return;
  }
  const item = (x, kind) => `<li><span class="ic">${x.phone ? '📱' : kind === 'video' ? '🎥' : '🎙️'}</span><div class="grow name">${esc(x.name)}</div><button class="btn small primary" data-${kind}="${esc(x.key)}" data-name="${esc(x.name)}">${kind === 'video' ? T('Guarda', 'Watch') : T('Ascolta', 'Listen')}</button></li>`;
  const none = `<li class="muted">${T('Nessuno condiviso adesso.', 'None shared right now.')}</li>`;
  const st = s.studio ? `<div class="card"><h3>${T('Foto in studio', 'Studio photos')}</h3><ul class="list"><li><span class="ic">📸</span><div class="grow name">${esc(s.studio)}</div><button class="btn small primary" id="gostudio">${T('Guarda e scegli', 'Look and choose')}</button></li></ul></div>` : '';
  $('#srcs').innerHTML = `${st}
    <div class="card"><h3>${T('Video', 'Video')}</h3><ul class="list">${s.video.map((x) => item(x, 'video')).join('') || none}</ul></div>
    ${(s.windows || []).length ? `<div class="card"><h3>${T('Programmi', 'Programs')}</h3><p class="muted small">${T('Solo da guardare: da qui non si toccano.', 'Only to watch: they cannot be touched from here.')}</p><ul class="list">${s.windows.map((x) => `<li><span class="ic">🖥️</span><div class="grow"><div class="name">${esc(x.name)}</div><div class="muted small">${esc(x.pc)}${x.min ? T(' · ridotto a icona', ' · minimized') : ''}</div></div><button class="btn small primary" data-video="${esc(x.key)}" data-name="${esc(x.name)}">${T('Guarda', 'Watch')}</button></li>`).join('')}</ul></div>` : ''}
    <div class="card"><h3>${T('Audio', 'Audio')}</h3><ul class="list">${s.audio.map((x) => item(x, 'audio')).join('') || none}</ul></div>`;
  if (st) $('#gostudio').onclick = watchStudio;
  main.querySelectorAll('[data-video]').forEach((b) => (b.onclick = () => watchVideo(b.dataset.video, b.dataset.name)));
  main.querySelectorAll('[data-audio]').forEach((b) => (b.onclick = () => listenAudio(b.dataset.audio, b.dataset.name)));
}

/** Chi sta usando i dispositivi del server, solo da vedere. */
async function devicesNow() {
  const l = await api('/api/v1/m/state').catch(() => null), box = $('#now'); if (!l || !box || state.tab !== 'watch') return;
  const ic = { printer: '🖨️', scanner: '🖼️', webcam: '🎥', still_camera: '📷', storage: '💾', audio: '🎙️', input: '⌨️', bluetooth: '🔵', network: '🌐' };
  const st = (d) => (!d.online ? ['bad', T('Scollegato', 'Unplugged')] : d.holder ? ['warn', `${T('In uso', 'In use')}: ${d.holder}${d.queue ? T(` · ${d.queue} in coda`, ` · ${d.queue} waiting`) : ''}`] : d.closed ? ['warn', `${T('Fuori orario', 'Closed')} · ${d.closed}`] : ['good', T('Libero', 'Free')]);
  let g = null; const html = !l.length ? '' : `<div class="card"><h3>${T('Dispositivi adesso', 'Devices now')}</h3><ul class="list">${l.map((d) => { const [c, t] = st(d), h = d.group !== g && (d.group || g) ? `<li class="grp">${esc(d.group || T('Senza gruppo', 'No group'))}</li>` : ''; g = d.group; return `${h}<li><span class="ic">${ic[d.kind] || '🔌'}</span><div class="grow"><div class="name">${esc(d.name)}</div><div class="st ${c}">${esc(t)}</div>${d.note ? `<div class="muted">${esc(d.note)}</div>` : ''}</div></li>`; }).join('')}</ul></div>`;
  if (box.innerHTML !== html && box.dataset.h !== html) { box.dataset.h = html; box.innerHTML = html; }
}

/** Le foto dello scatto in studio, a tutto schermo, con il cuore a quelle scelte. */
function watchStudio() {
  const box = document.createElement('div');
  box.className = 'stu';
  box.innerHTML = `<div class="stu-ph"><img alt="" hidden><p>${T('La prima foto compare qui.', 'The first photo shows up here.')}</p></div>
    <div class="stu-top"><button data-a="close" aria-label="${T('Chiudi', 'Close')}">✕</button><span></span><button data-a="mine" aria-pressed="false">♥ <b>0</b></button></div>
    <button class="stu-new" data-a="last" hidden>${T('Nuova foto', 'New photo')} ›</button>
    <div class="stu-bot"><button data-a="prev" aria-label="${T('Prima', 'Previous')}">‹</button><button data-a="heart" aria-pressed="false" aria-label="${T('Mi piace', 'I like it')}">♡</button><button data-a="next" aria-label="${T('Dopo', 'Next')}">›</button></div>`;
  document.body.append(box);
  const el = (a) => box.querySelector(`[data-a=${a}]`), img = box.querySelector('img');
  let shots = [], cur = null, mine = false, rev = 0, live = true, turn = 0;
  const url = (n, t) => `/api/v1/m/studio/${encodeURIComponent(n)}?thumb=${t}`;
  const list = () => (mine ? shots.filter((s) => s.star) : shots);
  const paint = () => {
    const l = list(), i = l.findIndex((s) => cur && s.k === cur.k);
    box.querySelector('.stu-top span').textContent = l.length ? `${i + 1} ${T('di', 'of')} ${l.length}` : '';
    el('mine').querySelector('b').textContent = shots.filter((s) => s.star).length;
    el('heart').textContent = cur && cur.star ? '♥' : '♡';
    el('heart').setAttribute('aria-pressed', !!(cur && cur.star));
    el('prev').disabled = i <= 0; el('next').disabled = i < 0 || i >= l.length - 1; el('heart').disabled = !cur;
  };
  const show = (s) => {
    cur = s || null; paint();
    img.hidden = !cur; box.querySelector('p').hidden = !!cur;
    if (!cur) return;
    if (cur === shots[shots.length - 1]) el('last').hidden = true;
    const me = ++turn, big = new Image();
    big.onload = () => { if (me === turn) img.src = big.src; };
    big.src = url(cur.show, 3);
    if (!img.src || !big.complete) img.src = url(cur.show, 1);
  };
  const move = (d) => { const l = list(), i = l.findIndex((s) => cur && s.k === cur.k), t = l[i + d]; if (t) show(t); };
  const heart = async () => {
    if (!cur) return;
    const s = cur; s.star = !s.star; paint();
    el('heart').classList.remove('pop'); void el('heart').offsetWidth; el('heart').classList.add('pop');
    if (navigator.vibrate) navigator.vibrate(12);
    await api(`/api/v1/m/studio/${encodeURIComponent(s.show)}`, { method: 'PUT', json: s.star }).catch((e) => { s.star = !s.star; paint(); toast(e.message); });
  };
  const close = () => { live = false; box.remove(); };
  box.onclick = (e) => {
    const b = e.target.closest('[data-a]'); if (!b) return;
    ({ close, prev: () => move(-1), next: () => move(1), heart, last: () => show(shots[shots.length - 1]), mine: () => { mine = !mine; b.setAttribute('aria-pressed', mine); show(list().find((s) => cur && s.k === cur.k) || list()[0] || (mine ? null : shots[shots.length - 1])); } })[b.dataset.a]();
  };
  // Si scorre con il dito, due tocchi per il cuore.
  let x0 = null, tap = 0;
  const ph = box.querySelector('.stu-ph');
  ph.onpointerdown = (e) => { x0 = e.clientX; };
  ph.onpointerup = (e) => { if (x0 === null) return; const d = e.clientX - x0; x0 = null; if (Math.abs(d) > 45) move(d < 0 ? 1 : -1); else { const t = Date.now(); if (t - tap < 320) { heart(); tap = 0; } else tap = t; } };
  (async () => {
    let bad = 0;
    while (live && box.isConnected) {
      try {
        const r = await api(`/api/v1/m/studio?rev=${rev}&wait=${rev ? 20 : 0}`);
        bad = 0;
        if (!live) return;
        if (!r.on) { toast(T('Lo scatto in studio è finito.', 'The studio session is over.')); close(); tabWatch(); return; }
        rev = r.rev;
        const m = new Map(), was = shots.length, last = shots[was - 1];
        for (const s of r.shots) { const k = s.name.replace(/\.[^.]+$/, '').toLowerCase(), g = m.get(k) || { k, show: s.name, star: false }; if (/\.jpe?g$/i.test(s.name)) g.show = s.name; g.star = g.star || s.star; m.set(k, g); }
        const atEnd = !cur || (last && cur.k === last.k);
        shots = [...m.values()];
        const end = shots[shots.length - 1], fresh = end && (!last || end.k !== last.k);
        const same = cur && shots.find((s) => s.k === cur.k);
        if (fresh && atEnd && !mine) show(end);
        else { if (fresh && was) el('last').hidden = false; if (same && same.show === cur.show) { cur = same; paint(); } else show(same || end); }
      } catch (e) {
        if (++bad > 4) { toast(e.message); close(); return; }
        await new Promise((ok) => setTimeout(ok, 1200));
      }
    }
  })();
}

/** Due dita (o due tocchi) per ingrandire, un dito per spostarsi. */
function zoomable(box, img) {
  let z = 1, x = 0, y = 0, tap = 0, from = null; const p = new Map();
  const put = () => { const w = box.clientWidth * (z - 1) / 2, h = box.clientHeight * (z - 1) / 2; x = Math.max(-w, Math.min(w, x)); y = Math.max(-h, Math.min(h, y)); img.style.transform = z > 1 ? `translate(${x}px,${y}px) scale(${z})` : ''; box.style.touchAction = z > 1 ? 'none' : 'pan-y'; };
  const at = () => { const a = [...p.values()], n = a.length, r = box.getBoundingClientRect(); return { cx: a.reduce((s, q) => s + q.x, 0) / n - r.left - r.width / 2, cy: a.reduce((s, q) => s + q.y, 0) / n - r.top - r.height / 2, d: n > 1 ? Math.hypot(a[0].x - a[1].x, a[0].y - a[1].y) : 0 }; };
  const start = () => { from = p.size ? { ...at(), z, x, y } : null; };
  const zoom = (nz, cx, cy, f) => { nz = Math.max(1, Math.min(6, nz)); x = cx - (f.cx - f.x) * nz / f.z; y = cy - (f.cy - f.y) * nz / f.z; z = nz; put(); };
  box.onpointerdown = (e) => { if (e.target.closest('button')) return; p.set(e.pointerId, { x: e.clientX, y: e.clientY }); if (z > 1 || p.size > 1) box.setPointerCapture(e.pointerId); start(); if (p.size === 1) { from.t = Date.now(); from.px = e.clientX; from.py = e.clientY; } };
  box.onpointermove = (e) => { if (!p.has(e.pointerId) || !from) return; p.set(e.pointerId, { x: e.clientX, y: e.clientY }); const n = at(); if (p.size > 1 && from.d) zoom(from.z * n.d / from.d, n.cx, n.cy, from); else if (z > 1) zoom(z, n.cx, n.cy, from); };
  const end = (e) => {
    const f = from; if (!p.delete(e.pointerId)) return; start();
    if (e.type !== 'pointerup' || p.size || !f || !f.t || Math.hypot(e.clientX - f.px, e.clientY - f.py) > 12 || Date.now() - f.t > 300) return;
    if (Date.now() - tap < 350) { tap = 0; if (z > 1) { z = 1; x = y = 0; put(); } else zoom(2.5, f.cx, f.cy, { cx: f.cx, cy: f.cy, x: 0, y: 0, z: 1 }); } else tap = Date.now();
  };
  box.onpointerup = box.onpointercancel = end;
  put();
}

function watchVideo(key, name) {
  stopViewing();
  const pl = $('#player');
  const base = '/api/v1/devices/' + encodeURIComponent(key);
  pl.innerHTML = `<div class="card stack">
    <div class="viewer${key.startsWith('cast:') ? ' win' : ''}"><img alt="" draggable="false"><span class="over">${esc(name)}</span><button class="out" aria-label="${T('Esci da schermo intero', 'Leave full screen')}">✕</button></div>
    <div class="row"><button class="btn grow" id="snap">📸 ${T('Foto', 'Photo')}</button><button class="btn grow" id="full">⛶ ${T('Schermo intero', 'Full screen')}</button><button class="btn danger" id="stop">■</button></div></div>`;
  const img = pl.querySelector('img');
  zoomable(pl.querySelector('.viewer'), img);
  const v = (state.viewing = { img }), on = () => state.viewing === v, nap = (ms) => new Promise((k) => setTimeout(k, ms));
  let tries = 0, seen = 0, dog = 0;
  // Un'immagine che non si apre non dice perché: lo si chiede al server.
  const still = async () => {
    try { const r = await fetch(`${base}/snapshot?t=${Date.now()}`, { headers: { 'x-lanusb': '1' } }); return r.ok ? { pic: await r.blob() } : { why: (await r.json().catch(() => ({}))).error || r.statusText }; } catch (_) { return { why: T('il server non risponde', 'the server does not answer') }; }
  };
  const tell = (why) => {
    const box = pl.querySelector('.viewer'), b = document.createElement('div'); b.className = 'noimg'; box.querySelectorAll('.noimg').forEach((x) => x.remove()); box.append(b);
    b.innerHTML = `<b>${T('Il video non arriva', 'No video')}</b><p>${esc(why)}</p><button class="btn">${T('Riprova', 'Try again')}</button>`; b.querySelector('button').onclick = () => { b.remove(); tries = 0; go(); };
  };
  // Il telefono non apre il flusso: le immagini una alla volta, da sole.
  const oneByOne = async (first) => {
    let r = { pic: first }, old = ''; img.onload = img.onerror = null;
    while (on()) {
      if (r.why) { if (old) URL.revokeObjectURL(old); tell(r.why); return; }
      const u = URL.createObjectURL(r.pic), t = performance.now(); img.src = u; await img.decode().catch(() => {}); if (old) URL.revokeObjectURL(old); old = u;
      if (document.hidden) await nap(500); r = await still(); await nap(Math.max(0, 70 - (performance.now() - t)));
    }
    if (old) URL.revokeObjectURL(old);
  };
  const broken = async () => {
    clearTimeout(dog); if (!on()) return; img.onerror = null; img.removeAttribute('src');
    if (seen && Date.now() - seen > 20000) tries = 0;
    const r = await still(); if (!on()) return;
    if (r.why) return tell(r.why);
    if (seen && ++tries < 3) { await nap(600); if (on()) go(); } else oneByOne(r.pic);
  };
  const go = () => { img.onload = () => { seen = seen || Date.now(); clearTimeout(dog); }; img.onerror = broken; dog = setTimeout(() => { if (on() && !img.naturalWidth) broken(); }, 12000); img.src = `${base}/video?adaptive=0&fps=20&t=${Date.now()}`; };
  go();
  $('#stop').onclick = () => {
    stopViewing();
    pl.innerHTML = '';
  };
  $('#snap').onclick = () => window.open(`${base}/snapshot?t=${Date.now()}`, '_blank', 'noopener');
  $('#full').onclick = () => {
    // iPhone non mette a schermo intero una pagina: la si allarga noi.
    const v = pl.querySelector('.viewer'), f = v.requestFullscreen || v.webkitRequestFullscreen;
    if (f) Promise.resolve(f.call(v)).catch(() => v.classList.add('big')); else v.classList.add('big');
  };
  pl.querySelector('.out').onclick = () => { pl.querySelector('.viewer').classList.remove('big'); const x = document.exitFullscreen || document.webkitExitFullscreen; if (x && (document.fullscreenElement || document.webkitFullscreenElement)) x.call(document); };
  pl.scrollIntoView({ behavior: 'smooth' });
}

// Audio del server: campioni PCM a 16 bit letti a pezzi e messi in fila.
async function listenAudio(key, name) {
  stopViewing();
  const pl = $('#player');
  pl.innerHTML = `<div class="card stack"><div class="row"><span class="ic">🎧</span><b class="grow">${esc(name)}</b><button class="btn danger" id="stop">■</button></div><div class="meter"><i></i></div><p class="muted small" id="ast">${T('Collegamento…', 'Connecting…')}</p></div>`;
  $('#stop').onclick = () => {
    stopViewing();
    pl.innerHTML = '';
  };
  const Ctx = window.AudioContext || window.webkitAudioContext;
  const ctx = new Ctx();
  await ctx.resume().catch(() => {});
  const rate = Math.round(ctx.sampleRate) || 48000;
  const abort = new AbortController();
  state.viewing = { ctx, abort };
  const meter = pl.querySelector('.meter > i');
  let next = 0;
  let rest = new Uint8Array(0);
  try {
    const r = await fetch(`/api/v1/devices/${encodeURIComponent(key)}/audio?format=pcm&rate=${rate}&channels=1&bits=16`, { credentials: 'same-origin', signal: abort.signal });
    if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error || r.status);
    $('#ast').textContent = T('In ascolto', 'Listening') + ` · ${rate} Hz`;
    const rd = r.body.getReader();
    for (;;) {
      const { value, done } = await rd.read();
      if (done) break;
      const buf = new Uint8Array(rest.length + value.length);
      buf.set(rest);
      buf.set(value, rest.length);
      const n = buf.length >> 1;
      rest = buf.slice(n * 2);
      if (!n) continue;
      const dv = new DataView(buf.buffer, 0, n * 2);
      const ab = ctx.createBuffer(1, n, rate);
      const ch = ab.getChannelData(0);
      let peak = 0;
      for (let i = 0; i < n; i++) {
        const x = dv.getInt16(i * 2, true) / 32768;
        ch[i] = x;
        peak = Math.max(peak, Math.abs(x));
      }
      meter.style.width = Math.min(100, peak * 140).toFixed(0) + '%';
      const now = ctx.currentTime;
      // Ritardo di 150 ms per assorbire i salti della rete; se si accumula, si recupera.
      if (next < now || next > now + 0.6) next = now + 0.15;
      const src = ctx.createBufferSource();
      src.buffer = ab;
      src.connect(ctx.destination);
      src.start(next);
      next += ab.duration;
    }
  } catch (e) {
    if (state.viewing && state.viewing.abort === abort) $('#ast').textContent = '⚠️ ' + e.message;
  }
}

// ---------------------------------------------------------- manda

function httpsUrl() {
  const p = state.me.https_port;
  return p ? `https://${location.hostname}:${p}/m/` : null;
}

function certGuide() {
  const ios = /iPhone|iPad/.test(navigator.userAgent) || (/Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1);
  const url = httpsUrl();
  return `<div class="card stack">
    <p class="note warn">${T('Fotocamera e microfono nel browser funzionano solo in HTTPS. Serve una volta sola:', 'Camera and microphone in the browser work only over HTTPS. Needed only once:')}</p>
    <ol class="steps">
      <li><a class="btn small" href="/m/ca.crt">⬇️ ${T('Scarica il certificato del server', 'Download the server certificate')}</a></li>
      ${
        ios
          ? `<li>${T('Impostazioni → <b>Profilo scaricato</b> → Installa.', 'Settings → <b>Profile Downloaded</b> → Install.')}</li>
             <li>${T('Impostazioni → Generali → Info → <b>Impostazioni certificati attendibili</b> → attiva «LanUSB … CA».', 'Settings → General → About → <b>Certificate Trust Settings</b> → turn on “LanUSB … CA”.')}</li>`
          : `<li>${T('Android: Impostazioni → Sicurezza → Altre impostazioni → <b>Installa da memoria</b> (o «Crittografia e credenziali») → Certificato CA → scegli il file scaricato.', 'Android: Settings → Security → More settings → <b>Install from storage</b> (or “Encryption & credentials”) → CA certificate → pick the downloaded file.')}</li>`
      }
      <li>${url ? `${T('Apri', 'Open')} <a href="${esc(url)}">${esc(url)}</a>` : T('L\'HTTPS è spento sul server.', 'HTTPS is off on the server.')}</li>
    </ol>
    ${state.me.ca_fingerprint ? `<p class="muted small">${T('Impronta del certificato (deve coincidere con quella mostrata sul server):', 'Certificate fingerprint (must match the one shown on the server):')}<br><span class="mono">${esc(state.me.ca_fingerprint)}</span></p>` : ''}
  </div>`;
}

function wsUrl(path) {
  return (location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host + path;
}

function tabSend() {
  if (!isSecureContext || !navigator.mediaDevices) {
    main.innerHTML = `<h2>${T('Manda fotocamera e microfono', 'Send camera and microphone')}</h2>${certGuide()}`;
    return;
  }
  const cam = state.sending.cam;
  const mic = state.sending.mic;
  main.innerHTML = `
    <h2>${T('Manda fotocamera e microfono', 'Send camera and microphone')}</h2>
    <p class="muted small">${T('Diventano una webcam e un microfono del server: ogni PC li trova in <b>Dispositivi</b> e li usa come webcam e microfono virtuali (Teams, Zoom, OBS…).', 'They become a webcam and a microphone of the server: every PC finds them in <b>Devices</b> and uses them as virtual webcam and microphone (Teams, Zoom, OBS…).')}</p>
    <div class="card stack">
      <div class="row"><b class="grow">📷 ${T('Fotocamera', 'Camera')}</b><span class="chip" id="camst" ${cam ? '' : 'hidden'}>${T('In onda', 'Live')}</span></div>
      <div class="seg" id="facing"><button data-v="environment">${T('Posteriore', 'Back')}</button><button data-v="user">${T('Anteriore', 'Front')}</button></div>
      <div class="seg" id="qual"><button data-v="480">480p</button><button data-v="720">720p</button><button data-v="1080">1080p</button></div>
      <div class="viewer"><video id="pv" playsinline muted autoplay></video><span class="over" id="camfps"></span></div>
      <button class="btn block ${cam ? 'danger' : 'primary'}" id="camgo">${cam ? T('Ferma la fotocamera', 'Stop camera') : T('Manda la fotocamera', 'Send camera')}</button>
    </div>
    <div class="card stack">
      <div class="row"><b class="grow">🎙️ ${T('Microfono', 'Microphone')}</b><span class="chip" id="micst" ${mic ? '' : 'hidden'}>${T('In onda', 'Live')}</span></div>
      <div class="meter"><i id="micm"></i></div>
      <button class="btn block ${mic ? 'danger' : 'primary'}" id="micgo">${mic ? T('Ferma il microfono', 'Stop microphone') : T('Manda il microfono', 'Send microphone')}</button>
    </div>`;
  const opt = (state.camOpt = state.camOpt || { facing: 'environment', q: 720 });
  const seg = (id, key, conv) => {
    const el = $(id);
    const paint = () => el.querySelectorAll('button').forEach((b) => b.classList.toggle('sel', String(opt[key]) === b.dataset.v));
    el.querySelectorAll('button').forEach((b) => {
      b.onclick = () => {
        opt[key] = conv(b.dataset.v);
        paint();
        if (state.sending.cam) restartCam();
      };
    });
    paint();
  };
  seg('#facing', 'facing', String);
  seg('#qual', 'q', Number);
  if (cam) $('#pv').srcObject = cam.stream;
  $('#camgo').onclick = () => (state.sending.cam ? stopCam() : startCam()).then(tabSend);
  $('#micgo').onclick = () => (state.sending.mic ? stopMic() : startMic()).then(tabSend);
}

let wakeLock = null;
async function keepAwake(on) {
  try {
    if (on && !wakeLock && navigator.wakeLock) wakeLock = await navigator.wakeLock.request('screen');
    if (!on && wakeLock && !state.sending.cam && !state.sending.mic) {
      await wakeLock.release();
      wakeLock = null;
    }
  } catch (_) { /* non supportato */ }
}

async function restartCam() {
  await stopCam();
  await startCam();
  if (state.tab === 'send') tabSend();
}

async function startCam() {
  const o = state.camOpt;
  const h = o.q;
  const w = Math.round((h * 16) / 9);
  let stream;
  try {
    stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: o.facing, width: { ideal: w }, height: { ideal: h }, frameRate: { ideal: 30, max: 30 } }, audio: false });
  } catch (e) {
    tellMedia(e);
    return;
  }
  const video = document.createElement('video');
  video.playsInline = true;
  video.muted = true;
  video.srcObject = stream;
  await video.play().catch(() => {});
  const canvas = document.createElement('canvas');
  const c2d = canvas.getContext('2d');
  const s = { stream, video, ws: null, timer: null, frames: 0, last: performance.now(), stopped: false };
  state.sending.cam = s;
  const connect = () => {
    if (s.stopped) return;
    const ws = new WebSocket(wsUrl('/api/v1/m/live/video'));
    ws.binaryType = 'arraybuffer';
    ws.onclose = () => {
      if (!s.stopped) setTimeout(connect, 2000);
    };
    s.ws = ws;
  };
  connect();
  let busy = false;
  // Fino a 25 immagini al secondo; se la rete non tiene il passo, si saltano.
  s.timer = setInterval(() => {
    if (busy || !s.ws || s.ws.readyState !== 1 || s.ws.bufferedAmount > 1.5e6 || !video.videoWidth) return;
    busy = true;
    const vw = video.videoWidth;
    const vh = video.videoHeight;
    const scale = Math.min(1, h / Math.min(vw, vh));
    canvas.width = Math.round(vw * scale) & ~1;
    canvas.height = Math.round(vh * scale) & ~1;
    c2d.drawImage(video, 0, 0, canvas.width, canvas.height);
    canvas.toBlob(
      (b) => {
        busy = false;
        if (b && s.ws && s.ws.readyState === 1) {
          s.ws.send(b);
          s.frames++;
        }
        const now = performance.now();
        if (now - s.last > 1000) {
          const el = document.getElementById('camfps');
          if (el) el.textContent = `${canvas.width}×${canvas.height} · ${Math.round((s.frames * 1000) / (now - s.last))} fps`;
          s.frames = 0;
          s.last = now;
        }
      },
      'image/jpeg',
      0.72,
    );
  }, 40);
  keepAwake(true);
}

async function stopCam() {
  const s = state.sending.cam;
  if (!s) return;
  s.stopped = true;
  state.sending.cam = null;
  clearInterval(s.timer);
  if (s.ws) s.ws.close();
  s.stream.getTracks().forEach((t) => t.stop());
  keepAwake(false);
}

async function startMic() {
  let stream;
  try {
    stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1 }, video: false });
  } catch (e) {
    tellMedia(e, true);
    return;
  }
  const Ctx = window.AudioContext || window.webkitAudioContext;
  const ctx = new Ctx();
  await ctx.resume().catch(() => {});
  const rate = Math.round(ctx.sampleRate);
  const src = ctx.createMediaStreamSource(stream);
  const proc = ctx.createScriptProcessor(2048, 1, 1);
  const mute = ctx.createGain();
  mute.gain.value = 0;
  src.connect(proc);
  proc.connect(mute);
  mute.connect(ctx.destination);
  const s = { stream, ctx, proc, ws: null, stopped: false };
  state.sending.mic = s;
  const connect = () => {
    if (s.stopped) return;
    const ws = new WebSocket(wsUrl('/api/v1/m/live/audio?rate=' + rate));
    ws.binaryType = 'arraybuffer';
    ws.onclose = () => {
      if (!s.stopped) setTimeout(connect, 2000);
    };
    s.ws = ws;
  };
  connect();
  proc.onaudioprocess = (e) => {
    const x = e.inputBuffer.getChannelData(0);
    const out = new Int16Array(x.length);
    let peak = 0;
    for (let i = 0; i < x.length; i++) {
      const v = Math.max(-1, Math.min(1, x[i]));
      out[i] = v < 0 ? v * 32768 : v * 32767;
      peak = Math.max(peak, Math.abs(v));
    }
    const m = document.getElementById('micm');
    if (m) m.style.width = Math.min(100, peak * 140).toFixed(0) + '%';
    if (s.ws && s.ws.readyState === 1 && s.ws.bufferedAmount < 256e3) s.ws.send(out.buffer);
  };
  keepAwake(true);
}

async function stopMic() {
  const s = state.sending.mic;
  if (!s) return;
  s.stopped = true;
  state.sending.mic = null;
  if (s.ws) s.ws.close();
  s.proc.onaudioprocess = null;
  s.stream.getTracks().forEach((t) => t.stop());
  await s.ctx.close().catch(() => {});
  keepAwake(false);
}

document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible' && wakeLock === null && (state.sending.cam || state.sending.mic)) keepAwake(true);
});

// ---------------------------------------------------------- telefono

function tabMe() {
  const p = state.me.phone;
  main.innerHTML = `
    <h2>${T('Questo telefono', 'This phone')}</h2>
    <div class="card">
      <p><b>${esc(p.name)}</b></p>
      <p class="muted small">${T('Autorizzato su', 'Authorised on')} ${esc(state.me.server)}${p.expires ? ' · ' + T('ospite fino a ', 'guest until ') + when(p.expires) : ''}</p>
      <p class="muted small">${isSecureContext ? '🔒 ' + T('Collegamento sicuro (HTTPS)', 'Secure connection (HTTPS)') : T('Collegamento in chiaro (HTTP): per fotocamera e microfono serve l\'HTTPS.', 'Plain connection (HTTP): camera and microphone need HTTPS.')}</p>
    </div>
    ${isSecureContext ? '' : certGuide()}
    <div class="card stack">
      <p class="muted small">${T('Aggiungi questa pagina alla schermata Home dal menu del browser per aprirla come un\'app.', 'Add this page to the Home screen from the browser menu to open it like an app.')}</p>
      <button class="btn danger block" id="out">${T('Togli l\'accesso a questo telefono', 'Remove this phone\'s access')}</button>
    </div>`;
  $('#out').onclick = async () => {
    if (!(await sure(T('Il telefono dovrà chiedere di nuovo l\'accesso. Continuare?', 'The phone will have to ask for access again. Continue?')))) return;
    await stopCam();
    await stopMic();
    try {
      await api('/api/v1/m/logout', { method: 'POST' });
    } catch (_) { /* già tolto */ }
    boot();
  };
}

boot();
