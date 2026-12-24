// LanUSB: ristampa delle ultime stampe tenute sul server.
'use strict';

const RP_DAYS = () => [[0, L('non tenerle', 'do not keep them')], [1, L('1 giorno', '1 day')], [3, L('3 giorni', '3 days')], [7, L('una settimana', 'one week')], [30, L('un mese', 'one month')], [90, L('3 mesi', '3 months')]];

/** Riquadro «Ristampa» di «Attività e code». */
async function reprintBox(box, alive) {
  let r, find = '', more = 24;
  const load = async () => { r = await srv('/prints', { fresh: true }).catch(() => null); };
  const url = (p, what) => `/api/p/s/prints/${enc(p.id)}/${what}`;
  const setConf = (c, msg) => act(() => srv('/prints', { method: 'PUT', json: { ...r.conf, ...c } }), msg);
  const daysSel = `<select id="rp-days" aria-label="${L('Per quanto tenerle', 'How long to keep them')}">`;
  function draw() {
    if (!alive() || !r) { box.innerHTML = ''; return; }
    const on = r.conf.days > 0;
    const opts = RP_DAYS().filter(([d]) => on || d).map(([d, t]) => `<option value="${d}" ${d === (r.conf.days || 7) ? 'selected' : ''}>${t}</option>`).join('');
    if (!on) {
      box.innerHTML = r.can_change ? `<h2>${L('Ristampa', 'Reprint')}</h2><div class="rp-off"><span class="rp-ic" aria-hidden="true">🔁</span><div><b>${L('Rifare una stampa con un clic, senza cercare di nuovo la foto', 'Print something again with one click, without looking for the photo again')}</b><p class="meta">${L('Il server tiene una copia delle stampe mandate con LanUSB, poi la cancella da solo. Al massimo 4 GB.', 'The server keeps a copy of the prints sent with LanUSB, then deletes it by itself. 4 GB at most.')}</p></div><label>${L('Tienile per', 'Keep them for')} ${daysSel}${opts}</select></label><button class="btn p" type="button" id="rp-on">${L('Attiva', 'Turn on')}</button></div>` : '';
      const b = box.querySelector('#rp-on'); if (b) b.onclick = async () => { if (await setConf({ days: +box.querySelector('#rp-days').value }, L('Attivata: le prossime stampe compaiono qui', 'On: the next prints show up here'))) { await load(); draw(); } };
      return;
    }
    box.innerHTML = `<div class="rp-head"><h2>${L('Ristampa', 'Reprint')}</h2><input type="search" id="rp-find" placeholder="${L('Cerca per nome, PC o stampante', 'Search by name, PC or printer')}" value="${esc(find)}"><span class="grow"></span>${r.can_change ? `<label class="check"><input type="checkbox" id="rp-all" ${r.conf.everyone ? 'checked' : ''}> ${L('Ognuno vede quelle di tutti', 'Everyone sees all of them')}</label><label class="meta">${L('Tienile per', 'Keep them for')} ${daysSel}${opts}</select></label>` : ''}</div><div class="rp-grid"></div><button class="btn" type="button" id="rp-more" hidden>${L('Mostra altre', 'Show more')}</button>`;
    const q = (s) => box.querySelector(s); q('#rp-find').oninput = (e) => { find = e.target.value; grid(); }; q('#rp-more').onclick = () => { more += 48; grid(); };
    if (r.can_change) { q('#rp-all').onchange = (e) => setConf({ everyone: e.target.checked }, L('Salvato', 'Saved')).then(refresh); q('#rp-days').onchange = async (e) => { const v = +e.target.value; if (v < r.conf.days && r.prints.length && !(await sure(v ? L('Le stampe più vecchie vengono cancellate dal server. Continuare?', 'Older prints are deleted from the server. Continue?') : L('Tutte le stampe tenute vengono cancellate dal server. Continuare?', 'All the kept prints are deleted from the server. Continue?')))) { e.target.value = r.conf.days; return; } await setConf({ days: v }, L('Salvato', 'Saved')); refresh(); }; }
    grid();
  }
  function grid() {
    const words = find.toLowerCase().split(/\s+/).filter(Boolean), list = r.prints.filter((p) => { const t = `${p.name} ${p.client} ${p.device_name}`.toLowerCase(); return words.every((w) => t.includes(w)); }), g = box.querySelector('.rp-grid');
    box.querySelector('#rp-more').hidden = list.length <= more;
    g.innerHTML = list.slice(0, more).map((p) => `<button type="button" class="rp" data-id="${esc(p.id)}" title="${esc(p.name)}"><span class="rp-img">${/\.(jpe?g|png|tiff?)$/i.test(p.name) ? `<img loading="lazy" alt="" src="${url(p, 'thumb')}">` : ''}<i>${esc((p.name.split('.').pop() || '').slice(0, 4).toUpperCase())}</i>${p.times > 1 ? `<em>×${p.times}</em>` : ''}</span><b>${esc(p.name)}</b><small>${p.ok ? '' : `<span class="bad">${L('non riuscita', 'failed')}</span> · `}${ago(Math.round(p.at / 1000))} · ${esc(p.device_name)}${p.client === S.me.name ? '' : ` · ${esc(p.client)}`}</small></button>`).join('') || `<div class="empty">${r.prints.length ? L('Nessuna stampa con questo nome.', 'No prints with this name.') : L('Le prossime stampe mandate con LanUSB compaiono qui.', 'The next prints sent with LanUSB show up here.')}</div>`;
    g.querySelectorAll('img').forEach((i) => (i.onerror = () => i.remove())); g.querySelectorAll('.rp').forEach((b) => (b.onclick = () => one(r.prints.find((p) => p.id === b.dataset.id))));
  }
  async function one(p) {
    const img = /\.(jpe?g|png)$/i.test(p.name), d = S.devices.find((x) => x.key === p.device), ready = d && d.online && servicesOf(d).includes('print'), s = p.settings;
    const what = await dialog(`<h3>${esc(p.name)}</h3><div class="rp-big">${img ? `<img alt="" src="${url(p, 'file')}">` : /\.tiff?$/i.test(p.name) ? `<img alt="" src="${url(p, 'thumb')}">` : `<a class="btn" href="${url(p, 'file')}" target="_blank" rel="noopener">${L('Apri il documento', 'Open the document')}</a>`}</div>
      <p class="meta">${esc(p.device_name)}${s.media ? ` · ${esc(s.media)}` : ''} · ${esc(p.client)} · ${new Date(p.at).toLocaleString(IT ? 'it-IT' : 'en-GB')} · ${size(p.size)}${p.times > 1 ? ` · ${L(`stampata ${p.times} volte`, `printed ${p.times} times`)}` : ''}</p>${ready ? '' : `<div class="notice">${L('La stampante non è disponibile adesso.', 'The printer is not available now.')}</div>`}
      <div class="dlg-actions"><button class="btn danger" value="del">${L('Togli', 'Remove')}</button><a class="btn" href="${url(p, 'file')}" download="${esc(fixName(p.name))}">${L('Scarica', 'Download')}</a><span class="grow"></span><button class="btn" value="">${L('Chiudi', 'Close')}</button>${img ? `<button class="btn" value="edit">${L('Reimpagina…', 'New layout…')}</button>` : ''}<label class="rp-n">${L('Copie', 'Copies')} <input type="number" name="copies" min="1" max="99" value="${s.copies || 1}"></label><button class="btn p" value="go" ${ready ? '' : 'disabled'}>${L('Ristampa', 'Print again')}</button></div>`, { wide: true, onOpen: () => { const f = $('#dlg-form'); f.elements.copies.oninput = (e) => { one.n = +e.target.value; }; one.n = s.copies || 1; f.elements.copies.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); if (ready) f.querySelector('[value=go]').click(); } }; } });
    if (what === 'go') { if (await act(() => srv(`/prints/${enc(p.id)}`, { method: 'POST', json: { client: S.me.name, copies: Math.max(1, Math.min(99, one.n || 1)) } }), L(`${p.name}: in stampa`, `${p.name}: printing`))) refresh(); }
    else if (what === 'edit') await printFromDisk([{ name: p.name }], { url: () => url(p, 'file'), bar: () => {} });
    else if (what === 'del') { if (await act(() => srv(`/prints/${enc(p.id)}`, { method: 'DELETE' }), L('Tolta dal server', 'Removed from the server'))) refresh(); }
  }
  let sig = '';
  async function refresh(quiet) { await load(); const n = r ? JSON.stringify([r.conf, r.can_change]) : ''; if (!alive()) return; if (quiet && n === sig && r && r.conf.days) { grid(); return; } sig = n; draw(); }
  await refresh(); return () => refresh(true);
}
