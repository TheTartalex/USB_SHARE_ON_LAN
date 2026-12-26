// LanChoice: gli eventi con le foto del negozio, da far scegliere ai clienti
// sui tablet dello studio. Le foto si leggono dalle cartelle dove stanno già,
// anche di rete, senza copiarle; oppure si copiano da questo PC.
'use strict';

const dayText = (d) => new Date(`${d}T12:00:00`).toLocaleDateString(LOC, { day: 'numeric', month: 'long', year: 'numeric' });
/** «2026-05-10 Cresima» o «10-05-2026 Cresima» → il giorno e il resto. */
function dayIn(name) {
  const m = name.match(/(\d{4})[-_. ](\d{1,2})[-_. ](\d{1,2})/) || name.match(/(\d{1,2})[-_. ](\d{1,2})[-_. ](\d{4})/); if (!m) return { title: name, day: '' };
  const [y, mo, d] = m[1].length === 4 ? [m[1], m[2], m[3]] : [m[3], m[2], m[1]]; if (+mo < 1 || +mo > 12 || +d < 1 || +d > 31) return { title: name, day: '' };
  return { title: name.replace(m[0], ' ').replace(/^[\s\-_.]+|[\s\-_.]+$/g, '').replace(/\s+/g, ' ') || name, day: `${y}-${mo.padStart(2, '0')}-${d.padStart(2, '0')}` };
}
const inPath = (a, b) => (a ? `${a}/${b}` : b);
const nPhotos = (n) => (n === 1 ? L('1 foto', '1 photo') : L(`${n} foto`, `${n} photos`));
const nFolders = (n) => (n === 1 ? L('1 cartella', '1 folder') : L(`${n} cartelle`, `${n} folders`));
/** Invio in un campo di ricerca non chiude la finestra. */
const noEnter = (i) => i.addEventListener('keydown', (e) => { if (e.key === 'Enter') e.preventDefault(); });

/** Aggiunge o cambia una cartella; torna `{ id }`, o `null`. */
async function placeForm(was) {
  let b, err = '', v = was ? { ...was } : { path: '', name: '', user: '', password: '' };
  for (;;) {
    const ok = await dialog(`<h3>${was ? L('Modifica la cartella', 'Change the folder') : L('Aggiungi una cartella', 'Add a folder')}</h3><p class="meta">${L('LanChoice legge le foto da qui, senza copiarle e senza modificarle.', 'LanChoice reads the photos from here, without copying or changing them.')}</p>${err ? `<p class="gb-warn bad">${esc(err)}</p>` : ''}
      <label class="field">${L('Percorso, di rete o di questo server', 'Path, on the network or on this server')} <input type="text" name="path" maxlength="500" spellcheck="false" autocomplete="off" placeholder="\\\\NAS\\Foto" value="${esc(v.path)}"></label><label class="field">${L('Come la chiami (facoltativo)', 'What you call it (optional)')} <input type="text" name="name" maxlength="40" autocomplete="off" value="${esc(v.name || '')}"></label>
      <div data-net><div class="fields"><label class="field">${L('Nome utente del NAS o del PC', 'User name on the NAS or PC')} <input type="text" name="user" maxlength="120" autocomplete="off" spellcheck="false" value="${esc(v.user || '')}"></label><label class="field">Password <input type="password" name="psw" maxlength="200" autocomplete="new-password" placeholder="${was && was.secret ? L('quella di prima', 'the same as before') : ''}" value="${esc(v.password || '')}"></label></div>
      <p class="meta">${L('Di solito servono: il server LanUSB lavora anche senza nessuno collegato a Windows, quindi non usa il tuo accesso. Basta un utente che può solo leggere. Restano su questo PC, in un file che leggono solo gli amministratori.', 'They are usually needed: the LanUSB server also works with nobody signed in to Windows, so it does not use your sign-in. A read-only user is enough. They stay on this PC, in a file only administrators can read.')}</p></div>
      <div class="actions"><button class="btn" value="">${L('Annulla', 'Cancel')}</button><button class="btn p" value="ok">${L('Prova e salva', 'Test and save')}</button></div>`, { onOpen: (d) => { b = d; const p = d.querySelector('[name=path]'), f = () => (d.querySelector('[data-net]').hidden = !/^\s*"?(\\\\|\/\/|smb:|[a-z]:)/i.test(p.value)); p.oninput = f; f(); p.focus(); } });
    if (ok !== 'ok') return null; const g = (n) => b.querySelector(`[name=${n}]`).value; v = { path: g('path'), name: g('name'), user: g('user'), password: g('psw') };
    toast(L('Provo la cartella…', 'Testing the folder…'));
    try { const r = await srv('/choice/places', { method: 'POST', json: { id: was ? was.id : '', path: v.path, name: v.name, user: v.user, password: v.password || null } }); toast(L('Funziona', 'It works')); return r; } catch (e) { err = e.message; }
  }
}

/** Le cartelle aperte a LanChoice e lo spazio delle anteprime. */
async function placesDialog() {
  for (;;) {
    const r = await srv('/choice/places', { fresh: true }), find = (id) => r.places.find((p) => p.id === id); let mb = null;
    const ok = await dialog(`<h3>${L('Cartelle di LanChoice', 'LanChoice folders')}</h3><p class="meta">${L('Da qui gli eventi leggono le foto: un NAS, un altro PC o un disco di questo server. Sul server non si copia niente.', 'Events read their photos from here: a NAS, another PC or a disk of this server. Nothing is copied to the server.')}</p>
      ${r.places.length ? `<ul class="lc-ps">${r.places.map((p) => `<li><span><b>${esc(p.name)}</b><code>${esc(p.path)}</code><span class="meta">${p.events === 1 ? L('1 evento', '1 event') : L(`${p.events} eventi`, `${p.events} events`)}</span></span>${r.admin ? `<button class="btn" value="e${p.id}">${L('Modifica…', 'Change…')}</button><button class="btn danger" value="d${p.id}">${L('Togli', 'Remove')}</button>` : ''}</li>`).join('')}</ul>` : `<p class="gb-warn">${L('Ancora nessuna cartella.', 'No folders yet.')}</p>`}
      ${r.admin ? `<label class="field">${L('Spazio massimo per le anteprime sul server', 'Maximum space for previews on the server')} <select name="mb">${[...new Set([200, 500, 1000, 2000, 5000, r.cache.mb])].sort((a, z) => a - z).map((n) => `<option value="${n}" ${n === r.cache.mb ? 'selected' : ''}>${size(n * 1048576)}</option>`).join('')}</select></label>` : `<p class="gb-warn">${L('Per sicurezza le cartelle si aggiungono solo dal PC server.', 'For safety, folders are added only from the server PC.')}</p>`}
      <p class="meta">${L(`Adesso le anteprime occupano ${size(r.cache.used)}. Servono a non far aspettare il cliente: si rifanno da sole e le più vecchie si cancellano.`, `Previews now take ${size(r.cache.used)}. They keep customers from waiting: they are remade by themselves and the oldest are deleted.`)}</p>
      <div class="actions"><button class="btn" value="">${L('Chiudi', 'Close')}</button>${r.admin ? `<button class="btn p" value="new">${L('Aggiungi una cartella…', 'Add a folder…')}</button>` : ''}</div>`, { onOpen: (d) => { const m = d.querySelector('[name=mb]'); if (m) m.onchange = () => { mb = +m.value; act(() => srv('/choice/cache', { method: 'PUT', json: { mb } }), L('Salvato', 'Saved')); }; } });
    if (!ok) return; if (ok === 'new') await placeForm(); else if (ok[0] === 'e') await placeForm(find(ok.slice(1)));
    else { const p = find(ok.slice(1)); if (await sure(p.events ? L(`Togliere «${p.name}»? Gli eventi che la usano restano con le loro scelte, ma non mostrano più le foto. I file non si toccano.`, `Remove “${p.name}”? The events that use it stay with their choices, but no longer show the photos. The files are not touched.`) : L(`Togliere «${p.name}»? I file non si toccano.`, `Remove “${p.name}”? The files are not touched.`))) await act(() => srv('/choice/places/' + p.id, { method: 'DELETE' })); }
  }
}

/** Sceglie una cartella; torna { place, path, dirs, photos }, «copy» o `null`. */
async function pickFolder(places, copy) {
  let at = { place: (places.find((p) => p.id === localStorage.getItem('lanusb-lcplace')) || places[0]).id, path: '' }, got = null, seq = 0;
  const ok = await dialog(`<h3>${L('Dove sono le foto?', 'Where are the photos?')}</h3><p class="meta">${L('Apri la cartella dell’evento e premi «Usa questa». Le foto si leggono da lì, senza copiarle.', 'Open the event’s folder and press “Use this one”. The photos are read from there, without copying them.')}</p>
    <div class="lc-nav">${places.length > 1 ? `<select name="pl" aria-label="${L('Cartella', 'Folder')}">${places.map((p) => `<option value="${p.id}" ${p.id === at.place ? 'selected' : ''}>${esc(p.name)}</option>`).join('')}</select>` : ''}<nav></nav></div><input type="search" class="lc-q" placeholder="${L('Cerca qui dentro…', 'Search in here…')}" aria-label="${L('Cerca qui dentro…', 'Search in here…')}" autocomplete="off"><div class="lc-fl" tabindex="-1"></div>
    <div class="actions">${copy ? `<button class="btn" value="copy">${L('Copia da questo PC…', 'Copy from this PC…')}</button>` : ''}<span class="grow"></span><button class="btn" value="">${L('Annulla', 'Cancel')}</button><button class="btn p" value="ok" disabled>${L('Usa questa', 'Use this one')}</button></div>`, { cls: 'dlg-lc', onOpen: (d) => {
    const nav = d.querySelector('nav'), list = d.querySelector('.lc-fl'), q = d.querySelector('.lc-q'), use = d.querySelector('[value=ok]'), sel = d.querySelector('[name=pl]'); noEnter(q);
    const rows = () => { const k = q.value.trim().toLowerCase(), v = got.dirs.filter((x) => x.name.toLowerCase().includes(k)); list.innerHTML = `${v.map((x) => `<button type="button" data-d="${esc(x.name)}"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3.5 6.5A1.5 1.5 0 0 1 5 5h4.2l2 2.3H19a1.5 1.5 0 0 1 1.5 1.5v8.7A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5z"/></svg><b>${esc(x.name)}</b><span class="meta">${[x.dirs ? nFolders(x.dirs) : '', x.photos ? nPhotos(x.photos) : ''].filter(Boolean).join(' · ')}</span></button>`).join('')}${got.photos && !k ? `<p class="meta">${L(`Qui dentro ci sono ${nPhotos(got.photos)}`, `There are ${nPhotos(got.photos)} in here`)}</p>` : ''}${!v.length && (k || !got.photos) ? `<p class="meta">${k ? L('Nessuna cartella con questo nome', 'No folder with this name') : L('Cartella vuota', 'Empty folder')}</p>` : ''}`; };
    const load = async (path) => {
      const n = ++seq; at.path = path; got = null; use.disabled = true; q.value = ''; const parts = path ? path.split('/') : [], pl = places.find((p) => p.id === at.place);
      nav.innerHTML = [pl.name, ...parts].map((t, i) => `<button type="button" data-p="${esc(parts.slice(0, i).join('/'))}" ${i === parts.length ? 'aria-current="true"' : ''}>${esc(t)}</button>`).join('<i>›</i>'); list.innerHTML = `<p class="meta">${L('Leggo la cartella…', 'Reading the folder…')}</p>`;
      try { const r = await srv(`/choice/browse?place=${at.place}&path=${enc(path)}`, { fresh: true }); if (n !== seq) return; got = r; use.disabled = !r.dirs.length && !r.photos; rows(); q.hidden = r.dirs.length < 8; } catch (e) { if (n === seq) list.innerHTML = `<p class="gb-warn bad">${esc(e.message)}</p><button type="button" class="btn" data-again>${L('Riprova', 'Try again')}</button>`; }
    };
    nav.onclick = (e) => { const t = e.target.closest('[data-p]'); if (t) load(t.dataset.p); }; q.oninput = () => got && rows(); if (sel) sel.onchange = () => { at.place = sel.value; load(''); };
    list.onclick = (e) => { const t = e.target.closest('[data-d]'); if (t) load(inPath(at.path, t.dataset.d)); else if (e.target.closest('[data-again]')) load(at.path); }; load('');
  } });
  seq++; if (ok === 'copy') return 'copy'; if (ok !== 'ok') return null; localStorage.setItem('lanusb-lcplace', at.place); return { ...at, ...got };
}

/** Di chi sono le cartelle trovate; torna le cartelle dell'evento, o `null`. */
async function shareFolders(p) {
  const src = (path, o) => ({ place: p.place, path, name: o.name || '', each: !!o.each, skip: o.skip || [], flat: !!o.flat }), here = p.path.split('/').pop();
  if (!p.dirs.length) return [src(p.path, { name: here })];
  const PARENT = /singol|individ|client|famigl|ritratt|ragazz|bambin|portrait|person|kunde|invit|numer/i, ALL = /chies|church|kirche|iglesia|église|altar|cerimon|ceremon|funzion|messa|grupp|group|ristorant|restaurant|festa|party|tutti|comun|general|sala|esterni|coro|taglio|torta/i;
  const guess = p.dirs.map((d) => (!d.photos && !d.dirs ? '' : d.dirs && !d.photos && PARENT.test(d.name) ? 'each' : ALL.test(d.name) ? 'all' : PARENT.test(d.name) && d.dirs ? 'each' : null)), rest = guess.filter((g) => g === null).length, many = rest >= 3 && !guess.includes('each');
  p.dirs.forEach((d, i) => { if (guess[i] === null) guess[i] = many ? 'one' : d.dirs >= 3 && !d.photos ? 'each' : 'all'; });
  const roles = [['all', L('uguale per tutti', 'the same for everyone')], ['one', L('di un solo cliente', 'one customer’s own')], ['each', L('ha dentro una cartella per cliente', 'holds one folder per customer')], ['', L('non usarla', 'do not use it')]]; let b;
  const ok = await dialog(`<h3>${L('Di chi sono queste foto?', 'Whose photos are these?')}</h3><p class="meta">${L('Ogni cliente vedrà la sua cartella e quelle uguali per tutti, mai quelle degli altri.', 'Each customer will see their own folder and the ones shared by everyone, never other people’s.')}</p>
    ${p.dirs.length > 6 ? `<div class="lc-nav"><select data-all><option value="-">${L('Imposta tutte come…', 'Set all as…')}</option>${roles.map(([k, t]) => `<option value="${k}">${t}</option>`).join('')}</select></div>` : ''}<div class="lc-ro">${p.photos ? `<label><b>${L('Foto sciolte', 'Loose photos')}</b><span class="meta">${nPhotos(p.photos)}</span><select data-loose><option value="all">${roles[0][1]}</option><option value="">${L('non usarle', 'do not use them')}</option></select></label>` : ''}${p.dirs.map((d, i) => `<label><b>${esc(d.name)}</b><span class="meta">${[d.dirs ? nFolders(d.dirs) : '', d.photos ? nPhotos(d.photos) : ''].filter(Boolean).join(' · ') || L('vuota', 'empty')}</span><select data-r="${i}">${roles.map(([k, t]) => `<option value="${k}" ${k === guess[i] ? 'selected' : ''}>${t}</option>`).join('')}</select></label>`).join('')}</div>
    <p class="meta">${L('Le foto e le cartelle dei clienti che aggiungi dopo compaiono da sole.', 'Photos and customer folders you add later appear by themselves.')}</p><div class="actions"><button class="btn" value="">${L('Annulla', 'Cancel')}</button><button class="btn p" value="ok">${L('Continua', 'Continue')}</button></div>`, { cls: 'dlg-lc', onOpen: (d) => {
    b = d; const all = d.querySelector('[data-all]'), s = [...d.querySelectorAll('.lc-ro select')], f = () => { d.querySelector('[value=ok]').disabled = !s.some((x) => x.value); }; s.forEach((x) => (x.onchange = f)); f(); if (all) all.onchange = () => { if (all.value !== '-') d.querySelectorAll('[data-r]').forEach((x) => (x.value = all.value)); all.value = '-'; f(); };
  } });
  if (ok !== 'ok') return null;
  const role = p.dirs.map((_, i) => b.querySelector(`[data-r="${i}"]`).value), loose = b.querySelector('[data-loose]'), pick = (k) => p.dirs.filter((_, i) => role[i] === k), out = [];
  if (role.includes('one')) out.push(src(p.path, { name: here, each: true, skip: p.dirs.filter((_, i) => role[i] !== 'one').map((d) => d.name) }));
  pick('each').forEach((d) => out.push(src(inPath(p.path, d.name), { name: d.name, each: true }))); pick('all').forEach((d) => out.push(src(inPath(p.path, d.name), { name: d.name })));
  if (loose && loose.value) out.push(src(p.path, { name: here, flat: true })); return out;
}

/** Le cartelle di un evento che c'è già. */
async function eventSources(x) {
  const list = x.sources.map((s) => ({ ...s.source, at: s.at, error: s.error })); let b;
  for (;;) {
    const ok = await dialog(`<h3>${L('Cartelle dell’evento', 'Folders of the event')}</h3><p class="meta">${L('Il nome è quello che legge il cliente. Togliere una cartella non cancella le foto, e le scelte già fatte restano.', 'The name is what the customer reads. Removing a folder does not delete photos, and choices already made stay.')}</p><ul class="lc-ps">${list.map((s, i) => `<li><span>${s.each ? `<b>${L('Una cartella per cliente', 'One folder per customer')}</b>` : `<input type="text" maxlength="40" data-i="${i}" value="${esc(s.name)}" aria-label="${L('Nome del gruppo', 'Group name')}">`}<code>${esc(s.at || s.path)}</code>${s.error ? `<span class="gb-warn bad">${esc(s.error)}</span>` : ''}</span>${list.length > 1 ? `<button class="btn danger" value="d${i}">${L('Togli', 'Remove')}</button>` : ''}</li>`).join('')}</ul>
      <div class="actions"><button class="btn" value="add">${L('Aggiungi una cartella…', 'Add a folder…')}</button><span class="grow"></span><button class="btn" value="">${L('Annulla', 'Cancel')}</button><button class="btn p" value="ok">${L('Salva', 'Save')}</button></div>`, { onOpen: (d) => { b = d; d.querySelectorAll('input').forEach(noEnter); } });
    if (!ok) return false; b.querySelectorAll('[data-i]').forEach((i) => (list[i.dataset.i].name = i.value.trim()));
    if (ok === 'add') { const { places } = await srv('/choice/places', { fresh: true }); if (!places.length) { toast(L('Ancora nessuna cartella.', 'No folders yet.'), true); continue; } const p = await pickFolder(places), s = p && await shareFolders(p); if (s) list.push(...s); } else if (ok[0] === 'd') list.splice(+ok.slice(1), 1);
    else return act(async () => { await srv(`/choice/${x.link.id}/sources`, { method: 'PUT', json: { sources: list } }); return true; }, L('Salvato', 'Saved'));
  }
}

/** «Nuovo evento…»: torna { link, copy } o `null`. */
async function newEvent() {
  let r = await srv('/choice/places', { fresh: true });
  if (!r.places.length) {
    const ok = await dialog(`<h3>${L('Nuovo evento', 'New event')}</h3><p class="meta">${L('Dove sono le foto?', 'Where are the photos?')}</p><div class="lc-two"><button class="btn" value="net" ${r.admin ? '' : 'disabled'}><b>${L('In una cartella', 'In a folder')}</b><span>${r.admin ? L('Un NAS, un altro PC o un disco del server. Si leggono da lì e non occupano spazio.', 'A NAS, another PC or a disk of the server. They are read from there and take no space.') : L('La prima cartella si aggiunge dal PC server, in LanChoice, «Cartelle…».', 'The first folder is added from the server PC, in LanChoice, “Folders…”.')}</span></button><button class="btn" value="copy"><b>${L('Su questo PC', 'On this PC')}</b><span>${L('Si copiano sul server.', 'They are copied to the server.')}</span></button></div><div class="actions"><button class="btn" value="">${L('Annulla', 'Cancel')}</button></div>`);
    if (!ok) return null; if (ok === 'copy') { const link = await newGuestLink('give'); return link && { link, copy: true }; }
    if (!(await placeForm())) return null; r = await srv('/choice/places', { fresh: true });
  }
  const p = await pickFolder(r.places, true); if (!p) return null; if (p === 'copy') { const link = await newGuestLink('give'); return link && { link, copy: true }; }
  const sources = await shareFolders(p); if (!sources) return null;
  const link = await newGuestLink('give', null, { ...dayIn(p.path.split('/').pop() || ''), sources }); return link && { link };
}

async function pageLanChoice(main, arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  main.innerHTML = `<div class="head"><div><h1>LanChoice</h1><p class="sub">${L('Le tue foto, evento per evento: i clienti le scelgono sui tablet dello studio.', 'Your photos, event by event: customers choose them on the studio’s tablets.')}</p></div>
    <div class="actions"><button class="btn" type="button" id="lc-pl">${L('Cartelle…', 'Folders…')}</button><button class="btn" type="button" id="gb-ls">${L('Listini…', 'Price lists…')}</button><button class="btn" type="button" id="gb-rs">${L('Riepilogo stampato…', 'Printed summary…')}</button><button class="btn p" type="button" id="lc-new">${L('Nuovo evento…', 'New event…')}</button></div></div>
    <div id="lc-tb"></div><div class="lc-bar" id="lc-bar" hidden><input type="search" id="lc-q" placeholder="${L('Cerca un evento o un cliente…', 'Search an event or a customer…')}" aria-label="${L('Cerca un evento o un cliente…', 'Search an event or a customer…')}" autocomplete="off"><select id="lc-show" aria-label="${L('Quali eventi', 'Which events')}"></select><select id="lc-sort" aria-label="${L('Ordine', 'Order')}">${[['mine', L('nel mio ordine', 'in my order')], ['day', L('per data', 'by date')], ['name', L('per nome', 'by name')], ['new', L('gli ultimi creati', 'latest created')]].map(([k, t]) => `<option value="${k}">${t}</option>`).join('')}</select></div>
    <div id="lc"><div class="empty">…</div></div><input type="file" id="gb-f" multiple hidden accept="image/*"><input type="file" id="gb-d" webkitdirectory multiple hidden>`;
  if (!(await features()).includes('choice')) { if (alive()) { $('#lc').innerHTML = `<div class="empty">${L('Il server va aggiornato alla 0.4.15.', 'The server needs version 0.4.15.')}</div>`; main.querySelectorAll('.head .btn').forEach((b) => (b.disabled = true)); } return; }
  let lists = [], data = null, det = null, open = arg || '', shown = '', shownT = '', show = 'all', target = null, seq = 0, moving = '';
  const loadLists = async () => { lists = (await srv('/shop', { fresh: true })).shop.lists; }; await loadLists().catch(() => {}); if (!alive()) return;
  const at = guestUrls(), again = () => { shown = shownT = ''; return draw().catch((e) => toast(e.message, true)); }, q = $('#lc-q'), sort = $('#lc-sort'); sort.value = localStorage.getItem('lanusb-lcsort') || 'mine'; if (!sort.value) sort.value = 'mine';
  const cards = guestCards({ data: () => ({ links: det ? [det] : [], tablets: data.tablets }), box: () => $('#lc'), lists: () => lists, shopOn: true, again }), { find, each } = cards;
  const key = () => q.value.trim().toLowerCase(), hit = (t) => t.toLowerCase().includes(key());
  const visible = () => {
    const v = data.links.filter(({ link: l, crowd: c }) => (show === 'all' || l.paused === (show === 'off')) && (!key() || hit(l.title) || c.names.some(hit))), day = (l) => l.day || new Date(l.created * 1000).toISOString().slice(0, 10);
    if (sort.value === 'name') v.sort((a, b) => byName(a.link.title, b.link.title)); else if (sort.value === 'day') v.sort((a, b) => day(b.link).localeCompare(day(a.link)) || b.link.created - a.link.created); else if (sort.value === 'new') v.sort((a, b) => b.link.created - a.link.created); return v;
  };
  const row = ({ link: l, crowd: c }) => {
    const who = key() && !hit(l.title) ? c.names.filter(hit).slice(0, 3) : [], on = open === l.id, info = [l.day ? dayText(l.day) : '', c.people ? `${c.people === 1 ? L('1 cliente', '1 customer') : L(`${c.people} clienti`, `${c.people} customers`)}${!c.done ? '' : c.people === 1 ? L(', ha finito', ', finished') : L(`, ${c.done} hanno finito`, `, ${c.done} finished`)}` : L('nessuna scelta ancora', 'no choices yet'), l.expires ? linkLeft(l) : ''].filter(Boolean).join(' · ');
    return `<section class="card lc-e${l.paused ? ' off2' : ''}${on ? ' on' : ''}" data-id="${l.id}"><header>${sort.value === 'mine' ? `<button type="button" class="lc-g" draggable="true" data-grip="${l.id}" title="${L('Trascina per spostarlo, oppure usa le frecce su e giù', 'Drag to move it, or use the up and down arrows')}" aria-label="${L('Sposta', 'Move')} ${esc(l.title)}"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01"/></svg></button>` : ''}
      <button type="button" class="lc-t" data-open="${l.id}" aria-expanded="${on}"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9 5l7 7-7 7"/></svg><span><h2>${esc(l.title)}</h2><span class="meta">${info}${who.length ? ` · <b>${who.map(esc).join(', ')}</b>` : ''}</span></span></button>${l.paused ? `<span class="pill">${L('disattivato', 'off')}</span>` : l.phones ? `<span class="pill blue">${L('anche dal telefono', 'also on phones')}</span>` : ''}
      ${!l.paused && l.choose ? `<button class="btn p" type="button" data-tab="${l.id}">${L('Manda al tablet…', 'Send to the tablet…')}</button>` : ''}<button class="btn" type="button" data-pa="${l.id}" title="${l.paused ? L('Torna disponibile per i tablet', 'It becomes available to the tablets again') : L('Lo mette da parte: non si apre sui tablet, ma non si perde niente', 'Puts it aside: it does not open on the tablets, but nothing is lost')}">${l.paused ? L('Riattiva', 'Turn on') : L('Disattiva', 'Turn off')}</button><button class="btn" type="button" data-ed="${l.id}">${L('Modifica…', 'Change…')}</button></header>${on ? `<div class="lc-d">${body()}</div>` : ''}</section>`;
  };
  /** L'evento aperto. */
  const body = () => {
    if (!det) return `<p class="meta">${L('Leggo le foto…', 'Reading the photos…')}</p>`; const x = det, l = x.link, disk = x.sources.length > 0;
    const src = x.sources.map((s) => `<li class="${s.error ? 'bad' : ''}"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3.5 6.5A1.5 1.5 0 0 1 5 5h4.2l2 2.3H19a1.5 1.5 0 0 1 1.5 1.5v8.7A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5z"/></svg><b>${s.each ? L('Una cartella per cliente', 'One folder per customer') : esc(s.name)}</b><code>${esc(s.at)}</code></li>`).join('');
    const had = new Set(x.visitors.flatMap((v) => v.folders || [])), wait = x.people.filter((p) => !had.has(p.name) && (!key() || hit(l.title) || hit(p.name))), all = cards.opened().includes('p' + l.id), vs = key() && !hit(l.title) ? x.visitors.filter((v) => [v.name, String(v.number || ''), ...(v.folders || [])].some(hit)) : x.visitors, groups = (x.groups || []).map((g) => `${esc(g.name || L('Senza gruppo', 'No group'))} ${g.n}`).join(' · ');
    const main2 = `${x.error ? `<p class="gb-warn bad">${esc(x.error[0].toUpperCase() + x.error.slice(1))}. ${L('Le scelte già fatte sono al sicuro sul server.', 'Choices already made are safe on the server.')}</p>` : ''}${disk ? `<ul class="lc-src">${src}</ul>` : ''}
      <p class="meta" data-bar="${l.id}">${x.total ? (x.people.length ? L(`${nPhotos(x.total)} uguali per tutti`, `${nPhotos(x.total)} shared by everyone`) : L(`${nPhotos(x.total)} pronte`, `${nPhotos(x.total)} ready`)) : disk ? '' : L('Ancora vuoto: aggiungi le foto.', 'Still empty: add the photos.')}${groups && x.total ? ` · ${groups}` : ''}</p>${cards.strip(l.id, '', x.files.slice(0, x.total), !disk)}
      <div class="row gb-ar">${x.total > 1 || x.people.length ? `<button class="btn" type="button" data-ar="${l.id}">${L('Ordina e dividi…', 'Sort and group…')}</button>` : ''}${disk ? `<button class="btn" type="button" data-src="${l.id}">${L('Cartelle dell’evento…', 'Folders of the event…')}</button>` : `<button class="btn" type="button" data-add="${l.id}">${L('Aggiungi foto…', 'Add photos…')}</button><button class="btn" type="button" data-addd="${l.id}" title="${L('Ogni sottocartella diventa un gruppo', 'Each subfolder becomes a group')}">${L('Aggiungi una cartella…', 'Add a folder…')}</button>`}<span class="grow"></span><button class="btn danger" type="button" data-dl="${l.id}">${L('Elimina', 'Delete')}</button></div>
      ${wait.length ? `<div class="lc-w"><b>${L('Non hanno ancora scelto', 'Have not chosen yet')} (${wait.length})</b><div>${wait.slice(0, all ? 5000 : 30).map((p) => `<button type="button" class="btn" data-pp="${esc(p.name)}" ${l.paused ? 'disabled' : ''} title="${L('Manda al tablet…', 'Send to the tablet…')}">${esc(p.name)} <span class="meta">${p.photos}</span></button>`).join('')}${wait.length > 30 && !all ? `<button type="button" class="btn" data-more="p${l.id}">+${wait.length - 30}</button>` : ''}</div></div>` : ''}
      ${vs.map((v) => cards.guest(x, v)).join('') || (wait.length || !l.choose ? '' : `<p class="meta">${key() && x.visitors.length ? '' : L('Nessuna scelta ancora: manda l’evento a un tablet dello studio.', 'No choices yet: send the event to a studio tablet.')}</p>`)}`;
    return l.phones && !disk && !l.paused ? `<div class="gb-l"><div class="gb-side">${at.side(l)}</div><div class="gb-main">${at.old(l)}${main2}</div></div>${at.pick()}` : main2;
  };
  function tablets() {
    const r = data, k = JSON.stringify([r.tablets, r.links.length > 0]); if (k === shownT) return; shownT = k;
    const title = (t) => { const n = t.now; return n ? `${esc(n.title)} · ${esc(n.name || L('Senza nome', 'No name'))} · ${n.done ? L('ha finito', 'finished') : n.quota ? L(`${n.picks} di ${n.quota}`, `${n.picks} of ${n.quota}`) : n.picks === 1 ? L('1 scelta', '1 chosen') : L(`${n.picks} scelte`, `${n.picks} chosen`)}${n.done || t.ready == null ? '' : t.ready >= 100 ? L(' · foto già sul tablet', ' · photos already on the tablet') : L(` · carica le foto, ${t.ready}%`, ` · loading the photos, ${t.ready}%`)}` : ''; };
    $('#lc-tb').innerHTML = `<section class="card gb-bo gb-out tb"><div><b>${L('Tablet dello studio', 'Studio tablets')}</b><p class="meta">${r.tablets.length ? L('Premi «Manda al tablet…» su un evento: si apre da solo.', 'Press “Send to the tablet…” on an event: it opens by itself.') : L('Dai al cliente un iPad o un tablet del negozio: sceglie le foto con calma e la scelta arriva qui.', 'Hand the customer one of the shop’s iPads or tablets: they choose their photos at ease and the choice arrives here.')}</p></div><button class="btn" type="button" data-ta>${L('Aggiungi un tablet…', 'Add a tablet…')}</button>
      ${r.tablets.length ? `<ul>${r.tablets.map((t) => `<li><i class="${t.online ? 'on' : ''}"></i><b>${esc(t.name)}</b><span class="meta">${title(t) || (t.online ? L('libero', 'free') : L('spento o lontano', 'off or away'))}</span>${t.job ? `<button class="btn" type="button" data-tf="${t.id}">${L('Libera', 'Release')}</button>` : ''}<button class="btn" type="button" data-tq="${t.id}">QR</button><button class="btn danger" type="button" data-td="${t.id}">${L('Togli', 'Remove')}</button></li>`).join('')}</ul>` : ''}</section>`;
    const on = (a, f) => $('#lc-tb').querySelectorAll(`[data-${a}]`).forEach((b) => (b.onclick = () => f(tabs().find((t) => t.id === b.dataset[a]))));
    on('ta', async () => { await addTablet(at.lan()).catch((e) => toast(e.message, true)); again(); }); on('tq', (t) => t && addTablet(at.lan(), t).then(again));
    on('tf', async (t) => { if (!t || !(await sure(L(`Chiudere il lavoro aperto su ${t.name}? La scelta fatta finora resta salvata.`, `Close the job open on ${t.name}? The choice made so far stays saved.`)))) return; await act(() => srv(`/tablets/${t.id}/job`, { method: 'DELETE' })); again(); });
    on('td', async (t) => { if (!t || !(await sure(L(`Togliere ${t.name}? Per usarlo di nuovo andrà ricollegato.`, `Remove ${t.name}? To use it again it must be connected again.`)))) return; await act(() => srv('/tablets/' + t.id, { method: 'DELETE' })); again(); });
  }
  const tabs = () => data.tablets || [], load = (id) => srv('/choice/' + id, { fresh: true });
  /** Manda un evento a un tablet: `v` riprende, `folder` è il cliente già scelto. */
  const tell = async (id, v, folder) => {
    if (!tabs().length) { if (!(await addTablet(at.lan()))) return; await draw(); } let x = det && det.link.id === id ? det : null; if (!x) { toast(L('Leggo le foto…', 'Reading the photos…')); x = await load(id); }
    if (!x.total && !x.people.length) return toast(x.error || L('In questo evento non ci sono ancora foto.', 'There are no photos in this event yet.'), true); if (await sendTablet(x, tabs(), v, lists, folder)) again();
  };
  /** Sposta un evento prima o dopo un altro, nell'ordine del negozio. */
  const move = async (id, to, after) => { const ids = data.links.map((x) => x.link.id).filter((x) => x !== id), i = ids.indexOf(to); if (id === to || i < 0) return; ids.splice(i + (after ? 1 : 0), 0, id); data.links.sort((a, b) => ids.indexOf(a.link.id) - ids.indexOf(b.link.id)); shown = ''; paint(); await act(() => srv('/choice/order', { method: 'PUT', json: { ids } })); };
  function paint() {
    const n = data.links.length, off = data.links.filter((x) => x.link.paused).length; $('#lc-bar').hidden = !n; const opts = `<option value="all">${L('Tutti', 'All')} (${n})</option><option value="on">${L('Attivi', 'On')} (${n - off})</option><option value="off">${L('Disattivati', 'Off')} (${off})</option>`, sh = $('#lc-show'); if (sh.innerHTML !== opts) sh.innerHTML = opts; sh.value = show;
    const v = visible(), k = JSON.stringify([v, det, open, key(), sort.value, at.key(), cards.opened(), tabs(), Math.floor(Date.now() / 60000)]); if (k === shown || moving) return; shown = k; const had = document.activeElement && document.activeElement.dataset ? document.activeElement.dataset.grip : '';
    $('#lc').innerHTML = v.map(row).join('') || (n ? `<div class="empty">${L('Nessun evento con questo nome.', 'No event with this name.')}</div>` : `<div class="gb-hello"><div><span>1</span><b>${L('Scegli la cartella', 'Choose the folder')}</b><p>${L('Sul NAS o su un disco: le foto si leggono da lì, senza copie. Quelle della chiesa uguali per tutti, quelle individuali solo al loro cliente.', 'On the NAS or on a disk: the photos are read from there, without copies. The church ones for everyone, the individual ones only for their customer.')}</p></div><div><span>2</span><b>${L('Dai il tablet al cliente', 'Hand the customer the tablet')}</b><p>${L('Guarda le foto con calma, segna quelle che vuole, i formati e le copie. Non può scaricare niente.', 'They look at the photos at ease and mark the ones they want, with formats and copies. They cannot download anything.')}</p></div><div><span>3</span><b>${L('Tu stampi', 'You print')}</b><p>${L('La scelta arriva qui e resta finché vuoi, anche per anni.', 'The choice arrives here and stays as long as you like, even for years.')}</p></div></div>`);
    if (had) { const g = $('#lc').querySelector(`[data-grip="${had}"]`); if (g) g.focus(); }
    cards.wire(); at.wire(each, find, again); if ($('#gb-base')) $('#gb-base').onchange = (e) => { at.choose(e.target.value); again(); };
    const ev = (id) => (data.links.find((x) => x.link.id === id) || {}).link;
    each('open', (id) => { open = open === id ? '' : id; det = null; paint(); if (open) again(); }); each('tab', (id) => tell(id).catch((e) => toast(e.message, true))); each('tv', (s) => { const [x, c] = find(s); if (c) tell(x.link.id, c).catch((e) => toast(e.message, true)); }); each('pp', (name) => tell(open, null, name).catch((e) => toast(e.message, true)));
    each('pa', async (id) => { const l = ev(id), t = tabs().filter((y) => y.job && y.job.link === id); if (!l || (!l.paused && t.length && !(await sure(L(`«${l.title}» è aperto su ${t.map((y) => y.name).join(', ')}: disattivandolo si chiude. La scelta fatta finora resta salvata.`, `“${l.title}” is open on ${t.map((y) => y.name).join(', ')}: turning it off closes it. The choice made so far stays saved.`))))) return; await act(() => srv(`/choice/${id}/pause`, { method: 'POST', json: { on: !l.paused } }), l.paused ? L('Riattivato', 'Turned on') : L('Disattivato: non si è perso niente', 'Turned off: nothing was lost')); again(); });
    each('ed', async (id) => { const l = ev(id); if (l && await newGuestLink('give', l)) again(); }); each('src', async (id) => { if (det && await eventSources(det)) again(); });
    each('dl', async (id) => { const l = ev(id); if (!l || !(await sure((l.sources || []).length ? L(`Eliminare «${l.title}» con tutte le scelte dei clienti? Le foto nelle tue cartelle non si toccano. Se vuoi solo metterlo da parte, usa «Disattiva».`, `Delete “${l.title}” with all the customers’ choices? The photos in your folders are not touched. If you only want to put it aside, use “Turn off”.`) : L(`Eliminare «${l.title}» con le foto copiate sul server e tutte le scelte dei clienti? Se vuoi solo metterlo da parte, usa «Disattiva».`, `Delete “${l.title}” with the photos copied to the server and all the customers’ choices? If you only want to put it aside, use “Turn off”.`)))) return; await act(() => srv('/guests/' + id, { method: 'DELETE' })); open = ''; det = null; again(); });
    each('add', (id) => { target = id; $('#gb-f').click(); }); each('addd', (id) => { target = id; $('#gb-d').click(); });
    each('delf', async (s) => { const i = s.indexOf(' '), f = s.slice(i + 1); if (!(await sure(L(`Togliere «${f}» dalle foto del cliente?`, `Remove “${f}” from the customer’s photos?`)))) return; await act(() => srv(`/guests/${s.slice(0, i)}/put/${enc(f)}`, { method: 'DELETE' })); again(); });
    each('ar', async () => {
      const x = det; let who = ''; if (x.people.length) { let b; if (await dialog(`<h3>${L('Ordina e dividi le foto', 'Sort and group the photos')}</h3><label class="field">${L('Quali foto?', 'Which photos?')} <select name="w">${x.total ? `<option value="">${L('quelle uguali per tutti', 'the ones shared by everyone')}</option>` : ''}${x.people.map((p) => `<option value="${esc(p.name)}">${esc(p.name)} (${p.photos})</option>`).join('')}</select></label><div class="actions"><button class="btn" value="">${L('Annulla', 'Cancel')}</button><button class="btn p" value="ok">${L('Continua', 'Continue')}</button></div>`, { onOpen: (d) => (b = d) }) !== 'ok') return; who = b.querySelector('select').value; }
      if (await arrangePhotos(x.link, who).catch((e) => toast(e.message, true))) again();
    });
    // L'ordine degli eventi: si trascina la maniglia, o le frecce.
    $('#lc').querySelectorAll('[data-grip]').forEach((g) => {
      const id = g.dataset.grip, card = g.closest('section'); g.ondragstart = (e) => { moving = id; e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/plain', id); e.dataTransfer.setDragImage(card, 20, 20); setTimeout(() => card.classList.add('gone')); }; g.ondragend = () => { moving = ''; $('#lc').querySelectorAll('.gone,.bef,.aft').forEach((x) => x.classList.remove('gone', 'bef', 'aft')); };
      g.onkeydown = (e) => { const d = { ArrowUp: -1, ArrowDown: 1 }[e.key]; if (!d) return; e.preventDefault(); const l = visible().map((x) => x.link.id), to = l[l.indexOf(id) + d]; if (to) move(id, to, d > 0); };
    });
  }
  const box = $('#lc'), spot = (e) => { const s = e.target.closest('.lc-e'); if (!moving || !s) return null; const r = s.getBoundingClientRect(); return { s, after: e.clientY > r.top + r.height / 2 }; };
  box.addEventListener('dragover', (e) => { const t = spot(e); if (!t) return; e.preventDefault(); box.querySelectorAll('.bef,.aft').forEach((x) => x.classList.remove('bef', 'aft')); t.s.classList.add(t.after ? 'aft' : 'bef'); });
  box.addEventListener('drop', (e) => { const t = spot(e); if (!t) return; e.preventDefault(); const id = moving; moving = ''; move(id, t.s.dataset.id, t.after); });
  async function draw() {
    const n = ++seq, r = await srv('/choice', { fresh: true }); if (!alive() || n !== seq) return; data = r; if (open && !r.links.some((x) => x.link.id === open)) open = '';
    if (!r.enabled) { $('#lc').innerHTML = `<div class="empty"><p>${L('La pagina per i telefoni e i tablet è spenta su questo server.', 'The page for phones and tablets is off on this server.')}</p>${S.local ? `<a class="btn p" href="#/server">${L('Apri le impostazioni del server', 'Open the server settings')}</a>` : L('Si accende sul PC server, in Impostazioni del server.', 'It is turned on at the server PC, in Server settings.')}</div>`; $('#lc-new').disabled = true; return; }
    at.set(r); await at.load(r.links.map((x) => x.link).filter((l) => l.phones)); if (!alive() || n !== seq) return; tablets(); if (open && !det) paint();
    if (open) { const id = open, x = await load(id); if (!alive() || n !== seq || id !== open) return; det = x; } else det = null; paint();
  }
  const bar = (id) => (t) => { const b = $(`[data-bar="${id}"]`); if (b && t) b.textContent = t; }, add = async (id, files) => { if (files.length) await giveFiles(id, files, bar(id)).catch((e) => toast(e.message, true)); if (alive()) again(); };
  $('#gb-f').onchange = async (e) => { const f = [...e.target.files]; e.target.value = ''; if (target) await add(target, f); };
  $('#gb-d').onchange = async (e) => { const f = [...e.target.files], id = target; e.target.value = ''; if (id && f.length) await addFolder(id, f, (up) => giveFiles(id, up, bar(id))).catch((x) => toast(x.message, true)); if (alive()) again(); };
  $('#gb-ls').onclick = async () => { await priceLists().catch((e) => toast(e.message, true)); await loadLists().catch(() => {}); }; $('#gb-rs').onclick = () => registerSetup().catch((e) => toast(e.message, true)); $('#lc-pl').onclick = () => placesDialog().catch((e) => toast(e.message, true)).then(again);
  $('#lc-new').onclick = async () => { const n = await newEvent().catch((e) => toast(e.message, true)); if (!n) return; q.value = ''; show = 'all'; open = n.link.id; det = null; await again(); if (n.copy) { target = n.link.id; $('#gb-f').click(); } };
  q.oninput = () => paint(); $('#lc-show').onchange = (e) => { show = e.target.value; paint(); }; sort.onchange = () => { localStorage.setItem('lanusb-lcsort', sort.value); paint(); };
  await draw(); let busy = false; every(4000, async () => { if (document.hidden || $('#dlg').open || busy || moving) return; busy = true; await draw().catch(() => {}); busy = false; });
}
