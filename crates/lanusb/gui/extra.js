// LanUSB · invio tra PC, prova della rete, accensione a distanza,
// statistiche d'uso, ricerca veloce e «quando collegare» un preferito.
'use strict';

const ago = (secs) => {
  const d = Math.max(0, Date.now() / 1000 - secs);
  if (d < 60) return L('adesso', 'now');
  if (d < 3600) return L(`${Math.floor(d / 60)} min fa`, `${Math.floor(d / 60)} min ago`);
  if (d < 86400) return L(`${Math.floor(d / 3600)} h fa`, `${Math.floor(d / 3600)} h ago`);
  return new Date(secs * 1000).toLocaleDateString(LOC, { day: 'numeric', month: 'short' });
};
const num = (v, dec = 0) => Number(v).toLocaleString(LOC, { maximumFractionDigits: dec, minimumFractionDigits: dec });

// ------------------------------------------------------------ invia a un PC

async function sendBox(box, alive) {
  if (!(await features()).includes('post')) { box.innerHTML = ''; return () => {}; }
  const me = enc(S.me.name), mine = (p) => p + (p.includes('?') ? '&' : '?') + 'client=' + me;
  const picked = new Set();
  let people = [];
  box.innerHTML = `<section class="card send"><h2>${L('Invia a un PC', 'Send to a PC')}</h2>
    <p class="meta">${L('File, foto, testi e link: arrivano subito sull\'altro PC con una notifica, nella cartella Download → LanUSB. Se è spento li trova quando si riaccende (entro 7 giorni).', 'Files, photos, texts and links: they reach the other PC at once with a notification, in Downloads → LanUSB. If it is off, it finds them when it comes back (within 7 days).')}</p>
    <div class="people" id="sd-people"></div>
    <div class="send-row"><textarea id="sd-text" rows="2" maxlength="19000" placeholder="${L('Scrivi un testo o un link, oppure trascina qui i file', 'Write a text or a link, or drop files here')}"></textarea>
      <div class="send-b"><button class="btn p" type="button" id="sd-go" disabled>${L('Invia testo', 'Send text')}</button><label class="btn" id="sd-lab">${L('File…', 'Files…')}<input type="file" id="sd-pick" multiple hidden disabled></label></div></div>
    <div id="sd-up"></div><div class="mail" id="sd-mail"></div></section>`;
  const text = $('#sd-text'), go = $('#sd-go'), pick = $('#sd-pick');
  const ready = () => { go.disabled = !picked.size || !text.value.trim(); pick.disabled = !picked.size; $('#sd-lab').classList.toggle('off', !picked.size); };
  const paintPeople = () => {
    $('#sd-people').innerHTML = people.length ? people.map((p) => `<span class="person${picked.has(p.name) ? ' on' : ''}"><button type="button" data-to="${esc(p.name)}" aria-pressed="${picked.has(p.name)}"><i class="dot ${p.online ? 'on' : ''}"></i>${esc(p.name)}<small>${p.online ? L('acceso', 'on') : L('spento o senza LanUSB', 'off or without LanUSB')}</small></button>${!p.online && p.wake ? `<button type="button" class="wake" data-wake="${esc(p.name)}" title="${L('Accende il PC dalla rete (deve essere abilitato nel suo BIOS)', 'Turns the PC on from the network (must be enabled in its BIOS)')}">⏻ ${L('Accendi', 'Turn on')}</button>` : ''}</span>`).join('')
      : `<span class="meta">${L('Nessun altro PC abbinato a questo server.', 'No other PC paired with this server.')}</span>`;
    $('#sd-people').querySelectorAll('[data-to]').forEach((b) => (b.onclick = () => { const n = b.dataset.to; picked.has(n) ? picked.delete(n) : picked.add(n); paintPeople(); ready(); }));
    $('#sd-people').querySelectorAll('[data-wake]').forEach((b) => (b.onclick = () => { b.classList.add('busy'); act(() => srv('/wake', { method: 'POST', json: { name: b.dataset.wake } }), L(`Segnale di accensione mandato a ${b.dataset.wake}`, `Wake signal sent to ${b.dataset.wake}`)).then(() => setTimeout(() => b.classList.remove('busy'), 1500)); }));
  };
  async function draw() {
    const [r, got] = await Promise.all([srv(mine('/post'), { fresh: true }), call('/api/received', { fresh: true }).catch(() => ({ list: [], agent: true }))]);
    if (!alive()) return;
    const was = JSON.stringify(people);
    people = r.people;
    // Un solo PC: già scelto.
    if (people.length === 1 && was === '[]') picked.add(people[0].name);
    for (const n of picked) if (!people.some((p) => p.name === n)) picked.delete(n);
    if (was !== JSON.stringify(people) || was === '[]') { paintPeople(); ready(); }
    const sent = r.sent.slice(0, 8), list = got.list.slice(0, 12);
    const html = `${list.length ? `<div><h3>${L('Ricevuti', 'Received')}</h3><ul>${list.map((x) => `<li><span class="mi">${x.name ? fileIcon(x.name) : '💬'}</span><div class="mt"><b>${x.name ? esc(x.name) : linkify(x.text)}</b><small>${L('da', 'from')} ${esc(x.from)} · ${ago(x.at)}${x.name ? ' · ' + size(x.size) : ''}${x.name && !x.there ? ' · ' + L('spostato o eliminato', 'moved or deleted') : ''}</small></div>
        <div class="mb">${x.name ? (x.there ? `${x.opens ? `<button class="btn" type="button" data-rx="open" data-id="${esc(x.id)}">${L('Apri', 'Open')}</button>` : ''}<button class="btn" type="button" data-rx="folder" data-id="${esc(x.id)}">${L('Cartella', 'Folder')}</button>` : '') : `<button class="btn" type="button" data-rx="copy" data-id="${esc(x.id)}">${L('Copia', 'Copy')}</button>`}<button class="btn x" type="button" data-rx="forget" data-id="${esc(x.id)}" aria-label="${L('Togli dall\'elenco', 'Remove from the list')}" title="${L('Togli dall\'elenco (il file resta)', 'Remove from the list (the file stays)')}">✕</button></div></li>`).join('')}</ul></div>` : ''}
      ${sent.length ? `<div><h3>${L('Inviati', 'Sent')}</h3><ul>${sent.map((p) => { const left = p.to.filter((t) => !p.got.some((g) => g.toLowerCase() === t.toLowerCase())); return `<li><span class="mi">${p.name ? fileIcon(p.name) : '💬'}</span><div class="mt"><b>${esc(p.name || (p.text ? p.text.slice(0, 90) : L('Testo', 'Text')))}</b><small>${L('a', 'to')} ${esc(p.to.join(', '))} · ${ago(p.at)} · ${!p.ready ? L('in caricamento', 'uploading') : left.length ? L(`in attesa di ${esc(left.join(', '))}`, `waiting for ${esc(left.join(', '))}`) : `<span class="okk">✓ ${L('consegnato', 'delivered')}</span>`}</small></div>${left.length && p.ready ? `<div class="mb"><button class="btn x" type="button" data-cancel="${esc(p.id)}" title="${L('Annulla l\'invio', 'Cancel')}" aria-label="${L('Annulla', 'Cancel')}">✕</button></div>` : ''}</li>`; }).join('')}</ul></div>` : ''}
      ${got.agent === false ? `<p class="meta">${L('Su questo PC l\'icona di LanUSB vicino all\'orologio non è attiva: senza, non arriva niente.', 'The LanUSB icon near the clock is not running on this PC: without it nothing arrives.')} <a href="#/diagnostica">${L('Diagnostica', 'Diagnostics')}</a></p>` : ''}`;
    const m = $('#sd-mail');
    if (m.dataset.was === html) return;
    m.dataset.was = html;
    m.innerHTML = html;
    m.querySelectorAll('[data-rx]').forEach((b) => (b.onclick = async () => { await act(() => call('/api/received', { method: 'POST', json: { id: b.dataset.id, do: b.dataset.rx } }), b.dataset.rx === 'copy' ? L('Copiato', 'Copied') : ''); draw(); }));
    m.querySelectorAll('[data-cancel]').forEach((b) => (b.onclick = async () => { await act(() => srv(mine('/post/' + b.dataset.cancel), { method: 'DELETE' })); draw(); }));
  }
  text.oninput = ready;
  text.onkeydown = (e) => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && !go.disabled) go.click(); };
  go.onclick = async () => {
    go.disabled = true;
    const r = await act(() => srv('/post', { method: 'POST', json: { client: S.me.name, to: [...picked], text: text.value.trim() } }), L(`Mandato a ${[...picked].join(', ')}`, `Sent to ${[...picked].join(', ')}`));
    if (r) { text.value = ''; fly(go); }
    ready();
    draw().catch(() => {});
  };
  async function sendFile(f) {
    const row = document.createElement('div');
    row.className = 'xfer';
    row.innerHTML = `<div class="row"><span class="name" style="flex:1">➤ ${esc(f.name)}</span><span class="meta" data-st></span></div><div class="bar"><i style="width:0%"></i></div>`;
    $('#sd-up').append(row);
    const bar = row.querySelector('.bar > i'), st = row.querySelector('[data-st]'), t0 = performance.now(), CH = 16 << 20;
    try {
      const p = await srv('/post', { method: 'POST', json: { client: S.me.name, to: [...picked], name: f.name, size: f.size } });
      let off = 0, tries = 0;
      do {
        const r = await fetch(`/api/p/s${mine(`/post/${p.id}?offset=${off}`)}`, { method: 'PUT', body: f.slice(off, off + CH), headers: { 'content-type': 'application/octet-stream' }, credentials: 'same-origin' }).catch(() => null);
        const j = r ? await r.json().catch(() => ({})) : {};
        if (r && (r.ok || r.status === 409) && j.size != null) { off = j.size; tries = 0; }
        else if (r && r.status < 500) throw new Error(j.error || r.statusText);
        else if (++tries > 6) throw new Error(L('la rete continua a cadere', 'the network keeps dropping'));
        else await new Promise((ok) => setTimeout(ok, 1500 * tries));
        const secs = (performance.now() - t0) / 1000;
        bar.style.width = ((off / Math.max(1, f.size)) * 100).toFixed(1) + '%';
        st.textContent = `${size(off)} / ${size(f.size)}${secs > 0.3 ? ` · ${size(off / secs)}/s` : ''}`;
      } while (off < f.size);
      row.classList.add('done');
      setTimeout(() => row.remove(), 2500);
    } catch (e) { st.innerHTML = `<span class="bad">${esc(e.message)}</span>`; }
    draw().catch(() => {});
  }
  pick.onchange = async (e) => { const fs = [...e.target.files]; e.target.value = ''; for (const f of fs) await sendFile(f); };
  const card = box.firstElementChild;
  card.ondragover = (e) => { e.preventDefault(); e.stopPropagation(); card.classList.add('over'); };
  card.ondragleave = (e) => { if (!card.contains(e.relatedTarget)) card.classList.remove('over'); };
  card.ondrop = async (e) => {
    e.preventDefault(); e.stopPropagation(); card.classList.remove('over');
    const fs = [...e.dataTransfer.files];
    if (!picked.size) return toast(L('Scegli prima a chi mandarlo.', 'Choose who to send it to first.'), true);
    if (!fs.length && e.dataTransfer.getData('text')) { text.value = e.dataTransfer.getData('text'); return ready(); }
    for (const f of fs) await sendFile(f);
  };
  // Incolla uno screenshot: parte come file.
  card.onpaste = async (e) => { const fs = [...(e.clipboardData ? e.clipboardData.files : [])]; if (fs.length && picked.size) { e.preventDefault(); for (const f of fs) await sendFile(f); } };
  await draw().catch(() => {});
  return draw;
}

const linkify = (t) => esc(t.length > 240 ? t.slice(0, 240) + '…' : t).replace(/\bhttps?:\/\/[^\s<]+/g, (u) => `<a href="${u}" target="_blank" rel="noopener noreferrer">${u}</a>`);

// Un aeroplanino di carta che parte dal pulsante.
function fly(from) {
  if (fxCalm()) return;
  const r = from.getBoundingClientRect(), p = document.createElement('i');
  p.className = 'plane';
  p.innerHTML = '<svg viewBox="0 0 24 24"><path d="M3 11.5 21 3l-6.5 18-3.4-7.1z"/><path d="M11.1 13.9 21 3"/></svg>';
  p.style.left = r.left + r.width / 2 - 13 + 'px';
  p.style.top = r.top + 'px';
  document.body.append(p);
  p.onanimationend = () => p.remove();
}

// ------------------------------------------------------------ prova della rete

// Per ogni uso: quanto serve e che cosa si nota se manca.
function netAdvice(p, down, up, link) {
  const lossy = p.lost / Math.max(1, p.sent) > 0.02, rows = [];
  const add = (icon, name, ok, text) => rows.push({ icon, name, ok, text });
  const q = (good, fair) => (good ? 2 : fair ? 1 : 0);
  add('🖱️', L('Programmi remoti', 'Remote programs'), q(p.p95 < 15 && down > 40 && !lossy, p.p95 < 45 && down > 12), [L('scatti e ritardo evidenti', 'visible lag'), L('usabili, con un po\' di ritardo', 'usable, slight lag'), L('come se fossero qui', 'as if they were here')]);
  add('📷', L('Webcam e schede video in AutoShare', 'Webcams and capture cards in AutoShare'), q(down > 60 && p.jitter < 8, down > 15), [L('solo a bassa qualità', 'low quality only'), L('fluide in 1080p', 'smooth in 1080p'), L('fluide anche in 4K', 'smooth in 4K too')]);
  add('🎥', L('Webcam in USB fisico', 'Webcams as physical USB'), q(down > 350 && p.p95 < 4 && link.kind !== 'wifi', down > 180 && p.p95 < 10), [L('meglio AutoShare', 'better with AutoShare'), L('a risoluzione ridotta', 'at reduced resolution'), L('va bene', 'fine')]);
  add('🎙️', L('Microfoni e audio', 'Microphones and audio'), q(p.jitter < 6 && !lossy, p.jitter < 25), [L('possibili interruzioni', 'possible drop-outs'), L('bene, con un cuscinetto più lungo', 'fine, with a longer buffer'), L('nessuna interruzione', 'no drop-outs')]);
  add('🔑', L('Chiavi di licenza, controller, porte COM', 'Licence keys, controllers, COM ports'), q(p.p95 < 10 && !lossy, p.p95 < 40), [L('il programma può perderle', 'the program may lose them'), L('funzionano, risposta più lenta', 'they work, slower reply'), L('risposta immediata', 'instant reply')]);
  add('💾', L('Dischi e file', 'Disks and files'), q(Math.min(down, up) > 400, Math.min(down, up) > 80), [L(`circa ${num(down / 8, 1)} MB/s: lento con i file grandi`, `about ${num(down / 8, 1)} MB/s: slow with large files`), L(`circa ${num(down / 8)} MB/s`, `about ${num(down / 8)} MB/s`), L(`circa ${num(down / 8)} MB/s: come un disco USB`, `about ${num(down / 8)} MB/s: like a USB disk`)]);
  add('🖨️', L('Stampa e scansione', 'Printing and scanning'), q(up > 30, up > 5), [L('attese lunghe con le foto', 'long waits with photos'), L('bene', 'fine'), L('immediate', 'immediate')]);
  const tips = [];
  if (link.kind === 'wifi') tips.push(L(`Questo PC è in Wi‑Fi${link.signal ? ` (segnale ${link.signal}%)` : ''}: con il cavo il ritardo scende e resta costante.`, `This PC is on Wi‑Fi${link.signal ? ` (signal ${link.signal}%)` : ''}: with a cable the latency drops and stays steady.`));
  if (link.kind === 'wired' && link.mbit && link.mbit <= 100) tips.push(L('La presa di rete va a 100 Mbit/s: un cavo Cat 5e e uno switch gigabit la portano a 1000.', 'The network port runs at 100 Mbit/s: a Cat 5e cable and a gigabit switch bring it to 1000.'));
  if (link.kind === 'wired' && link.mbit >= 1000 && down < link.mbit * 0.45) tips.push(L('La scheda è veloce ma i dati arrivano più lenti: il limite può essere il server (processore) o uno switch vecchio.', 'The card is fast but data arrives slower: the limit may be the server (processor) or an old switch.'));
  if (lossy) tips.push(L(`Persi ${p.lost} pacchetti su ${p.sent}: controlla cavo e prese, o avvicinati al router.`, `${p.lost} of ${p.sent} packets lost: check cable and sockets, or move closer to the router.`));
  if (p.jitter > 15 && !lossy) tips.push(L('Il ritardo cambia molto: di solito è Wi‑Fi affollato (prova la banda a 5 GHz) o la rete occupata da altri download.', 'Latency varies a lot: usually crowded Wi‑Fi (try the 5 GHz band) or a network busy with other downloads.'));
  return { rows, tips };
}

async function netTestDialog() {
  let stop = false, raf = 0;
  const R = 92, LEN = Math.PI * R * 1.5;
  // Scala a radice: 100, 1000 e 2500 Mbit/s si distinguono tutti.
  const frac = (v) => Math.min(1, Math.log10(1 + v / 4) / Math.log10(1 + 2500 / 4));
  await dialog(`<h2>${L('Prova della rete', 'Network test')}</h2><p class="meta">${esc(S.me.name)} ⇄ ${esc(S.current.name)}</p>
    <div class="nt"><div class="nt-g"><svg viewBox="0 0 240 210" aria-hidden="true"><g transform="translate(120 118)"><path class="nt-bg" d="${arc(R)}"/><path class="nt-v" id="nt-v" d="${arc(R)}" stroke-dasharray="${LEN}" stroke-dashoffset="${LEN}"/>${[0, 10, 100, 1000, 2500].map((v) => { const a = (frac(v) * 270 - 225) * Math.PI / 180; return `<text x="${(Math.cos(a) * (R - 20)).toFixed(1)}" y="${(Math.sin(a) * (R - 20) + 3).toFixed(1)}">${v >= 1000 ? num(v / 1000, v % 1000 ? 1 : 0) + 'G' : v}</text>`; }).join('')}</g></svg>
      <div class="nt-n"><b id="nt-n">–</b><span id="nt-u">Mbit/s</span></div></div>
      <ol class="nt-s" id="nt-s">${[['ping', L('Ritardo', 'Latency')], ['down', L('Dal server', 'From the server')], ['up', L('Al server', 'To the server')]].map(([k, n]) => `<li data-k="${k}"><span>${n}</span><b>–</b></li>`).join('')}</ol></div>
    <div id="nt-r" class="nt-r"></div>
    <div class="dlg-actions"><button class="btn" type="button" id="nt-again" disabled>${L('Ripeti', 'Run again')}</button><button class="btn p" value="ok">${L('Chiudi', 'Close')}</button></div>`, { cls: 'nettest', onOpen: () => {
    const gauge = $('#nt-v'), big = $('#nt-n'), unit = $('#nt-u');
    let shown = 0, target = 0, busy = false;
    const tick = () => {
      // Durante la misura l'ago respira appena: si vede che lavora.
      const t = target + (busy && !fxCalm() ? Math.sin(performance.now() / 110) * Math.max(target, 60) * 0.02 : 0);
      shown += (t - shown) * (fxCalm() ? 1 : 0.09);
      gauge.style.strokeDashoffset = LEN * (1 - frac(Math.max(0, shown)));
      if (unit.textContent === 'Mbit/s') big.textContent = num(Math.max(0, shown));
      raf = stop ? 0 : requestAnimationFrame(tick);
    };
    const phase = async (k) => {
      $('#nt-s').querySelectorAll('li').forEach((l) => l.classList.toggle('now', l.dataset.k === k));
      return call('/api/nettest?phase=' + k, { method: 'POST' });
    };
    const put = (k, v) => { const l = $(`#nt-s [data-k=${k}]`); l.classList.remove('now'); l.classList.add('done'); l.querySelector('b').textContent = v; };
    async function run() {
      $('#nt-again').disabled = true;
      $('#nt-r').innerHTML = '';
      $('#nt-s').querySelectorAll('li').forEach((l) => { l.className = ''; l.querySelector('b').textContent = '–'; });
      try {
        if (!(await features()).includes('probe')) throw new Error(L('Il server va aggiornato a LanUSB 0.4.4 per questa prova.', 'The server needs LanUSB 0.4.4 for this test.'));
        busy = true; target = 0;
        const link = await phase('link').catch(() => ({ kind: '' }));
        const p = await phase('ping');
        if (p.lost >= p.sent) throw new Error(L('Il server non risponde.', 'The server does not answer.'));
        put('ping', `${num(p.median, 1)} ms`);
        target = 120;
        const d = (await phase('down')).mbit; target = d; put('down', `${num(d)} Mbit/s`);
        await new Promise((ok) => setTimeout(ok, 700));
        target = 120;
        const u = (await phase('up')).mbit; target = u; put('up', `${num(u)} Mbit/s`);
        await new Promise((ok) => setTimeout(ok, 700));
        target = Math.min(d, u);
        if (stop) return;
        const { rows, tips } = netAdvice(p, d, u, link), M = [['✗', 'bad'], ['!', 'warn'], ['✓', 'ok']];
        $('#nt-r').innerHTML = `<p class="meta">${link.kind ? (link.kind === 'wifi' ? 'Wi‑Fi' : L('Cavo di rete', 'Network cable')) + (link.mbit ? ` ${num(link.mbit)} Mbit/s` : '') + ' · ' : ''}${L('variazione', 'jitter')} ${num(p.jitter, 1)} ms · ${L('il 95% entro', '95% within')} ${num(p.p95, 1)} ms${p.lost ? ` · ${L('persi', 'lost')} ${p.lost}/${p.sent}` : ''}</p>
          <ul>${rows.map((r, i) => `<li style="--i:${i}"><span>${r.icon}</span><b>${r.name}</b><small>${r.text[r.ok]}</small><span class="pill ${M[r.ok][1]}">${M[r.ok][0]}</span></li>`).join('')}</ul>${tips.map((t) => `<p class="tipb">💡 ${esc(t)}</p>`).join('')}`;
        try { localStorage.setItem('nettest', JSON.stringify({ at: Date.now(), server: S.current.name, ms: p.median, down: d, up: u })); } catch (_) {}
      } catch (e) {
        if (!stop) $('#nt-r').innerHTML = `<p class="bad">${esc(e.message)}</p>`;
        target = 0;
      } finally { busy = false; if (!stop) $('#nt-again').disabled = false; }
    }
    $('#nt-again').onclick = run;
    tick();
    run();
  } });
  stop = true;
  cancelAnimationFrame(raf);
}
// Arco di 270° aperto in basso.
function arc(r) {
  const p = (d) => { const a = (d * Math.PI) / 180; return `${(Math.cos(a) * r).toFixed(2)} ${(Math.sin(a) * r).toFixed(2)}`; };
  return `M${p(135)}A${r} ${r} 0 1 1 ${p(45)}`;
}

// ------------------------------------------------------------ accensione del server

// Nella pagina «Nessun server»: se è spento si accende da qui.
async function wakeOffer(box) {
  const list = await call('/api/wake').catch(() => []);
  if (!list.length || !box.isConnected) return;
  const pick = list.find((s) => s.last) || list[0];
  const b = document.createElement('button');
  b.className = 'btn';
  b.type = 'button';
  b.textContent = `⏻ ${L(`Accendi ${pick.name}`, `Turn on ${pick.name}`)}`;
  b.title = L('Se il server è spento, lo accende dalla rete (Wake on LAN: va abilitato una volta nel suo BIOS)', 'If the server is off, turns it on from the network (Wake on LAN: enable it once in its BIOS)');
  box.append(b);
  b.onclick = async () => {
    if (!(await act(() => call('/api/wake', { method: 'POST', json: { id: pick.id } })))) return;
    b.disabled = true;
    b.classList.add('busy');
    b.textContent = L('Accensione… (fino a un paio di minuti)', 'Turning on… (up to a couple of minutes)');
    const until = Date.now() + 180000;
    every(4000, async () => {
      if (await ensureConnected()) return route();
      if (Date.now() > until && b.isConnected) {
        clearInterval(S.timer);
        b.disabled = false;
        b.classList.remove('busy');
        b.textContent = `⏻ ${L('Riprova ad accenderlo', 'Try turning it on again')}`;
        toast(L('Il server non si è acceso. Nel suo BIOS cerca «Wake on LAN» o «Power on by PCI‑E» e in Windows disattiva «Avvio rapido».', 'The server did not turn on. In its BIOS look for “Wake on LAN” or “Power on by PCI‑E”, and turn off “Fast startup” in Windows.'), true);
      }
    });
  };
}

// ------------------------------------------------------------ statistiche d'uso

const hoursText = (s) => (s >= 36000 ? `${num(s / 3600)} h` : s >= 3600 ? `${num(s / 3600, 1)} h` : s >= 60 ? `${Math.round(s / 60)} min` : s ? `${Math.round(s)} s` : '0');
const METRICS = () => ({
  secs: { name: L('Tempo in USB fisico', 'Physical USB time'), f: hoursText, of: (r) => r.secs },
  prints: { name: L('Stampe', 'Prints'), f: (v) => num(v), of: (r) => r.prints },
  scans: { name: L('Scansioni', 'Scans'), f: (v) => num(v), of: (r) => r.scans },
  cost: { name: L('Costo stampe', 'Print cost'), f: (v) => money(Math.round(v)), of: (r) => r.prints * (printCosts()[r.key] || 0) },
});
/** Quanto costa una stampa, in centesimi, per ogni stampante: resta su questo PC. */
const printCosts = () => jsonOf('lanusb-print-costs', {});

async function pageUsage(main, _arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  const M = METRICS();
  let days = 30, metric = '', by = 'device', only = '';
  main.innerHTML = `<div class="head"><div><h1>${L('Statistiche', 'Statistics')}</h1><p class="sub">${L(`Quanto e da chi sono usati i dispositivi di ${esc(S.current.name)}.`, `How much, and by whom, the devices of ${esc(S.current.name)} are used.`)}</p></div>
    <div class="actions"><button class="btn" type="button" id="us-cost">${L('Costo delle stampe…', 'Cost of prints…')}</button><button class="btn" type="button" id="us-csv" disabled>${L('Esporta CSV', 'Export CSV')}</button><a class="btn" href="#/attivita">${L('Attività e code', 'Activity and queues')}</a></div></div>
    <div class="us-f"><div class="seg" id="us-days">${[[7, L('7 giorni', '7 days')], [30, L('30 giorni', '30 days')], [90, L('3 mesi', '3 months')], [365, L('1 anno', '1 year')]].map(([d, n]) => `<button type="button" data-d="${d}">${n}</button>`).join('')}</div><div class="seg" id="us-m">${Object.entries(M).map(([k, m]) => `<button type="button" data-m="${k}">${m.name}</button>`).join('')}</div></div><div id="us"></div>`;
  if (!(await features()).includes('usage')) { $('#us').innerHTML = `<div class="empty">${L('Il server va aggiornato a LanUSB 0.4.4: da quel momento comincia a contare.', 'The server needs LanUSB 0.4.4: it starts counting from then.')}</div>`; return; }
  let data = null;
  const load = async () => { data = await srv('/usage?days=' + days, { fresh: true }); if (alive()) paint(); };
  function paint() {
    const rows = data.rows;
    const sum = (k, list = rows) => list.reduce((n, r) => n + r[k], 0);
    if (!metric) metric = ['secs', 'prints', 'scans'].reduce((a, b) => (sum(b) > 0 && !(sum(a) > 0) ? b : a), 'secs');
    $('#us-days').querySelectorAll('button').forEach((b) => b.classList.toggle('on', +b.dataset.d === days));
    $('#us-m').querySelectorAll('button').forEach((b) => b.classList.toggle('on', b.dataset.m === metric));
    $('#us-csv').disabled = !rows.length;
    const costs = Object.values(printCosts()).some((v) => v > 0); $('#us-m').querySelector('[data-m=cost]').hidden = !costs; if (metric === 'cost' && !costs) { metric = 'prints'; return paint(); }
    if (!rows.length) { $('#us').innerHTML = `<div class="empty">${L('Ancora niente in questo periodo: i conteggi partono dalla 0.4.4 e si riempiono usando i dispositivi.', 'Nothing in this period yet: counting starts with 0.4.4 and fills in as devices are used.')}</div>`; return; }
    const m = M[metric], tile = (t, b, s) => `<div class="card tile"><div class="meta">${t}</div><div class="big">${b}</div><div class="meta">${s}</div></div>`;
    const id = by === 'device' ? 'key' : 'client', label = by === 'device' ? 'device' : 'client';
    const groups = new Map();
    for (const r of rows) { const g = groups.get(r[id]) || { id: r[id], name: r[label], v: 0 }; g.v += m.of(r); groups.set(r[id], g); }
    const all = [...groups.values()].filter((g) => g.v > 0).sort((a, b) => b.v - a.v), top = all.slice(0, 10), rest = all.slice(10).reduce((n, g) => n + g.v, 0);
    if (rest) top.push({ id: '', name: L(`Altri ${all.length - 10}`, `${all.length - 10} others`), v: rest });
    if (only && !groups.has(only)) only = '';
    // Colonne: un giorno, o una settimana oltre i 3 mesi.
    const step = days > 100 ? 7 : 1, cols = [], byDay = new Map();
    for (const r of rows) if (!only || r[id] === only) byDay.set(r.day, (byDay.get(r.day) || 0) + m.of(r));
    const start = new Date(data.from + 'T12:00:00');
    for (let i = 0; i < days; i += step) {
      let v = 0; const a = new Date(start); a.setDate(a.getDate() + i);
      for (let j = 0; j < step && i + j < days; j++) { const d = new Date(start); d.setDate(d.getDate() + i + j); v += byDay.get(`${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`) || 0; }
      cols.push({ a, v });
    }
    const max = Math.max(...cols.map((c) => c.v), 1), nice = niceMax(max, metric === 'secs' ? 3600 : 1), W = 900, H = 190, bw = W / cols.length;
    const day = (d) => d.toLocaleDateString(LOC, { day: 'numeric', month: 'short' }), full = (c) => (step > 1 ? L('settimana dal ', 'week of ') : '') + c.a.toLocaleDateString(LOC, { weekday: step > 1 ? undefined : 'short', day: 'numeric', month: 'long' });
    const every_ = Math.ceil(cols.length / 7);
    const failed = sum('failed'), jobs = sum('prints') + sum('scans');
    $('#us').innerHTML = `<div class="tiles">${tile(L('In USB fisico', 'As physical USB'), hoursText(sum('secs')), L(`${num(sum('uses'))} collegamenti`, `${num(sum('uses'))} connections`))}${tile(L('Stampe', 'Prints'), num(sum('prints')), costs ? L(`costo ${M.cost.f(rows.reduce((n, r) => n + M.cost.of(r), 0))}`, `cost ${M.cost.f(rows.reduce((n, r) => n + M.cost.of(r), 0))}`) : L('in AutoShare', 'with AutoShare'))}${tile(L('Scansioni', 'Scans'), num(sum('scans')), L('in AutoShare', 'with AutoShare'))}${tile(L('Lavori non riusciti', 'Failed jobs'), num(failed), jobs + failed ? L(`${num((failed / (jobs + failed)) * 100, 1)}% di tutti i lavori`, `${num((failed / (jobs + failed)) * 100, 1)}% of all jobs`) : '')}</div>
      <section class="card us-c"><h2>${m.name}${only ? ` · ${esc(groups.get(only).name)} <button type="button" class="btn x" id="us-all" title="${L('Mostra tutti', 'Show all')}">✕</button>` : ''} <small>${step > 1 ? L('per settimana', 'per week') : L('per giorno', 'per day')}</small></h2>
        <div class="us-p"><svg viewBox="-54 -8 ${W + 60} ${H + 32}" role="img" aria-label="${m.name}">${[0, 0.5, 1].map((f) => `<line x1="0" x2="${W}" y1="${H - f * H}" y2="${H - f * H}" class="${f ? 'gl' : 'bl'}"/><text x="-8" y="${H - f * H + 4}" text-anchor="end">${m.f(nice * f)}</text>`).join('')}
        ${cols.map((c, i) => { const h = (c.v / nice) * H, w = Math.min(28, Math.max(2, bw - 2)), x = i * bw + (bw - w) / 2, r = Math.min(4, w / 2, h); return `${c.v ? `<path class="col" style="--i:${(i / cols.length).toFixed(2)}" d="M${x} ${H}v${-(h - r)}q0 ${-r} ${r} ${-r}h${w - 2 * r}q${r} 0 ${r} ${r}v${h - r}z"/>` : ''}${i % every_ === 0 ? `<text x="${i * bw + bw / 2}" y="${H + 18}" text-anchor="middle">${day(c.a)}</text>` : ''}<rect class="hit" x="${i * bw}" y="-8" width="${bw}" height="${H + 8}" data-i="${i}"/>`; }).join('')}</svg><div class="us-t" id="us-t" hidden></div></div></section>
      <section class="card us-c"><h2>${L('Chi conta di più', 'Who counts most')} <span class="seg" id="us-by"><button type="button" data-by="device" class="${by === 'device' ? 'on' : ''}">${L('Dispositivi', 'Devices')}</button><button type="button" data-by="client" class="${by === 'client' ? 'on' : ''}">${L('PC', 'PCs')}</button></span></h2>
        ${top.length ? `<div class="us-b">${top.map((g, i) => `<button type="button" ${g.id ? `data-g="${esc(g.id)}"` : 'disabled'} class="${only && only === g.id ? 'on' : ''}" style="--i:${i}"><span>${esc(g.name)}</span><i><b style="width:${Math.max(0.6, (g.v / top[0].v) * 100).toFixed(1)}%"></b></i><em>${m.f(g.v)}</em></button>`).join('')}</div>` : `<p class="meta">${L('Niente di questo tipo nel periodo.', 'None of this kind in the period.')}</p>`}</section>
      <details class="us-d"><summary>${L('Tabella completa', 'Full table')}</summary><table><thead><tr><th>${L('Dispositivo', 'Device')}</th><th>PC</th><th>${L('Collegamenti', 'Connections')}</th><th>${L('Tempo', 'Time')}</th><th>${L('Stampe', 'Prints')}</th><th>${L('Scansioni', 'Scans')}</th><th>${L('Falliti', 'Failed')}</th></tr></thead><tbody>${table(rows)}</tbody></table></details>`;
    const tip = $('#us-t');
    $('#us').querySelectorAll('.hit').forEach((h) => {
      h.onpointerenter = () => { const c = cols[+h.dataset.i], b = h.getBoundingClientRect(), o = h.closest('.us-p').getBoundingClientRect(); tip.innerHTML = `<b>${m.f(c.v)}</b><br>${full(c)}`; tip.hidden = false; tip.style.left = Math.min(o.width - 80, Math.max(80, b.left - o.left + b.width / 2)) + 'px'; h.previousElementSibling && h.previousElementSibling.classList.contains('col') && h.previousElementSibling.classList.add('hov'); };
      h.onpointerleave = () => { tip.hidden = true; $('#us').querySelectorAll('.col.hov').forEach((x) => x.classList.remove('hov')); };
    });
    $('#us').querySelectorAll('[data-g]').forEach((b) => (b.onclick = () => { only = only === b.dataset.g ? '' : b.dataset.g; paint(); }));
    $('#us-by').querySelectorAll('button').forEach((b) => (b.onclick = () => { by = b.dataset.by; only = ''; paint(); }));
    if ($('#us-all')) $('#us-all').onclick = () => { only = ''; paint(); };
  }
  function table(rows) {
    const g = new Map();
    for (const r of rows) { const k = r.key + '\u0000' + r.client, x = g.get(k) || { device: r.device, client: r.client, uses: 0, secs: 0, prints: 0, scans: 0, failed: 0 }; for (const f of ['uses', 'secs', 'prints', 'scans', 'failed']) x[f] += r[f]; g.set(k, x); }
    return [...g.values()].sort((a, b) => a.device.localeCompare(b.device) || a.client.localeCompare(b.client)).map((x) => `<tr><td><b>${esc(x.device)}</b></td><td>${esc(x.client)}</td><td>${num(x.uses)}</td><td>${hoursText(x.secs)}</td><td>${num(x.prints)}</td><td>${num(x.scans)}</td><td>${num(x.failed)}</td></tr>`).join('');
  }
  $('#us-days').onclick = (e) => { const b = e.target.closest('button'); if (b) { days = +b.dataset.d; load().catch((x) => toast(x.message, true)); } };
  $('#us-m').onclick = (e) => { const b = e.target.closest('button'); if (b && data) { metric = b.dataset.m; paint(); } };
  $('#us-cost').onclick = async () => {
    const have = printCosts(), prs = new Map(data ? data.rows.filter((r) => r.prints).map((r) => [r.key, r.device]) : []);
    for (const d of await srv('/devices').catch(() => [])) if (d.kind === 'printer') prs.set(d.key, d.name);
    if (!prs.size) { toast(L('Nessuna stampante su questo server', 'No printer on this server'), true); return; }
    const r = await dialog(`<h3>${L('Quanto costa una stampa', 'What one print costs')}</h3><p class="meta">${L('Carta e nastro, o inchiostro. Lascia vuoto per non contarla. Vale solo per i conti su questo PC.', 'Paper and ribbon, or ink. Leave empty not to count it. Only used for the figures on this PC.')}</p>
      <div class="fields">${[...prs].map(([k, n]) => `<label class="field">${esc(n)} (€) <input type="text" inputmode="decimal" data-cost="${esc(k)}" value="${have[k] ? (have[k] / 100).toLocaleString(LOC, { maximumFractionDigits: 3 }) : ''}" placeholder="${L('es. 0,12', 'e.g. 0.12')}"></label>`).join('')}</div>
      <div class="actions"><button class="btn" value="">${L('Annulla', 'Cancel')}</button><button class="btn p" value="ok">${L('Salva', 'Save')}</button></div>`);
    if (!r) return;
    const next = { ...have }; let wrong = false;
    for (const [k, v] of [...document.querySelectorAll('#dlg [data-cost]')].map((i) => [i.dataset.cost, i.value])) { const n = parseFloat(v.trim().replace(',', '.')); if (!v.trim()) delete next[k]; else if (n >= 0 && n < 1000) next[k] = Math.round(n * 1e5) / 1e3; else wrong = true; }
    if (wrong) toast(L('Un prezzo non è un numero: non l\'ho cambiato', 'One price is not a number: left as it was'), true);
    localStorage.setItem('lanusb-print-costs', JSON.stringify(next)); if (data) paint();
  };
  $('#us-csv').onclick = () => {
    // «;» e BOM: Excel italiano lo apre già in colonne. Una formula in un
    // nome non deve partire.
    const cell = (v) => { v = String(v); if (/^[=+\-@\t\r]/.test(v)) v = "'" + v; return `"${v.replace(/"/g, '""')}"`; };
    const head = L('giorno;dispositivo;pc;collegamenti;secondi in USB fisico;stampe;scansioni;falliti', 'day;device;pc;connections;physical USB seconds;prints;scans;failed');
    const csv = '\ufeff' + [head, ...data.rows.map((r) => [r.day, cell(r.device), cell(r.client), r.uses, r.secs, r.prints, r.scans, r.failed].join(';'))].join('\r\n');
    const u = URL.createObjectURL(new Blob([csv], { type: 'text/csv' }));
    downloadUrl(u, `LanUSB ${data.from} ${data.to}.csv`);
    setTimeout(() => URL.revokeObjectURL(u), 60000);
  };
  await load();
  every(60000, () => { if (!document.hidden && !only) load().catch(() => {}); });
}
// Fondo scala tondo, con la metà tonda anche lei.
function niceMax(v, unit) {
  const x = Math.max(v / unit, unit === 1 ? 2 : 0.2), p = 10 ** Math.floor(Math.log10(x));
  return [1, 2, 4, 6, 8, 10].map((k) => k * p).find((k) => k >= x) * unit;
}

// ------------------------------------------------------------ quando collegare un preferito

const DAYS = () => WEEK('narrow');
const hm = (m) => `${String(Math.floor(m / 60)).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`;
/** `short`: sul pulsante della scheda, dove c'è poco posto. */
function favWhen(f, short) {
  if (!f) return '';
  if (short && f.when === 'program') return L(`con ${f.program}`, `with ${f.program}`);
  if (short && f.when === 'stream') return L('streaming', 'streaming');
  if (f.when === 'stream') return L('durante lo streaming', 'while streaming');
  if (f.when === 'program') return L(`con «${f.program}» aperto`, `while “${f.program}” is open`);
  if (f.when === 'hours' && f.hours) return `${hm(f.hours.from)}–${hm(f.hours.to)}`;
  return L('sempre', 'always');
}

async function whenDialog(d) {
  const f = favOf(d) || {}, h = f.hours || { from: 510, to: 1080, days: 31 };
  const cur = f.key ? f.when || 'always' : d.usage === 'long_jobs' || d.kind === 'license' ? 'program' : 'always';
  const opt = (v, t, s, extra = '') => `<label class="opt"><input type="radio" name="when" value="${v}" ${cur === v ? 'checked' : ''}><span><b>${t}</b><small>${s}</small>${extra}</span></label>`;
  let prog = f.program || '';
  const v = await dialog(`<h2>${L('Collega da solo', 'Connect automatically')}</h2><p class="meta">${esc(d.name)} → ${esc(S.me.name)}, ${L('in USB fisico', 'as physical USB')}</p>
    <div class="opts">${opt('always', L('Sempre', 'Always'), L('A ogni accesso, e di nuovo se cade.', 'At every sign-in, and again if it drops.'))}
      ${opt('program', L('Quando apro un programma', 'When I open a program'), L('Il dispositivo arriva quando lo apri e torna libero per gli altri quando lo chiudi.', 'The device arrives when you open it and is free for others when you close it.'), `<div class="sub-o"><input type="text" id="wh-prog" value="${esc(prog)}" placeholder="${L('Nome del programma, es. lightburn', 'Program name, e.g. lightburn')}" list="wh-list" autocomplete="off"><datalist id="wh-list"></datalist><div class="chips" id="wh-run"></div></div>`)}
      ${opt('hours', L('In certi orari', 'At certain times'), L('Per esempio solo in orario di lavoro.', 'For example only in working hours.'), `<div class="sub-o"><input type="time" id="wh-a" value="${hm(h.from)}"> – <input type="time" id="wh-b" value="${hm(h.to)}"><div class="days">${DAYS().map((n, i) => `<label><input type="checkbox" data-day="${i}" ${h.days & (1 << i) ? 'checked' : ''}><span>${n}</span></label>`).join('')}</div></div>`)}
      ${opt('stream', L('Durante lo streaming di giochi', 'While streaming games'), L('Con Sunshine, Apollo o Parsec: volanti e controller.', 'With Sunshine, Apollo or Parsec: wheels and controllers.'))}</div>
    <div class="dlg-actions">${f.key ? `<button class="btn danger" value="off" style="margin-right:auto">${L('Non collegare più da solo', 'Stop connecting')}</button>` : ''}<button class="btn" value="">${L('Annulla', 'Cancel')}</button><button class="btn p" value="ok" id="wh-ok">${L('Salva', 'Save')}</button></div>`, { onOpen: (dl) => {
    const lay = () => { const w = dl.querySelector('[name=when]:checked'); dl.querySelectorAll('.opt').forEach((o) => o.classList.toggle('on', o.contains(w))); $('#wh-ok').disabled = w && w.value === 'program' && !$('#wh-prog').value.trim(); };
    dl.querySelectorAll('[name=when]').forEach((r) => (r.onchange = lay));
    $('#wh-prog').oninput = lay;
    $('#wh-prog').onfocus = () => { dl.querySelector('[value=program]').checked = true; lay(); };
    lay();
    call('/api/running-programs').then((l) => {
      if (!$('#wh-run')) return;
      $('#wh-list').innerHTML = l.map((n) => `<option value="${esc(n)}">`).join('');
      $('#wh-run').innerHTML = l.length ? `<small>${L('Aperti adesso:', 'Open now:')}</small> ` + l.slice(0, 14).map((n) => `<button type="button" class="chip" data-p="${esc(n)}">${esc(n)}</button>`).join('') : '';
      $('#wh-run').querySelectorAll('[data-p]').forEach((b) => (b.onclick = () => { $('#wh-prog').value = b.dataset.p; dl.querySelector('[value=program]').checked = true; lay(); }));
    }).catch(() => {});
    dl.addEventListener('close', () => { S.whenForm = { when: (dl.querySelector('[name=when]:checked') || {}).value, prog: $('#wh-prog').value, a: $('#wh-a').value, b: $('#wh-b').value, days: [...dl.querySelectorAll('[data-day]:checked')].reduce((n, x) => n | (1 << +x.dataset.day), 0) }; }, { once: true, capture: true });
  } });
  const w = S.whenForm;
  if (v === 'off') return act(() => call('/api/favorites', { method: 'POST', json: { key: d.key, name: d.name, on: false } }), L(`${d.name} non si collega più da solo`, `${d.name} no longer connects by itself`));
  if (v !== 'ok' || !w) return;
  const json = { key: d.key, name: d.name, on: true }, mins = (t) => { const [a, b] = t.split(':'); return +a * 60 + +b; };
  if (w.when === 'stream') json.stream = true;
  if (w.when === 'program') { if (!w.prog.trim()) return; json.program = w.prog.trim(); }
  if (w.when === 'hours') { if (!w.a || !w.b || !w.days) return toast(L('Scegli orario e giorni.', 'Choose times and days.'), true); json.hours = { from: mins(w.a), to: mins(w.b), days: w.days }; }
  await act(() => call('/api/favorites', { method: 'POST', json }), L(`${d.name}: si collega ${favWhen({ when: w.when, program: w.prog, hours: json.hours })}`, `${d.name}: connects ${favWhen({ when: w.when, program: w.prog, hours: json.hours })}`));
}

// ------------------------------------------------------------ ricerca veloce (Ctrl+K)

const plain = (s) => String(s).toLowerCase().normalize('NFD').replace(/[\u0300-\u036f]/g, '');
// Tutte le parole devono esserci; vale di più l'inizio del nome.
function score(words, name, more) {
  const n = plain(name), all = n + ' ' + plain(more || '');
  let s = 0;
  for (const w of words) { const i = n.indexOf(w); if (i === 0) s += 9; else if (i > 0) s += n[i - 1] === ' ' ? 6 : 3; else if (all.includes(w)) s += 1; else return 0; }
  return s;
}

function paletteItems() {
  const out = [], page = (icon, name, more, hash) => out.push({ icon, name, more, hint: L('Pagina', 'Page'), run: () => { location.hash = hash; } });
  for (const d of S.devices || []) {
    const sv = servicesOf(d), using = (S.uses || []).some((u) => u.key === d.key), more = `${kindText(d) || ''} ${d.vendor || ''} ${d.product || ''}`;
    const a = (icon, verb, act_, w) => out.push({ icon, name: `${verb} ${d.name}`, more: more + ' ' + w, hint: L('Dispositivo', 'Device'), dev: 1, run: () => deviceAction(act_, d.key) });
    if (sv.includes('video')) a('📷', L('Guarda live', 'Watch live'), 'watch', 'webcam video cam');
    if (sv.includes('print')) a('🖨️', L('Stampa con', 'Print with'), 'print', 'foto fototessera photo');
    if (sv.includes('scan')) a('📄', L('Scansiona con', 'Scan with'), 'scan', 'pdf fotocopia copy');
    if (sv.includes('audio')) a('🎙️', L('Ascolta', 'Listen to'), 'listen', 'microfono microphone');
    if (sv.includes('files')) a('💾', L('Apri i file di', 'Open the files of'), 'files', 'disco chiavetta disk');
    if (sv.includes('files')) out.push({ icon: '🛟', name: `${L('Copia di sicurezza su', 'Back up to')} ${d.name}`, more: more + ' backup salva cartella', hint: L('Dispositivo', 'Device'), dev: 1, run: async () => { const i = await srv(`/devices/${enc(d.key)}/storage?client=${enc(S.me.name)}`); await backupDialog(d, 0, i.volumes[0]); } });
    if (sv.includes('files') && (S.features || []).includes('disktest')) out.push({ icon: '⏱️', name: `${L('Prova la velocità di', 'Test the speed of')} ${d.name}`, more: more + ' ' + L('chiavetta falsa capacità lenta', 'fake drive capacity slow'), hint: L('Dispositivo', 'Device'), dev: 1, run: async () => { const x = await act(() => srv(`/devices/${enc(d.key)}/storage?client=${enc(S.me.name)}`, { fresh: true })); if (x && x.volumes.length) diskTestDialog(d, 0, x.volumes[0]); } });
    if (sv.includes('files')) out.push({ icon: '📥', name: `${L('Importa foto da', 'Import photos from')} ${d.name}`, more: more + ' ' + L('scheda sd copia', 'sd card copy'), hint: L('Dispositivo', 'Device'), dev: 1, run: () => importDialog(d) });
    a(using ? '⏏️' : '🔌', using ? L('Rilascia', 'Release') : L('Usa in USB fisico', 'Use as physical USB'), using ? 'release' : 'use', L('collega connetti', 'connect'));
    if (d.online && (S.features || []).includes('restart')) a('🔁', L('Riavvia', 'Restart'), 'restart', L('stacca riattacca cavo bloccato incantato', 'unplug replug cable stuck'));
    a('⚙️', L('Impostazioni di', 'Settings of'), 'settings', '');
  }
  page('🖥️', L('Dispositivi', 'Devices'), 'usb', '#/dispositivi');
  page('🎬', L('Regia: tutte le webcam', 'Control room: all webcams'), 'live video', '#/regia');
  page('📸', L('Cabina foto', 'Photo booth'), L('photobooth strisce festa eventi matrimonio conto alla rovescia webcam stampa', 'photobooth strips party event wedding countdown webcam print'), '#/cabina');
  page('🖼️', 'LanChoice', L('eventi foto tablet studio scegliere consegna cresima matrimonio listino cartella rete nas cliente', 'events photos tablet studio choose hand over confirmation wedding price list network folder nas customer'), '#/lanchoice');
  page('📷', L('Clienti con il telefono', 'Customers with a phone'), L('qr foto negozio ricevere mandare banco cartello', 'qr photos shop receive send counter sign'), '#/clienti');
  page('🏷️', L('Etichette', 'Labels'), L('codici a barre qr ean prezzi scaffali spedizioni zebra dymo brother csv excel', 'barcode qr ean prices shelves shipping zebra dymo brother csv excel'), '#/etichette');
  page('🧩', L('Programmi remoti', 'Remote programs'), 'app', '#/programmi');
  page('➤', L('Invia a un PC', 'Send to a PC'), L('file testo link condivisi', 'files text link shared'), '#/condivisi');
  page('📈', L('Statistiche', 'Statistics'), L('uso ore conteggi', 'usage hours counts'), '#/statistiche');
  if (S.current) page('✨', L('Strumenti', 'Tools'), L('tutte le funzioni cosa posso fare', 'all functions what can I do'), '#/strumenti');
  if (S.current) page('📸', L('Scatto in studio', 'Studio shooting'), L('fotocamera collegata tethering reflex nikon canon sala di posa', 'tethered shooting camera dslr nikon canon'), '#/scatto');
  if (S.current) page('🔁', L('Ristampa', 'Reprint'), L('rifare stampa ancora copie ultime stampe', 'print again copies last prints'), '#/attivita/ristampa');
  page('📋', L('Attività e code', 'Activity and queues'), L('stampe registro', 'prints log'), '#/attivita');
  page('🌐', 'Internet', L('rete wifi', 'network wifi'), '#/rete');
  page('🗄️', 'Server', L('abbina cerca', 'pair find'), '#/principali');
  if (S.local) page('📱', L('Client e telefoni', 'Clients and phones'), 'qr tablet', '#/postazioni');
  page('🩺', L('Diagnostica', 'Diagnostics'), L('problemi ripara log', 'problems repair log'), '#/diagnostica');
  page('⚙️', L('Impostazioni', 'Settings'), L('tema lingua avvio scorciatoie', 'theme language startup shortcuts'), '#/impostazioni');
  if (S.current) out.push({ icon: '⚡', name: L('Prova la rete', 'Test the network'), more: L('velocità ritardo ping', 'speed latency ping'), hint: L('Azione', 'Action'), run: netTestDialog });
  out.push({ icon: '⌨️', name: L('Prova tastiera, mouse e lettore', 'Test keyboard, mouse and reader'), more: L('tasti hz frequenza doppio clic codici a barre scanner barcode', 'keys hz polling rate double click bar code scanner'), hint: L('Strumento', 'Tool'), run: inputDialog });
  out.push({ icon: '🎮', name: L('Prova un controller', 'Test a controller'), more: L('gamepad joystick levette vibrazione deriva', 'gamepad joystick sticks rumble drift'), hint: L('Strumento', 'Tool'), run: padDialog });
  out.push({ icon: '⌨️', name: L('Console seriale', 'Serial console'), more: L('com arduino esp32 stampante 3d gcode terminale', 'com arduino esp32 3d printer gcode terminal'), hint: L('Strumento', 'Tool'), run: () => serialDialog(null) });
  if (S.current) page('📋', L('Appunti condivisi', 'Shared clipboard'), L('copia incolla sincronizza ctrl+c', 'copy paste sync ctrl+c'), '#/condivisi/appunti');
  if (S.current) page('📱', L('Programmi sul telefono', 'Programs on the phone'), L('trasmetti finestra schermo guardare tablet osservare', 'cast window screen watch tablet view'), '#/trasmetti');
  if (S.current) page('🖱️', L('Un mouse e una tastiera per più PC', 'One mouse and keyboard for several PCs'), L('mouse tastiera condivisi kvm bordo schermo comandare', 'shared mouse keyboard kvm screen edge control'), '#/mouse');
  out.push({ icon: '⏏️', name: L('Scollega tutto da questo PC', 'Disconnect everything from this PC'), more: L('rilascia', 'release'), hint: L('Azione', 'Action'), run: () => act(() => call('/api/disconnect-all', { method: 'POST' }), L('Scollegato tutto', 'Everything disconnected')).then(() => route()) });
  return out;
}

async function palette() {
  if (!S.devices.length && S.current) S.devices = await srv('/devices').catch(() => []);
  const items = paletteItems();
  let recent = [];
  try { recent = JSON.parse(localStorage.getItem('palette') || '[]'); } catch (_) {}
  let sel = 0, list = [], chosen = null;
  await dialog(`<input type="search" id="pl-q" placeholder="${L('Cerca un dispositivo, una pagina, un\'azione…', 'Search a device, a page, an action…')}" autocomplete="off" spellcheck="false" role="combobox" aria-expanded="true" aria-controls="pl-l"><div class="pl-l" id="pl-l" role="listbox"></div><p class="pl-h meta"><kbd>↑</kbd><kbd>↓</kbd> ${L('scegli', 'choose')} · <kbd>${L('Invio', 'Enter')}</kbd> ${L('apri', 'open')} · <kbd>Esc</kbd> ${L('chiudi', 'close')}</p>`, { cls: 'palette', onOpen: () => {
    const q = $('#pl-q'), box = $('#pl-l');
    const go = (i) => { chosen = list[i]; closeDialog('ok'); };
    const mark = () => box.querySelectorAll('button').forEach((b, i) => { b.classList.toggle('on', i === sel); b.setAttribute('aria-selected', i === sel); if (i === sel) b.scrollIntoView({ block: 'nearest' }); });
    const draw = () => {
      const w = plain(q.value).split(/\s+/).filter(Boolean);
      list = w.length ? items.map((it) => ({ it, s: score(w, it.name, it.more) })).filter((x) => x.s).sort((a, b) => b.s - a.s).map((x) => x.it).slice(0, 12)
        : [...recent.map((n) => items.find((i) => i.name === n)).filter(Boolean), ...items.filter((i) => !recent.includes(i.name) && !i.dev)].slice(0, 12);
      sel = 0;
      box.innerHTML = list.length ? list.map((it) => `<button type="button" role="option"><span>${it.icon}</span><b>${esc(it.name)}</b><small>${it.hint}</small></button>`).join('') : `<p class="meta">${L('Nessun risultato.', 'No results.')}</p>`;
      box.querySelectorAll('button').forEach((b, i) => { b.onclick = () => go(i); b.onpointermove = () => { if (sel !== i) { sel = i; mark(); } }; });
      mark();
    };
    q.oninput = draw;
    q.onkeydown = (e) => {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); sel = (sel + (e.key === 'ArrowDown' ? 1 : -1) + list.length) % Math.max(1, list.length); mark(); }
      else if (e.key === 'Enter') { e.preventDefault(); if (list[sel]) go(sel); }
    };
    draw();
    q.focus();
  } });
  if (!chosen) return;
  try { localStorage.setItem('palette', JSON.stringify([chosen.name, ...recent.filter((n) => n !== chosen.name)].slice(0, 5))); } catch (_) {}
  chosen.run();
}

document.addEventListener('keydown', (e) => {
  if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || e.key.toLowerCase() !== 'k') return;
  // Dentro un programma remoto i tasti sono suoi.
  if ((S.viewer && S.viewer.input) || document.body.classList.contains('float') || $('#dlg').open) return;
  e.preventDefault();
  palette();
});

// ---------------------------------------------------------------- time-lapse
function lapsePlan() {
  const every = [[1, '1 s'], [2, '2 s'], [5, '5 s'], [10, '10 s'], [30, '30 s'], [60, L('1 minuto', '1 minute')], [300, L('5 minuti', '5 minutes')]];
  const stop = [[0, L('quando la fermo io', 'when I stop it')], [60, L('dopo 1 ora', 'after 1 hour')], [240, L('dopo 4 ore', 'after 4 hours')], [480, L('dopo 8 ore', 'after 8 hours')], [1440, L('dopo 24 ore', 'after 24 hours')], [4320, L('dopo 3 giorni', 'after 3 days')]];
  const opts = (l, v) => l.map(([k, t]) => `<option value="${k}"${k === v ? ' selected' : ''}>${t}</option>`).join('');
  let out = null;
  return dialogOver(`<h3>${L('Time-lapse', 'Time-lapse')}</h3>
    <div class="grid2"><label class="field"><span>${L('Un’immagine ogni', 'One image every')}</span><select id="lp-every">${opts(every, 5)}</select></label>
    <label class="field"><span>${L('Si ferma', 'It stops')}</span><select id="lp-stop">${opts(stop, 0)}</select></label></div>
    <p id="lp-sum"></p>`, L('Comincia', 'Start'), (box) => {
    const draw = () => { const e = +$('#lp-every', box).value; const m = +$('#lp-stop', box).value || 60; const s = m * 60 / e / 30; $('#lp-sum', box).textContent = L(`${m >= 1440 ? m / 1440 + ' giorni' : m / 60 === 1 ? '1 ora' : m / 60 + ' ore'} di lavoro ${m === 60 ? 'diventa' : 'diventano'} ${s < 60 ? Math.round(s) + ' secondi' : clock(s)} di video.`, `${m >= 1440 ? L(`${m / 1440} giorni`, `${m / 1440} days`) : m / 60 === 1 ? L('1 ora', '1 hour') : L(`${m / 60} ore`, `${m / 60} hours`)} of work ${m === 60 ? L('diventa', 'becomes') : L('diventano', 'become')} ${s < 60 ? L(`${Math.round(s)} secondi`, `${Math.round(s)} seconds`) : clock(s)} of video.`); out = { every: e, minutes: +$('#lp-stop', box).value }; };
    box.oninput = draw; draw();
  }).then((ok) => (ok ? out : null));
}
/** Quando registrare i movimenti: { motion, minutes }, o `null`. */
function motionPlan() {
  const lev = [[1, L('Bassa: persone vicine', 'Low: people nearby')], [2, L('Normale', 'Normal')], [3, L('Alta: anche cose piccole o lontane', 'High: small or distant things too')]], stop = [[0, L('quando la fermo io', 'when I stop it')], [60, L('dopo 1 ora', 'after 1 hour')], [480, L('dopo 8 ore', 'after 8 hours')], [720, L('dopo 12 ore', 'after 12 hours')], [1440, L('dopo 24 ore', 'after 24 hours')], [4320, L('dopo 3 giorni', 'after 3 days')]];
  const opts = (l, v) => l.map(([k, t]) => `<option value="${k}"${k === v ? ' selected' : ''}>${t}</option>`).join(''); let out = null;
  return dialogOver(`<h3>${L('Registra solo i movimenti', 'Record only movement')}</h3><p>${L('Il server guarda la webcam e scrive soltanto quando qualcosa si muove, da 2 secondi prima a 5 dopo: una notte diventa un video di pochi minuti. Ti arriva anche una notifica.', 'The server watches the webcam and only writes when something moves, from 2 seconds before to 5 after: a night becomes a video of a few minutes. You also get a notification.')}</p>
    <div class="grid2"><label class="field"><span>${L('Sensibilità', 'Sensitivity')}</span><select id="mp-l">${opts(lev, 2)}</select></label><label class="field"><span>${L('Si ferma', 'It stops')}</span><select id="mp-s">${opts(stop, 0)}</select></label></div>
    <p class="meta">${L('Se nell\'inquadratura passano altre persone, avvisale con un cartello: riprenderle senza che lo sappiano può essere vietato.', 'If other people pass in front of it, tell them with a sign: filming them without their knowledge may be forbidden.')}</p>`, L('Comincia', 'Start'), (box) => { const g = () => { out = { motion: +$('#mp-l', box).value, minutes: +$('#mp-s', box).value }; }; box.oninput = g; g(); }).then((ok) => (ok ? out : null));
}
/** Una domanda sopra la finestra già aperta (la live non si ferma). */
function dialogOver(html, okText, onOpen) {
  return new Promise((done) => {
    const w = document.createElement('dialog'); w.className = 'over';
    w.innerHTML = `<form method="dialog">${html}<div class="dlg-actions"><button class="btn" type="button" data-no>${L('Annulla', 'Cancel')}</button><button class="btn p" data-ok>${okText}</button></div></form>`;
    document.body.append(w); let ok = false;
    w.querySelector('[data-no]').onclick = () => w.close();
    w.querySelector('form').onsubmit = () => { ok = true; };
    w.onclose = () => { w.remove(); done(ok); };
    w.showModal(); onOpen && onOpen(w);
  });
}

// ---------------------------------------------------------------- avvisi ad altri programmi
const HOOK_KINDS = () => [['job_done', L('Stampa o scansione finita', 'Print or scan done')], ['job_failed', L('Lavoro non riuscito', 'Job failed')], ['printer_alert', L('Problema della stampante (carta, inchiostro)', 'Printer problem (paper, ink)')], ['job_waiting_confirm', L('Aspetta l’originale sullo scanner', 'Waiting for the original on the scanner')],
  ['granted', L('Dispositivo preso', 'Device taken')], ['revoked', L('Dispositivo lasciato', 'Device released')], ['handoff_requested', L('Qualcuno chiede un dispositivo', 'Someone asks for a device')], ['guest', L('Un cliente manda o sceglie foto', 'A customer sends or chooses photos')], ['plugged', L('Collegato al server', 'Plugged into the server')], ['unplugged', L('Staccato dal server', 'Unplugged from the server')], ['motion', L('Movimento davanti a una webcam', 'Movement in front of a webcam')]];
function hooksBox(box, list, loc) {
  const host = (u) => { try { return new URL(u).hostname; } catch (e) { return u; } };
  const names = (h) => HOOK_KINDS().filter(([k]) => h.on.includes(k)).map(([, t]) => t.toLowerCase()).join(', ');
  const save = async (next, ok) => { if (await act(() => loc('/admin', { method: 'PUT', json: { only_hooks: true, hooks: next } }).then(() => true), ok)) { list = next; draw(); return true; } return false; };
  function draw() {
    box.innerHTML = `<p class="meta">${L('Quando succede qualcosa il server chiama un indirizzo web: Home Assistant, ntfy, Telegram, Discord, Slack, Node-RED o un tuo programma.', 'When something happens the server calls a web address: Home Assistant, ntfy, Telegram, Discord, Slack, Node-RED or your own program.')}</p>
      ${list.map((h, i) => `<div class="hook"><label class="sw"><input type="checkbox" role="switch" data-on="${i}"${h.active ? ' checked' : ''} aria-label="${esc(host(h.url))}"><i aria-hidden="true"></i></label><div><b>${esc(host(h.url))}</b><div class="meta">${esc(names(h))}</div></div><button class="btn" type="button" data-edit="${i}">${L('Modifica', 'Edit')}</button><button class="btn" type="button" data-rm="${i}" aria-label="${L('Elimina', 'Delete')}">×</button></div>`).join('')}
      <div class="btns"><button class="btn" type="button" data-new>${L('Aggiungi un avviso…', 'Add an alert…')}</button></div>`;
    box.querySelectorAll('[data-on]').forEach((c) => { c.onchange = () => save(list.map((h, i) => (i === +c.dataset.on ? { ...h, active: c.checked } : h))); });
    box.querySelectorAll('[data-rm]').forEach((b) => { b.onclick = async () => { if ((await sure(L('Eliminare questo avviso?', 'Delete this alert?')))) save(list.filter((h, i) => i !== +b.dataset.rm)); }; });
    box.querySelectorAll('[data-edit]').forEach((b) => { b.onclick = () => edit(+b.dataset.edit); });
    box.querySelector('[data-new]').onclick = () => edit(-1);
  }
  async function edit(i) {
    const h = list[i] || { url: '', on: ['job_done', 'job_failed', 'printer_alert'], device: '', active: true };
    const devs = (((await loc('/devices').catch(() => null)) || {}).devices || []).map((d) => [d.key, d.name]);
    let out = null;
    const read = (w) => ({ ...h, url: $('#hk-url', w).value.trim(), device: $('#hk-dev', w).value, on: [...w.querySelectorAll('[data-k]')].filter((c) => c.checked).map((c) => c.dataset.k) });
    const ok = await dialogOver(`<h3>${L('Avviso a un altro programma', 'Alert to another program')}</h3>
      <label class="field"><span>${L('Indirizzo web da chiamare', 'Web address to call')}</span><input id="hk-url" type="url" spellcheck="false" value="${esc(h.url)}" placeholder="https://ntfy.sh/${L('nome-scelto-da-te', 'a-name-you-choose')}"></label>
      <details class="sub-set"><summary>${L('Dove trovo l’indirizzo?', 'Where do I find the address?')}</summary><ul class="meta">
        <li><b>ntfy</b>: ${L('la via più semplice per avere gli avvisi sul telefono. Installa l’app ntfy, iscriviti a un nome difficile da indovinare e scrivi qui', 'the easiest way to get alerts on the phone. Install the ntfy app, subscribe to a name hard to guess and write here')} <code>https://ntfy.sh/${L('quel-nome', 'that-name')}</code></li>
        <li><b>Home Assistant</b>: ${L('automazione con attivazione «Webhook»', 'automation with a “Webhook” trigger')}: <code>http://…:8123/api/webhook/…</code></li>
        <li><b>Telegram</b>: <code>https://api.telegram.org/bot…/sendMessage?chat_id=…</code></li>
        <li><b>Discord, Slack</b>: ${L('crea un «webhook» nelle impostazioni del canale e incolla l’indirizzo', 'create a “webhook” in the channel settings and paste the address')}</li></ul></details>
      <label class="field"><span>${L('Dispositivo', 'Device')}</span><select id="hk-dev"><option value="">${L('Tutti', 'All')}</option>${devs.map(([k, n]) => `<option value="${esc(k)}"${k === h.device ? ' selected' : ''}>${esc(n)}</option>`).join('')}</select></label>
      <div class="hk-kinds">${HOOK_KINDS().map(([k, t]) => `<label class="check"><input type="checkbox" data-k="${k}"${h.on.includes(k) ? ' checked' : ''}> ${t}</label>`).join('')}</div>
      <div class="btns"><button class="btn" type="button" id="hk-test">${L('Manda un avviso di prova', 'Send a test alert')}</button></div><p class="meta" id="hk-msg" role="status">${L('I messaggi contengono il nome del dispositivo e del PC: vanno al sito che scegli tu.', 'Messages contain the device and PC names: they go to the site you choose.')}</p>`, L('Salva', 'Save'), (w) => {
      const upd = () => { out = read(w); w.querySelector('[data-ok]').disabled = !out.url || !out.on.length; }; w.oninput = upd; upd();
      $('#hk-test', w).onclick = async () => { const m = $('#hk-msg', w); m.textContent = L('Invio…', 'Sending…'); try { await loc('/admin/hook-test', { method: 'POST', json: read(w) }); m.textContent = L('Arrivato: controlla dall’altra parte.', 'Delivered: check on the other side.'); } catch (e) { m.textContent = L('Non riuscito: ', 'Failed: ') + e.message; } };
    });
    if (ok && out) save(i < 0 ? [...list, out] : list.map((x, k) => (k === i ? out : x)), L('Avviso salvato', 'Alert saved'));
  }
  draw();
}

// ---------------------------------------------------------------- «Invia a» dal menu dei file
async function pageSendFiles(main, id, alive) {
  if (!(await ensureConnected())) return needServer(main);
  const head = `<div class="head"><div><h1>${L('Invia a un altro PC', 'Send to another PC')}</h1></div></div>`;
  const info = await call(`/api/stage/${enc(id)}`, { fresh: true }).catch(() => null);
  if (!info) { main.innerHTML = `${head}<p>${L('File non più disponibili: sceglili di nuovo.', 'Files no longer available: choose them again.')}</p>`; return; }
  if (!(await features()).includes('post')) { main.innerHTML = `${head}<div class="notice">${L('Il server è di una versione che non sa ancora consegnare file tra PC: aggiornalo alla 0.4.4.', 'The server version cannot deliver files between PCs yet: update it to 0.4.4.')}</div>`; return; }
  const files = info.files, total = files.reduce((n, f) => n + f.size, 0), picked = new Set(); let people = [], busy = false;
  main.innerHTML = `${head}<section class="card send"><ul class="sf-files">${files.slice(0, 6).map((f) => `<li><span class="mi">${fileIcon(f.name)}</span><b>${esc(f.name)}</b><span class="meta">${size(f.size)}</span></li>`).join('')}</ul>
    ${files.length > 6 ? `<p class="meta">${L(`e altri ${files.length - 6} file`, `and ${files.length - 6} more files`)} · ${size(total)}</p>` : ''}
    <h2>${L('A chi?', 'To whom?')}</h2><div class="people" id="sf-people"></div>
    <div class="bar" id="sf-bar" hidden><i style="width:0%"></i></div><p class="meta" id="sf-msg" role="status"></p>
    <div class="actions"><button class="btn p" type="button" id="sf-go" disabled>${files.length > 1 ? L(`Invia ${files.length} file`, `Send ${files.length} files`) : L('Invia', 'Send')}</button></div></section>`;
  const go = $('#sf-go'), msg = $('#sf-msg');
  const paint = () => {
    $('#sf-people').innerHTML = people.map((p) => `<span class="person${picked.has(p.name) ? ' on' : ''}"><button type="button" data-to="${esc(p.name)}" aria-pressed="${picked.has(p.name)}"><i class="dot ${p.online ? 'on' : ''}"></i>${esc(p.name)}<small>${p.online ? L('acceso', 'on') : L('lo riceve quando si accende', 'gets it when it turns on')}</small></button></span>`).join('') || `<span class="meta">${L('Nessun altro PC abbinato a questo server.', 'No other PC paired with this server.')}</span>`;
    $('#sf-people').querySelectorAll('[data-to]').forEach((b) => { b.onclick = () => { const n = b.dataset.to; if (busy) return; picked.has(n) ? picked.delete(n) : picked.add(n); paint(); }; });
    go.disabled = busy || !picked.size;
  };
  const load = async () => { const r = await srv(`/post?client=${enc(S.me.name)}`, { fresh: true }).catch(() => null); if (!r || !alive() || busy) return; people = r.people; if (people.length === 1) picked.add(people[0].name); paint(); };
  await load(); every(5000, load);
  go.onclick = async () => {
    busy = true; paint(); const bar = $('#sf-bar'); bar.hidden = false; const t0 = performance.now();
    const t = setInterval(async () => { const r = await call(`/api/stage/${enc(id)}`, { fresh: true }).catch(() => null); if (!r || !busy || !alive()) return; bar.firstElementChild.style.width = `${(r.sent / Math.max(1, total) * 100).toFixed(1)}%`; msg.textContent = `${size(r.sent)} / ${size(total)} · ${size(r.sent / Math.max(0.3, (performance.now() - t0) / 1000))}/s`; }, 400);
    try {
      await call(`/api/stage/${enc(id)}/post`, { method: 'POST', json: { to: [...picked] } });
      busy = false; bar.firstElementChild.style.width = '100%'; fly(go); go.hidden = true;
      msg.innerHTML = `<b class="okk">✓ ${L(`Mandato a ${esc([...picked].join(', '))}`, `Sent to ${esc([...picked].join(', '))}`)}</b> ${L('Questa finestra si può chiudere.', 'You can close this window.')}`;
    } catch (e) { busy = false; paint(); bar.hidden = true; msg.innerHTML = `<span class="bad">${esc(e.message)}</span>`; } finally { clearInterval(t); }
  };
}
