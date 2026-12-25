// Ordine e gruppi delle foto di un lavoro: si trascinano, si ordinano per
// nome o ora di scatto, si dividono dove c'è una pausa o cartella per cartella.

/** Elenco e gruppi del server → [{ name, files: [nome] }]. */
function sectionsOf(files, groups) {
  const names = files.map((f) => f.name); if (!groups.length) return [{ name: '', files: names }];
  let at = 0; return groups.map((g) => ({ name: g.name, files: names.slice(at, (at += g.n)) }));
}
const saveLayout = (id, sections, who) => srv(`/guests/${id}/layout${who ? `?folder=${enc(who)}` : ''}`, { method: 'PUT', json: { sections } });
const byName = (a, b) => a.localeCompare(b, undefined, { numeric: true, sensitivity: 'base' });
const shotAt = (t) => new Date(t).toLocaleTimeString(LOC, { hour: '2-digit', minute: '2-digit' });

/** Stesso nome e stesso peso non bastano (due RAW possono pesare uguale): si confronta l'inizio, dove c'è l'ora di scatto. */
async function samePhoto(link, name, file) {
  const n = 128 << 10, r = await fetch(gbUrl(link, name), { headers: { range: `bytes=0-${n - 1}` }, credentials: 'same-origin' }); if (!r.ok) return false;
  const [a, b] = await Promise.all([r.arrayBuffer(), file.slice(0, n).arrayBuffer()]), x = new Uint8Array(a), y = new Uint8Array(b); return x.length >= y.length && y.every((v, i) => v === x[i]);
}
/** Una cartella intera: le sottocartelle diventano gruppi. */
async function addFolder(link, picked, put) {
  const files = picked.filter((f) => isPhoto(f.name) && !f.name.startsWith('.')).map((f) => ({ f, path: (f.webkitRelativePath || f.name).split('/') }));
  if (!files.length) throw new Error(L('In questa cartella non ci sono foto.', 'There are no photos in this folder.'));
  const deep = files.some((x) => x.path.length > 2); files.sort((a, b) => byName(a.path.join('/'), b.path.join('/')));
  const now = await srv(`/guests/${link}/layout`, { fresh: true }), secs = sectionsOf(now.files, now.groups), where = new Map(secs.flatMap((s) => s.files.map((n) => [n, s.name]))), up = [], sizes = new Map(now.files.map((f) => [f.name, f.size]));
  for (const x of files) {
    const g = (x.path.length > 2 ? x.path.slice(1, -1).join(' · ') : deep || x.path.length < 2 ? '' : x.path[0]).slice(0, 40).trim(); let n = x.f.name;
    // Lo stesso numero in due cartelle: la seconda prende il nome del gruppo.
    // Se invece la foto c'è già non si ricopia: al massimo cambia gruppo.
    const dot = n.lastIndexOf('.'), base = `${g ? g + ' ' : ''}${n.slice(0, dot)}`.replace(/[\\/:*?"<>|]/g, '_'); let same = false;
    for (let k = 1; where.has(n) && !(same = sizes.get(n) === x.f.size && await samePhoto(link, n, x.f)); k++) n = `${base}${k > 1 ? ` ${k}` : ''}${x.f.name.slice(dot)}`;
    if (same && where.get(n) !== g) { const from = secs.find((y) => y.name === where.get(n)); from.files = from.files.filter((y) => y !== n); where.delete(n); }
    if (!where.has(n)) { let s = secs.find((y) => y.name === g); if (!s) secs.push((s = { name: g, files: [] })); s.files.push(n); where.set(n, g); }
    if (!same) up.push({ name: n, get: async () => x.f });
  }
  // Prima le foto, poi l'ordine: il server tiene solo quelle che ci sono.
  await put(up); await saveLayout(link, secs);
}

/** La finestra «Ordina e dividi»; torna true se ha salvato. */
async function arrangePhotos(link, who) {
  const got = await srv(`/guests/${link.id}/layout${who ? `?folder=${enc(who)}` : ''}`, { fresh: true }); if (got.error) throw new Error(got.error);
  const info = new Map(got.files.map((f) => [f.name, f])), time = (n) => { const t = (info.get(n) || {}).taken; return t ? Date.parse(t) : NaN; }, timed = got.files.filter((f) => f.taken).length;
  let secs = sectionsOf(got.files, got.groups), sel = new Set(), last = '', drag = null, past = []; const all = () => secs.flatMap((s) => s.files);
  const pic = (n) => `<button type="button" class="ar-p${sel.has(n) ? ' on' : ''}" draggable="true" data-n="${esc(n)}" aria-pressed="${sel.has(n)}" title="${esc(n)}${info.get(n).taken ? ` · ${shotAt(info.get(n).taken)}` : ''}">${thumbable(n) ? `<img loading="lazy" decoding="async" draggable="false" alt="" src="${gbUrl(link.id, n, '', `&thumb=1&v=${info.get(n).size}`)}">` : ''}<span>${esc(n.split('/').pop())}</span></button>`;
  const ok = await dialog(`<h3>${L('Ordina e dividi le foto', 'Sort and group the photos')}</h3><p class="meta">${L('Trascina le foto dove vuoi. Clicca per selezionarne più di una, con Maiusc per prenderle in fila. Tablet, telefono e riepilogo seguono quest’ordine.', 'Drag the photos where you want them. Click to select more than one, with Shift for a whole run. Tablet, phone and summary follow this order.')}</p>
    <div class="ar-b"><button class="btn" type="button" data-s="name">${L('Per nome', 'By name')}</button><button class="btn" type="button" data-s="time" ${timed ? '' : `disabled title="${L('Queste foto non hanno l’ora di scatto', 'These photos have no shooting time')}"`}>${L('Per ora di scatto', 'By shooting time')}</button><button class="btn" type="button" data-s="back">${L('Al contrario', 'Reverse')}</button><select data-gap ${timed ? '' : 'disabled'} aria-label="${L('Dividi dove c’è una pausa', 'Split at pauses')}"><option value="">${L('Dividi dove c’è una pausa di…', 'Split where there is a pause of…')}</option>${[5, 15, 30, 60].map((m) => `<option value="${m}">${L(`${m} minuti`, `${m} minutes`)}</option>`).join('')}</select><button class="btn" type="button" data-new>${L('Nuovo gruppo', 'New group')}</button><button class="btn" type="button" data-undo disabled>${L('Annulla l’ultima', 'Undo last')}</button></div>
    <div class="ar-s none"><b></b><select data-to aria-label="${L('Sposta nel gruppo', 'Move to group')}"></select><button class="btn" type="button" data-mv="-1" aria-label="${L('Sposta prima', 'Move earlier')}" title="${L('Sposta prima', 'Move earlier')}">←</button><button class="btn" type="button" data-mv="1" aria-label="${L('Sposta dopo', 'Move later')}" title="${L('Sposta dopo', 'Move later')}">→</button><button class="btn" type="button" data-none>${L('Togli la selezione', 'Clear selection')}</button></div>
    <div class="ar"></div><div class="actions"><button class="btn" value="">${L('Annulla', 'Cancel')}</button><button class="btn p" value="ok">${L('Salva', 'Save')}</button></div>`, { cls: 'dlg-ar', onOpen: (d) => {
    const box = d.querySelector('.ar'), bar = d.querySelector('.ar-s'), title = (s) => s.name || L('Senza gruppo', 'No group');
    const keep = () => { past.push(JSON.stringify(secs)); if (past.length > 50) past.shift(); };
    const bars = () => { bar.classList.toggle('none', !sel.size); bar.querySelector('b').textContent = sel.size === 1 ? L('1 selezionata', '1 selected') : L(`${sel.size} selezionate`, `${sel.size} selected`); bar.querySelector('[data-to]').innerHTML = `<option value="">${L('Sposta in…', 'Move to…')}</option>${secs.map((s, i) => `<option value="${i}">${esc(title(s))}</option>`).join('')}<option value="+">${L('un gruppo nuovo', 'a new group')}</option>`; d.querySelector('[data-undo]').disabled = !past.length; };
    const mark = () => { box.querySelectorAll('.ar-p').forEach((b) => { const on = sel.has(b.dataset.n); b.classList.toggle('on', on); b.setAttribute('aria-pressed', on); }); bars(); };
    const draw = () => {
      const y = box.scrollTop; box.innerHTML = secs.map((s, i) => `<section data-i="${i}"><header><input type="text" maxlength="40" value="${esc(s.name)}" placeholder="${L('Nome del gruppo', 'Group name')}" aria-label="${L('Nome del gruppo', 'Group name')}"><span class="meta">${s.files.length === 1 ? L('1 foto', '1 photo') : L(`${s.files.length} foto`, `${s.files.length} photos`)}</span><span class="grow"></span>${secs.length > 1 ? `<button class="btn" type="button" data-up="${i}" ${i ? '' : 'disabled'} aria-label="${L('Gruppo più su', 'Group up')}" title="${L('Gruppo più su', 'Group up')}">↑</button><button class="btn" type="button" data-dn="${i}" ${i < secs.length - 1 ? '' : 'disabled'} aria-label="${L('Gruppo più giù', 'Group down')}" title="${L('Gruppo più giù', 'Group down')}">↓</button><button class="btn" type="button" data-out="${i}" title="${L('Le foto passano nel gruppo vicino, non si cancellano', 'The photos move to the next group, nothing is deleted')}">${L('Sciogli', 'Ungroup')}</button>` : ''}</header><div class="ar-g">${s.files.map(pic).join('')}${s.files.length ? '' : `<p class="meta">${L('Trascina qui le foto', 'Drag photos here')}</p>`}</div></section>`).join('');
      box.scrollTop = y; box.querySelectorAll('img').forEach((i) => (i.onerror = () => i.remove())); bars();
    };
    /** Toglie `names` da dove sono e le mette in `to`, prima di `before`. */
    const move = (names, to, before) => { const set = new Set(names); if (before && set.has(before)) { const f = to.files; let k = f.indexOf(before); while (k < f.length && set.has(f[k])) k++; before = f[k]; } secs.forEach((s) => (s.files = s.files.filter((n) => !set.has(n)))); const k = before ? to.files.indexOf(before) : -1; to.files.splice(k < 0 ? to.files.length : k, 0, ...names); };
    const change = (f) => { keep(); f(); draw(); };
    // I nomi dei gruppi si scrivono direttamente.
    box.addEventListener('input', (e) => { const s = e.target.closest('section'); if (s) { secs[s.dataset.i].name = e.target.value.trim(); bars(); } }); box.addEventListener('focusin', (e) => { if (e.target.tagName === 'INPUT') keep(); });
    box.addEventListener('keydown', (e) => { if (e.key === 'Enter' && e.target.tagName === 'INPUT') { e.preventDefault(); e.target.blur(); } });
    box.addEventListener('click', (e) => {
      const p = e.target.closest('.ar-p'), b = e.target.closest('[data-up],[data-dn],[data-out]');
      if (p) { const n = p.dataset.n, l = all(); if (e.shiftKey && last && l.includes(last)) { const [a, z] = [l.indexOf(last), l.indexOf(n)].sort((x, y) => x - y); l.slice(a, z + 1).forEach((x) => sel.add(x)); } else if (sel.has(n)) sel.delete(n); else sel.add(n); last = n; mark(); }
      else if (b) change(() => { const { up, dn, out } = b.dataset; if (out) { const i = +out, [s] = secs.splice(i, 1); if (i) secs[i - 1].files.push(...s.files); else secs[0].files.unshift(...s.files); } else { const i = +(up || dn), j = up ? i - 1 : i + 1; [secs[i], secs[j]] = [secs[j], secs[i]]; } });
    });
    // Trascinare: la riga mostra dove finirà.
    const spot = (e) => { const p = e.target.closest('.ar-p'), s = e.target.closest('section'); if (!s) return null; const sec = secs[s.dataset.i]; if (!p) return { sec, el: s.querySelector('.ar-g'), cls: 'into' }; const r = p.getBoundingClientRect(), after = e.clientX > r.left + r.width / 2, k = sec.files.indexOf(p.dataset.n); return { sec, el: p, cls: after ? 'aft' : 'bef', before: sec.files[k + (after ? 1 : 0)] }; }, clean = () => box.querySelectorAll('.bef,.aft,.into').forEach((x) => x.classList.remove('bef', 'aft', 'into'));
    box.addEventListener('dragstart', (e) => { const p = e.target.closest('.ar-p'); if (!p) return; const n = p.dataset.n; drag = sel.has(n) ? all().filter((x) => sel.has(x)) : [n]; e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/plain', n); drag.forEach((x) => { const b = box.querySelector(`[data-n="${CSS.escape(x)}"]`); if (b) b.classList.add('gone'); }); });
    box.addEventListener('dragover', (e) => { if (!drag) return; e.preventDefault(); clean(); const t = spot(e); if (t) t.el.classList.add(t.cls); const r = box.getBoundingClientRect(); if (e.clientY < r.top + 60) box.scrollTop -= 14; else if (e.clientY > r.bottom - 60) box.scrollTop += 14; });
    box.addEventListener('drop', (e) => { if (!drag) return; e.preventDefault(); const t = spot(e), names = drag; drag = null; if (t) change(() => move(names, t.sec, t.before)); }); box.addEventListener('dragend', () => { drag = null; clean(); box.querySelectorAll('.gone').forEach((x) => x.classList.remove('gone')); });
    d.querySelectorAll('[data-s]').forEach((b) => (b.onclick = () => change(() => { const k = b.dataset.s; secs.forEach((s) => { if (k === 'back') s.files.reverse(); else s.files.sort((x, y) => { const [p, q] = k === 'time' ? [time(x), time(y)] : [0, 0]; return (isNaN(p) - isNaN(q)) || (p || 0) - (q || 0) || byName(x, y); }); }); })));
    d.querySelector('[data-gap]').onchange = (e) => { const m = +e.target.value; e.target.value = ''; if (m) change(() => { const l = all().sort((x, y) => (isNaN(time(x)) - isNaN(time(y))) || (time(x) || 0) - (time(y) || 0) || byName(x, y)), out = []; let was = NaN; l.forEach((n) => { const t = time(n); if (!out.length || isNaN(t) !== isNaN(was) || t - was > m * 6e4) out.push([]); out[out.length - 1].push(n); was = t; });
      // Il gruppo prende il nome dall'orario: lo si cambia dopo.
      const used = new Set(); secs = out.slice(0, 99).map((f) => { const a = time(f[0]), z = time(f[f.length - 1]); let n = isNaN(a) ? '' : `${shotAt(a)} – ${shotAt(z)}`; const base = n; for (let k = 2; n && used.has(n); k++) n = `${base} (${k})`; used.add(n); return { name: n, files: f }; }); if (out.length > 99) secs[98].files.push(...out.slice(99).flat()); }); };
    const fresh = () => { let k = secs.filter((s) => s.name).length + 1, n; do n = L(`Gruppo ${k}`, `Group ${k}`); while (secs.some((s) => s.name === n) && k++); const s = { name: n, files: [] }; secs.push(s); return s; }, write = () => { const i = box.querySelector('section:last-child input'); i.scrollIntoView({ block: 'nearest' }); i.focus(); i.select(); };
    d.querySelector('[data-new]').onclick = () => { change(() => { const s = fresh(); if (sel.size) { move(all().filter((n) => sel.has(n)), s); sel.clear(); } }); write(); };
    d.querySelector('[data-undo]').onclick = () => { if (past.length) secs = JSON.parse(past.pop()); draw(); };
    bar.querySelector('[data-to]').onchange = (e) => { const v = e.target.value; if (!v) return; const names = all().filter((n) => sel.has(n)); change(() => { move(names, v === '+' ? fresh() : secs[v]); sel.clear(); }); if (v === '+') write(); };
    bar.querySelectorAll('[data-mv]').forEach((b) => (b.onclick = () => change(() => { const s = secs.find((x) => x.files.some((n) => sel.has(n))), mine = s.files.filter((n) => sel.has(n)), i = s.files.indexOf(mine[0]), rest = s.files.filter((n) => !sel.has(n)), at = s.files.slice(0, i).length; rest.splice(Math.max(0, Math.min(rest.length, at + +b.dataset.mv)), 0, ...mine); s.files = rest; })));
    bar.querySelector('[data-none]').onclick = () => { sel.clear(); mark(); }; draw();
  } });
  if (ok !== 'ok') return false;
  return act(async () => { await saveLayout(link.id, secs, who); return true; }, L('Salvato', 'Saved'));
}
