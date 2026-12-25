// LanUSB: scatto in studio. La fotocamera è collegata al server; ogni foto
// compare subito grande qui, si sceglie, si salva e si stampa.
'use strict';

/** Le foto che arrivano in una cartella di questo PC, nella stessa forma del server. */
function dirSource(dir) {
  const seen = new Map(), files = new Map(), urls = new Map(), gone = new Set(); let rev = 1, n = 0, stop = false, from = Date.now() - 2 * 3600e3;
  async function scan() {
    let grew = false;
    for await (const [name, h] of dir.entries()) {
      if (h.kind !== 'file' || files.has(name) || gone.has(name) || !(isRaw(name) || /\.(jpe?g|png|webp)$/i.test(name))) continue;
      const f = await h.getFile().catch(() => null); if (!f || !f.size) continue; if (f.lastModified < from) { gone.add(name); continue; }
      // Pronta quando non cresce più.
      if (seen.get(name) !== f.size) { seen.set(name, f.size); continue; } seen.delete(name); files.set(name, { n: 0, name, size: f.size, at: f.lastModified, file: f }); grew = true;
    }
    if (grew) { [...files.values()].filter((f) => !f.n).sort((a, b) => a.at - b.at).forEach((f) => (f.n = ++n)); rev++; }
    return grew;
  }
  const page = (error = null) => ({ on: !stop, ready: true, error, rev, shots: [...files.values()].sort((a, b) => a.n - b.n).map(({ file, th, ...x }) => x) });
  return {
    url: (name) => { if (!urls.has(name) && files.has(name)) urls.set(name, URL.createObjectURL(files.get(name).file)); return urls.get(name) || ''; },
    file: (name) => (files.has(name) ? files.get(name).file : null),
    // Miniature vere: cento foto da 24 milioni di punti non stanno in memoria.
    async thumb(name) { const f = files.get(name); if (!f) return ''; if (!f.th) { const b = await createImageBitmap(f.file, { resizeWidth: 260, resizeQuality: 'medium' }).catch(() => null); if (!b) return ''; const c = canvasOf(b.width, b.height); c.getContext('2d').drawImage(b, 0, 0); b.close(); f.th = URL.createObjectURL(await blobOf(c, 'image/jpeg', 0.8)); urls.set('~' + name, f.th); } return f.th; },
    async start(fresh) { stop = false; if (fresh) { for (const k of files.keys()) gone.add(k); files.clear(); from = Date.now(); rev++; } else { await scan(); await scan(); } return page(); },
    async next(r) { for (const end = Date.now() + 20000; rev === r && !stop && Date.now() < end;) { const t = performance.now(); await scan(); if (rev !== r) break; await new Promise((ok) => setTimeout(ok, Math.max(seen.size ? 60 : 300, 4 * (performance.now() - t)))); } return page(); },
    async drop(name) { files.delete(name); gone.add(name); rev++; }, stop() { stop = true; urls.forEach((u) => URL.revokeObjectURL(u)); urls.clear(); },
  };
}

async function pageTether(main, key, alive) {
  if (!(await ensureConnected())) return needServer(main);
  S.devices = await srv('/devices').then((r) => r.devices || r); if (!alive()) return;
  const cams = S.devices.filter((x) => x.online && isShared(x) && servicesOf(x).includes('camera')), here = key === 'cartella', d = here ? { key: 'cartella', name: pageTether.dir ? pageTether.dir.name : '' } : cams.find((x) => x.key === key);
  if (!d || (here && !pageTether.dir)) {
    main.innerHTML = `<div class="head"><div><h1>${L('Scatto in studio', 'Studio shooting')}</h1><p class="sub">${L('Ogni foto scattata compare subito grande sullo schermo: si sceglie, si salva e si stampa.', 'Every photo you take shows up large on the screen at once: choose, save and print.')}</p></div></div><div class="tt-from">${cams.map((c) => `<a class="card" href="#/scatto/${enc(c.key)}"><b>📸 ${esc(c.name)}</b><span class="meta">${L(`Collegata a ${esc(S.current.name)}`, `Plugged into ${esc(S.current.name)}`)}</span></a>`).join('')}
      <button class="card" type="button" id="tt-dir" ${window.showDirectoryPicker ? '' : 'disabled'}><b>📁 ${L('Una cartella di questo PC…', 'A folder on this PC…')}</b><span class="meta">${L('Quella in cui salva il programma della fotocamera (NX Tether, EOS Utility, Imaging Edge) o l’invio Wi‑Fi. Le foto nuove compaiono da sole.', 'The one where the camera program saves (NX Tether, EOS Utility, Imaging Edge) or the Wi‑Fi transfer. New photos show up by themselves.')}</span></button></div>${cams.length ? '' : `<p class="meta">${L('Per usare una fotocamera collegata al server deve essere condivisa in AutoShare e sul server serve gphoto2 (Linux o Mac).', 'To use a camera plugged into the server it must be shared with AutoShare and the server needs gphoto2 (Linux or Mac).')}</p>`}`;
    $('#tt-dir').onclick = async () => { try { pageTether.dir = await showDirectoryPicker({ id: 'lanusb-studio' }); } catch (e) { return; } if (here) route(); else location.hash = '#/scatto/cartella'; };
    return;
  }
  const base = `/devices/${enc(d.key)}/camera`, q = `client=${enc(S.me.name)}`, local = here ? dirSource(pageTether.dir) : null, url = local ? (n) => local.url(n) : (n, t) => `/api/p/s${base}/studio/${enc(n)}?${q}${t === undefined ? '' : `&thumb=${t}`}`;
  const o = { follow: true, clip: false, grid: false, ...jsonOf('lanusb-studio-view', {}) }, keep = () => localStorage.setItem('lanusb-studio-view', JSON.stringify(o));
  const stars = new Set();
  let shots = [], cur = null, only = false, dirH = null, busy = false, first = true, page = {}; const saved = new Set();
  const ic = (p) => `<svg viewBox="0 0 24 24" aria-hidden="true">${p}</svg>`;
  main.innerHTML = `<div class="tt" id="tt">
    <div class="tt-top"><a class="btn icon" href="#/dispositivi" aria-label="${L('Torna ai dispositivi', 'Back to the devices')}">${ic('<path d="M15 5l-7 7 7 7"/>')}</a><b>${esc(d.name)}</b><span class="tt-st" id="tt-st" role="status"></span><span class="grow"></span>
      <button class="btn p" type="button" id="tt-shot">${L('Scatta', 'Shoot')} <kbd>${L('Spazio', 'Space')}</kbd></button><button class="btn" type="button" id="tt-set" aria-expanded="false">${L('Impostazioni', 'Settings')}</button><button class="btn" type="button" id="tt-full">${L('Schermo intero', 'Full screen')}</button></div>
    <div class="cam-set" id="tt-cam" hidden></div>
    <div class="tt-main"><div class="tt-stage" id="tt-stage"><div class="tt-pic" id="tt-pic" hidden><img id="tt-img" alt=""><canvas id="tt-clip" hidden></canvas><div class="tt-grid" id="tt-grid" hidden></div></div><div class="tt-wait" id="tt-wait"><span class="tt-ring"></span><b>${L('Scatta: la foto compare qui', 'Take a photo: it shows up here')}</b><span>${L('Con il pulsante della macchina, da qui o con la barra spaziatrice', 'With the button on the camera, from here or with the space bar')}</span></div></div>
      <aside class="tt-side"><canvas id="tt-hist" width="240" height="90" role="img" aria-label="${L('Istogramma', 'Histogram')}"></canvas><div class="tt-info" id="tt-info"></div>
        <label class="check"><input type="checkbox" data-o="follow" ${o.follow ? 'checked' : ''}> ${L('Mostra sempre l’ultima', 'Always show the latest')}</label>
        <label class="check"><input type="checkbox" data-o="clip" ${o.clip ? 'checked' : ''}> ${L('Segna le zone bruciate e nere', 'Mark blown and black areas')}</label>
        <label class="check"><input type="checkbox" data-o="grid" ${o.grid ? 'checked' : ''}> ${L('Griglia dei terzi', 'Rule-of-thirds grid')}</label><hr>
        <button class="btn" type="button" id="tt-star">☆ ${L('Scelta', 'Pick')} <kbd>S</kbd></button><button class="btn p" type="button" id="tt-print">${L('Stampa…', 'Print…')}</button><button class="btn" type="button" id="tt-give" hidden title="${L('Un QR: il cliente le guarda, le sceglie o le scarica dal suo telefono', 'A QR: the customer looks at them, picks or downloads them on their phone')}">${L('A un cliente…', 'To a customer…')}</button><button class="btn" type="button" id="tt-save">${L('Salva su questo PC', 'Save to this PC')}</button>${window.showDirectoryPicker ? `<button class="btn" type="button" id="tt-auto" aria-pressed="false">${L('Salva tutte in una cartella…', 'Save all to a folder…')}</button>` : ''}<button class="btn danger" type="button" id="tt-del">${L('Togli dall’elenco', 'Remove from the list')}</button></aside></div>
    <div class="tt-bot"><div class="seg" role="radiogroup" aria-label="${L('Quali foto', 'Which photos')}"><button type="button" role="radio" data-only="" class="on" aria-checked="true">${L('Tutte', 'All')} <i id="tt-n"></i></button><button type="button" role="radio" data-only="1" aria-checked="false">★ <i id="tt-ns"></i></button></div><div class="tt-film" id="tt-film" role="listbox" aria-label="${L('Foto della sessione', 'Photos of the session')}"></div><button class="btn" type="button" id="tt-new" title="${L('Ricomincia con un elenco vuoto; le foto restano sulla scheda della macchina', 'Start over with an empty list; the photos stay on the camera card')}">${L('Nuova sessione', 'New session')}</button></div></div>`;
  const box = $('#tt'), st = $('#tt-st'), img = $('#tt-img'), pic = $('#tt-pic'), stem = (n) => n.replace(/\.[^.]+$/, '').toLowerCase();
  const say = (t, c = '') => { if (box.isConnected) { st.textContent = t; st.className = 'tt-st ' + c; } };
  // Negativo e JPEG dello stesso scatto: una foto sola.
  const group = (l) => { const m = new Map(); for (const s of l) { const k = stem(s.name), g = m.get(k); if (!g) m.set(k, { k, n: s.n, at: s.at, files: [s] }); else g.files.push(s); } for (const g of m.values()) g.show = (g.files.find((f) => /\.jpe?g$/i.test(f.name)) || g.files[0]).name; return [...m.values()]; };
  const view = () => (only ? shots.filter((s) => stars.has(s.k)) : shots), full = (g) => (isRaw(g.show) ? url(g.show, 2) : url(g.show));
  const api = local || { start: (fresh) => srv(`${base}/studio?${q}${fresh ? '&fresh=1' : ''}`, { method: 'POST' }), next: (rev) => srv(`${base}/studio?${q}&rev=${rev}&wait=20`, { fresh: true }), drop: (n) => act(() => srv(`${base}/studio/${enc(n)}?${q}`, { method: 'DELETE' })) };
  function strip() {
    const f = $('#tt-film'), list = view(), have = new Map([...f.children].map((b) => [b.dataset.k, b])); let prev = null;
    for (const g of list) { let b = have.get(g.k); if (!b) { b = document.createElement('button'); b.type = 'button'; b.dataset.k = g.k; b.setAttribute('role', 'option'); b.innerHTML = '<img><i>★</i>'; b.onclick = () => { if (g !== shots[shots.length - 1] && o.follow) { o.follow = false; box.querySelector('[data-o=follow]').checked = false; } show(g); }; } have.delete(g.k); if (b.dataset.f !== g.show) { b.dataset.f = g.show; const t = b.firstChild; t.alt = g.show; if (local) local.thumb(g.show).then((u) => (t.src = u)); else t.src = url(g.show, isRaw(g.show) ? 1 : 0); } const next = prev ? prev.nextSibling : f.firstChild; if (next !== b) f.insertBefore(b, next); prev = b; b.classList.toggle('star', stars.has(g.k)); b.classList.toggle('on', cur && cur.k === g.k); b.setAttribute('aria-selected', !!(cur && cur.k === g.k)); }
    have.forEach((b) => b.remove()); $('#tt-n').textContent = shots.length || ''; $('#tt-ns').textContent = shots.filter((s) => stars.has(s.k)).length || '';
  }
  function info() {
    const has = !!cur; ['#tt-star', '#tt-print', '#tt-give', '#tt-save', '#tt-del'].forEach((i) => ($(i).disabled = !has)); const n = shots.filter((s) => stars.has(s.k)).length;
    $('#tt-star').firstChild.textContent = `${has && stars.has(cur.k) ? '★' : '☆'} ${L('Scelta', 'Pick')} `; $('#tt-print').textContent = n ? L(`Stampa le ${n} scelte…`, `Print the ${n} picks…`) : L('Stampa…', 'Print…'); $('#tt-save').textContent = n ? L(`Salva le ${n} scelte`, `Save the ${n} picks`) : L('Salva su questo PC', 'Save to this PC');
    $('#tt-info').innerHTML = has ? `<b>${esc(cur.show)}</b><span class="meta">${cur.files.length > 1 ? cur.files.map((f) => esc(extOf(f.name).toUpperCase())).join(' + ') + ' · ' : ''}${size(cur.files.reduce((a, f) => a + f.size, 0))} · ${new Date(cur.at).toLocaleTimeString(IT ? 'it-IT' : 'en-GB')}${img.naturalWidth > 700 ? ` · ${img.naturalWidth} × ${img.naturalHeight}` : ''}</span>` : '';
  }
  let turn = 0;
  async function show(g) {
    if (!box.isConnected) return;
    const me = ++turn; cur = g || null; zoom(null); strip(); info(); $('#tt-wait').hidden = !!cur; pic.hidden = !cur; if (!cur) { hist(null); return; }
    const on = $('#tt-film .on'); if (on) on.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    // Prima la miniatura che è già nel file, poi la foto vera: niente attese.
    const load = (u) => new Promise((ok) => { const i = new Image(); i.onload = () => (i.decode ? i.decode().catch(() => {}) : Promise.resolve()).then(() => ok(i)); i.onerror = () => ok(null); i.src = u; });
    let done = false; if (!local) load(url(g.show, 0)).then((i) => { if (i && !done && me === turn) { img.src = i.src; img.classList.add('soft'); fit(); } });
    const i = await load(full(g)); done = true; if (me !== turn || !box.isConnected) return;
    if (!i) { say(local ? L('Dai negativi di una cartella non c’è anteprima: fai salvare anche il JPEG', 'No preview for raw files from a folder: have the JPEG saved too') : L('Questa foto non si può mostrare qui: salvala o stampala.', 'This photo cannot be shown here: save or print it.'), 'warn'); return; }
    img.src = i.src; img.classList.remove('soft'); await img.decode().catch(() => {}); if (me !== turn) return; fit(i); hist(i); info();
    const l = view(), at = l.indexOf(g), near = l[at + 1] || l[at - 1]; if (near && !o.follow) new Image().src = full(near);
  }
  function fit(i = img) { const s = $('#tt-stage'); if (!s || !i.naturalWidth) return; const k = Math.min(s.clientWidth / i.naturalWidth, s.clientHeight / i.naturalHeight); pic.style.width = `${Math.round(i.naturalWidth * k)}px`; pic.style.height = `${Math.round(i.naturalHeight * k)}px`; }
  function hist(i) {
    const c = $('#tt-hist'), g = c.getContext('2d'), k = devicePixelRatio || 1; c.width = c.clientWidth * k; c.height = c.clientHeight * k; g.clearRect(0, 0, c.width, c.height); const cl = $('#tt-clip'); cl.hidden = !o.clip || !i; $('#tt-grid').hidden = !o.grid; if (!i) return;
    const w = 480, h = Math.max(1, Math.round(w * i.naturalHeight / i.naturalWidth)), t = canvasOf(w, h), x = t.getContext('2d', { willReadFrequently: true }); x.drawImage(i, 0, 0, w, h); const px = x.getImageData(0, 0, w, h), a = px.data, H = [new Float32Array(256), new Float32Array(256), new Float32Array(256)]; let hot = 0, black = 0;
    for (let p = 0; p < a.length; p += 4) { const r = a[p], v = a[p + 1], b = a[p + 2]; H[0][r]++; H[1][v]++; H[2][b]++; const hi = r > 252 && v > 252 && b > 252, lo = r < 3 && v < 3 && b < 3; if (hi) { hot++; a[p] = 255; a[p + 1] = 40; a[p + 2] = 40; } else if (lo) { black++; a[p] = 40; a[p + 1] = 110; a[p + 2] = 255; } a[p + 3] = hi || lo ? 210 : 0; }
    if (o.clip) { cl.width = w; cl.height = h; cl.getContext('2d').putImageData(px, 0, 0); }
    const top = Math.max(...H.map((z) => [...z.slice(4, 252)].sort((m, n) => n - m)[6] || 1)); g.globalCompositeOperation = matchMedia('(prefers-color-scheme: dark)').matches ? 'screen' : 'multiply'; ['#e5484d', '#30a46c', '#3b82f6'].forEach((col, n) => { g.fillStyle = col + 'aa'; g.beginPath(); g.moveTo(0, c.height); for (let z = 0; z < 256; z++) g.lineTo(z / 255 * c.width, c.height - Math.min(1, H[n][z] / top) * c.height * 0.95); g.lineTo(c.width, c.height); g.fill(); }); g.globalCompositeOperation = 'source-over';
    const pc = (v) => (v / (w * h) * 100).toFixed(v / (w * h) < 0.1 ? 1 : 0).replace('.', IT ? ',' : '.'), warn = hot / (w * h) > 0.02; c.title = L(`Bruciate ${pc(hot)}% · nere ${pc(black)}%`, `Blown ${pc(hot)}% · black ${pc(black)}%`); c.classList.toggle('hot', warn);
  }
  // Clic: ingrandimento al 100% in quel punto; trascinando ci si sposta.
  let z = null; const zoom = (p) => { z = p; pic.classList.toggle('zoom', !!p); pic.style.transform = p ? `translate(${p.x}px, ${p.y}px) scale(${p.k})` : ''; };
  pic.onpointerdown = (e) => { e.preventDefault(); pic.setPointerCapture(e.pointerId); const sx = e.clientX, sy = e.clientY, from = z && { ...z }; let moved = false; pic.onpointermove = (m) => { if (!from) return; const dx = m.clientX - sx, dy = m.clientY - sy; if (Math.hypot(dx, dy) > 4) moved = true; if (moved) zoom({ ...from, x: from.x + dx, y: from.y + dy }); }; pic.onpointerup = () => { pic.onpointermove = pic.onpointerup = null; if (moved) return; if (from) return zoom(null); const r = pic.getBoundingClientRect(), k = Math.max(1.5, img.naturalWidth / r.width / (devicePixelRatio || 1)), cx = e.clientX - r.left - r.width / 2, cy = e.clientY - r.top - r.height / 2; zoom({ k, x: -cx * (k - 1), y: -cy * (k - 1) }); }; };
  // Le scelte stanno sul server: le vedono (e le fanno) anche gli altri PC e il tablet del cliente.
  const star = () => { if (!cur) return; const on = !stars.has(cur.k); on ? stars.add(cur.k) : stars.delete(cur.k); strip(); info(); if (!local) act(() => srv(`${base}/studio/${enc(cur.show)}?${q}`, { method: 'PUT', json: on })); };
  const move = (n) => { const l = view(), i = l.findIndex((s) => cur && s.k === cur.k), t = l[Math.max(0, Math.min(l.length - 1, i + n))]; if (t && t !== cur) { if (n < 0 && o.follow) { o.follow = false; box.querySelector('[data-o=follow]').checked = false; } show(t); } };
  const shoot = async () => { if (busy || local) return; busy = true; $('#tt-shot').disabled = true; say(L('Scatto…', 'Shooting…'), 'on'); const r = await fetch(`/api/p/s${base}/capture?${q}`, { method: 'POST' }).catch((e) => ({ ok: false, json: async () => ({ error: e.message }) })); busy = false; if (!box.isConnected) return; $('#tt-shot').disabled = false; if (!r.ok) { const j = await r.json().catch(() => null); toast((j && j.error) || L('Scatto non riuscito', 'Shot failed'), true); } };
  const picks = () => { const s = shots.filter((x) => stars.has(x.k)); return s.length ? s : cur ? [cur] : []; };
  async function toDir(list) { for (const g of list) for (const f of g.files) { if (saved.has(f.name)) continue; const r = await fetch(url(f.name)); if (!r.ok) continue; const h = await dirH.getFileHandle(fixName(f.name), { create: true }), w = await h.createWritable(); await r.body.pipeTo(w); saved.add(f.name); } const b = $('#tt-auto'); if (b) b.textContent = L(`Salvo tutte in «${dirH.name}» · ${saved.size}`, `Saving all to “${dirH.name}” · ${saved.size}`); }
  let chain = Promise.resolve(); const autoSave = () => { if (dirH) chain = chain.then(() => toDir(shots)).catch((e) => { dirH = null; const b = $('#tt-auto'); if (b) { b.setAttribute('aria-pressed', 'false'); b.classList.remove('on'); b.textContent = L('Salva tutte in una cartella…', 'Save all to a folder…'); } toast(e.message, true); }); };
  $('#tt-shot').onclick = shoot; $('#tt-star').onclick = star; $('#tt-full').onclick = () => (document.fullscreenElement ? document.exitFullscreen() : box.requestFullscreen()).catch(() => {});
  $('#tt-print').onclick = async () => { if (document.fullscreenElement) await document.exitFullscreen().catch(() => {}); await printFromDisk(picks().map((g) => ({ name: g.show, file: local && local.file(g.show) })), { url: (n) => url(n), thumb: (f) => url(f.name, 2), bar: (t) => say(t, 'on') }); state(); };
  features().then((l) => { if (l.includes('guests') && box.isConnected) $('#tt-give').hidden = false; });
  $('#tt-give').onclick = async () => { const p = picks(), l = stars.size ? p : shots; await act(() => giveFromDisk(l.map((g) => ({ name: g.show, file: local && local.file(g.show) })), { url: (n) => url(n), thumb: (f) => url(f.name, 2), bar: (t) => (t ? say(t, 'on') : state()) })); };
  $('#tt-save').onclick = async () => { for (const g of picks()) for (const f of g.files) { downloadUrl(url(f.name), fixName(f.name)); await new Promise((r) => setTimeout(r, 250)); } };
  if ($('#tt-auto')) $('#tt-auto').onclick = async () => { const b = $('#tt-auto'); if (dirH) { dirH = null; b.textContent = L('Salva tutte in una cartella…', 'Save all to a folder…'); } else { try { dirH = await showDirectoryPicker({ mode: 'readwrite' }); } catch (e) { return; } saved.clear(); autoSave(); } b.classList.toggle('on', !!dirH); b.setAttribute('aria-pressed', !!dirH); };
  $('#tt-del').onclick = async () => { const g = cur; if (!g || !local && !(await sure(L(`Togliere ${g.show} da questo elenco? Se la macchina l’ha salvata sulla scheda, lì resta.`, `Remove ${g.show} from this list? If the camera saved it on its card, it stays there.`)))) return; const l = view(), i = l.indexOf(g); for (const f of g.files) await api.drop(f.name); stars.delete(g.k); shots = shots.filter((x) => x !== g); show(l[i + 1] || l[i - 1] || null); };
  $('#tt-new').onclick = async () => { if (shots.length && !(await sure(local ? L('Cominciare con un elenco vuoto? Le foto restano nella cartella.', 'Start with an empty list? The photos stay in the folder.') : L(`Cominciare una sessione nuova? Le ${shots.length} foto spariscono da qui e dal server; quelle salvate sulla scheda della macchina restano.`, `Start a new session? The ${shots.length} photos disappear from here and from the server; those saved on the camera card stay.`)))) return; say(L('Un momento…', 'One moment…')); run++; if (!local) { await srv(`${base}/studio?${q}`, { method: 'DELETE' }).catch(() => {}); for (let i = 0; i < 25; i++) { const p = await srv(`${base}/studio?${q}`, { fresh: true }).catch(() => ({})); if (!p.on) break; await new Promise((r) => setTimeout(r, 200)); } } if (!box.isConnected) return; stars.clear(); saved.clear(); shots = []; show(null); follow(true); };
  $('#tt-set').onclick = async () => {
    const c = $('#tt-cam'), b = $('#tt-set'); if (!c.hidden) { c.hidden = true; b.setAttribute('aria-expanded', 'false'); requestAnimationFrame(() => fit()); return; }
    const draw = (l) => { c.innerHTML = l.length ? l.map((s) => `<label>${esc(camLabel(s))}${s.readonly || !s.choices.length ? `<span class="meta">${esc(camValue(s.value))}</span>` : `<select data-name="${esc(s.name)}">${s.choices.map((v) => `<option value="${esc(v)}" ${v === s.value ? 'selected' : ''}>${esc(camValue(v))}</option>`).join('')}</select>`}</label>`).join('') : `<p class="meta">${L('Questa fotocamera non offre impostazioni di scatto da computer.', 'This camera offers no shooting settings from the computer.')}</p>`; c.querySelectorAll('select').forEach((s) => (s.onchange = async () => { c.querySelectorAll('select').forEach((x) => (x.disabled = true)); const v = await act(() => srv(`${base}/settings?${q}`, { method: 'PUT', json: { [s.dataset.name]: s.value } })); draw(v || l); })); };
    b.setAttribute('aria-expanded', 'true'); c.hidden = false; c.innerHTML = `<p class="busy">${L('Lettura delle impostazioni…', 'Reading the settings…')}</p>`; const v = await act(() => srv(`${base}/settings?${q}`, { fresh: true })); if (v) draw(v); else { c.hidden = true; b.setAttribute('aria-expanded', 'false'); } fit();
  };
  box.querySelectorAll('[data-o]').forEach((c) => (c.onchange = () => { o[c.dataset.o] = c.checked; keep(); if (c.dataset.o === 'follow') { if (c.checked && shots.length) show(shots[shots.length - 1]); } else hist(img.naturalWidth && cur ? img : null); }));
  box.querySelectorAll('[data-only]').forEach((b) => (b.onclick = () => { only = !!b.dataset.only; box.querySelectorAll('[data-only]').forEach((x) => { x.classList.toggle('on', x === b); x.setAttribute('aria-checked', x === b); }); strip(); if (only && cur && !stars.has(cur.k)) show(view()[0] || cur); }));
  const keys = (e) => { if (!box.isConnected) { removeEventListener('keydown', keys); removeEventListener('resize', fitR); return; } if (e.ctrlKey || e.altKey || e.metaKey || document.querySelector('dialog[open]') || /^(INPUT|SELECT|TEXTAREA)$/.test(e.target.tagName) && e.target.type !== 'checkbox') return; const k = e.key.toLowerCase(), f = { ' ': shoot, s: star, arrowleft: () => move(-1), arrowright: () => move(1), f: () => $('#tt-full').click(), z: () => { if (z) zoom(null); else { const r = pic.getBoundingClientRect(); zoom({ k: Math.max(1.5, img.naturalWidth / r.width / (devicePixelRatio || 1)), x: 0, y: 0 }); } } }[k]; if (f && !e.repeat || f && k.startsWith('arrow')) { e.preventDefault(); f(); } };
  const fitR = () => fit(); addEventListener('keydown', keys); addEventListener('resize', fitR); box.addEventListener('fullscreenchange', () => setTimeout(fitR, 60));
  function state() { if (busy) return; if (page.error) say(page.error, 'bad'); else if (page.on && page.ready) say(local ? L('In ascolto', 'Watching') : L('Pronta', 'Ready'), 'ok'); else if (page.on) say(L('Collegamento alla fotocamera…', 'Connecting to the camera…'), 'on'); else say(L('Ferma', 'Stopped'), ''); }
  let run = 0;
  async function follow(fresh) {
    const me = ++run; try { page = await api.start(fresh); } catch (e) { say(e.message, 'bad'); $('#tt-shot').disabled = true; return; }
    for (let bad = 0; me === run && box.isConnected && alive();) {
      const list = group(page.shots || []), fresh1 = list.length && (!shots.length || list[list.length - 1].k !== shots[shots.length - 1].k), was = cur && list.find((s) => s.k === cur.k); const grew = JSON.stringify(list) !== JSON.stringify(shots); shots = list; if (!local) { stars.clear(); (page.shots || []).forEach((x) => { if (x.star) stars.add(stem(x.name)); }); } state();
      if (grew) { if (fresh1 && (o.follow || first || !cur)) show(list[list.length - 1]); else { const other = was && was.show !== cur.show; if (was) cur = was; if (other) show(cur); else { strip(); info(); } } autoSave(); } first = false;
      if (!page.on) { $('#tt-shot').disabled = false; return; }
      try { page = await api.next(page.rev); bad = 0; } catch (e) { if (++bad > 5) { say(e.message, 'bad'); return; } await new Promise((r) => setTimeout(r, 1000)); }
    }
    // La fotocamera la lascia il server da solo, quando nessuno guarda più.
    if (local && me === run) local.stop();
  }
  // Con una cartella si scatta dal programma della fotocamera, e le foto sono già qui.
  if (local) { ['#tt-shot', '#tt-set', '#tt-save', '#tt-auto'].forEach((i) => { const b = $(i); if (b) b.hidden = true; }); $('#tt-wait b').textContent = L('In attesa di foto nuove', 'Waiting for new photos'); $('#tt-wait span:last-child').textContent = L(`Appena una foto arriva in «${d.name}» compare qui`, `As soon as a photo lands in “${d.name}” it shows up here`); }
  info(); state(); follow(false);
}
