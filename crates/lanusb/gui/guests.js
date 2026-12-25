// LanUSB: clienti con il telefono. Un QR sul banco per ricevere le foto da
// stampare, o per far vedere, scegliere e scaricare quelle pronte.
'use strict';

const gbUrl = (id, name, who, x = '') => `/api/p/s/guests/${id}/file/${enc(name)}?who=${who || ''}${x}`;

/** QR come SVG, con il margine che serve ai lettori. */
function qrSvg(q) {
  if (!q) return '';
  let p = ''; for (let y = 0; y < q.n; y++) for (let x = 0; x < q.n; x++) if (q.bits[y * q.n + x] === '1') p += `M${x + 4} ${y + 4}h1v1h-1z`;
  return `<svg class="gb-qr" viewBox="0 0 ${q.n + 8} ${q.n + 8}" shape-rendering="crispEdges" role="img" aria-label="QR"><path fill="#fff" d="M0 0h${q.n + 8}v${q.n + 8}H0z"/><path d="${p}"/></svg>`;
}

/** Manda dei file (File, o { name, get }) a un collegamento da consegnare. */
async function giveFiles(id, files, bar) {
  for (const [i, f] of files.entries()) {
    bar(L(`Copio ${i + 1} di ${files.length}…`, `Copying ${i + 1} of ${files.length}…`));
    const b = f.get ? await f.get() : f, u = `/api/p/s/guests/${id}/put/${enc(f.name)}`;
    for (let off = 0, tries = 0; ;) {
      const r = await fetch(`${u}?offset=${off}&total=${b.size}`, { method: 'PUT', body: b.slice(off, off + (16 << 20)), headers: { 'content-type': 'application/octet-stream' }, credentials: 'same-origin' }).catch(() => null);
      if (r && (r.ok || r.status === 409)) { const j = await r.json(); off = j.size; tries = r.ok ? 0 : tries + 1; if (j.done) break; if (tries < 6) continue; }
      if (r && r.status < 500) throw new Error((await r.json().catch(() => ({}))).error || r.statusText);
      if (++tries > 6) throw new Error(L('la rete continua a cadere', 'the network keeps dropping'));
      await new Promise((ok) => setTimeout(ok, 1500 * tries)); off = await srv(`/guests/${id}/put/${enc(f.name)}`, { fresh: true }).then((j) => j.size, () => off);
    }
  }
  bar('');
}

/** «10×15 = 0,30» → { name, price in centesimi }, e il simbolo usato. */
function parseFormats(t) {
  let currency = '€';
  const formats = t.split('\n').map((l) => { const m = l.trim().match(/^(.+?)(?:\s*[=:;\t]\s*([€$£]|CHF)?\s*(\d+(?:[.,]\d{1,2})?)\s*([€$£]|CHF)?)?$/); if (!m) return null; if (m[2] || m[4]) currency = m[2] || m[4]; return { name: m[1].trim().slice(0, 40), price: m[3] ? Math.round(parseFloat(m[3].replace(',', '.')) * 100) : null }; }).filter(Boolean);
  return { formats, currency };
}
const money = (c, cur) => `${(c / 100).toLocaleString(LOC, { minimumFractionDigits: 2 })} ${cur || '€'}`;

/** Filigrana da ripetere sulla foto: un riquadro trasparente con la scritta in
 *  diagonale, chiara con l'ombra, che si legge su qualsiasi foto. */
function markOf(text) {
  const k = canvasOf(10, 10).getContext('2d'), F = '600 64px system-ui, "Segoe UI", sans-serif'; k.font = F;
  const w = Math.min(1100, k.measureText(text).width), a = Math.PI / 7, W = Math.ceil(Math.max(420, w * Math.cos(a) + 150)), H = Math.ceil(Math.max(300, w * Math.sin(a) + 150)), c = canvasOf(W * 2 > 2048 ? 2048 : W * 2, H), g = c.getContext('2d');
  g.font = F; g.textAlign = 'center'; g.textBaseline = 'middle'; g.fillStyle = 'rgba(255,255,255,.42)'; g.strokeStyle = 'rgba(0,0,0,.22)'; g.lineWidth = 3;
  // Una sì e una no, sfalsate; quelle a cavallo del bordo si disegnano due volte.
  for (const [x, y] of [[c.width / 4, H / 2], [c.width * 3 / 4, 0], [c.width * 3 / 4, H]]) { g.save(); g.translate(x, y); g.rotate(-a); g.strokeText(text, 0, 0, 1100); g.fillText(text, 0, 0, 1100); g.restore(); }
  return c.toDataURL('image/png').split(',')[1];
}

/** Domande per un collegamento nuovo, o per cambiare `was`; torna quello salvato, o `null`. */
async function newGuestLink(kind, was) {
  const give = kind === 'give', o = (v, t, on) => `<option value="${v}" ${on ? 'selected' : ''}>${t}</option>`; const keep = was && !['', 1, 3, 7, 30].includes(was.keep_days) ? was.keep_days : 0; let b = null;
  const list = was ? was.formats.map((f) => f.name + (f.price ? ` = ${(f.price / 100).toFixed(2).replace('.', DOT)}${was.currency && was.currency !== '€' ? ' ' + was.currency : ''}` : '')).join('\n') : localStorage.getItem('lanusb-gformats') || '';
  const ok = await dialog(`<h3>${was ? L('Modifica', 'Change') : give ? L('Consegna foto a un cliente', 'Hand photos to a customer') : L('Ricevi foto dai clienti', 'Receive photos from customers')}</h3>
    <p class="meta">${was ? L('Il QR e il cartello restano gli stessi. Chi ha la pagina aperta vede le novità entro pochi secondi; gli ordini già mandati tengono il loro prezzo.', 'The QR code and the sign stay the same. Anyone with the page open sees the changes within seconds; orders already sent keep their price.') : give ? L('Il cliente inquadra un QR, guarda le foto sul suo telefono e segna quelle che vuole.', 'The customer scans a QR code, looks at the photos on their phone and marks the ones they want.') : L('Il cliente inquadra un QR e manda le foto dal suo telefono, senza installare niente. Le trovi qui, divise per cliente.', 'The customer scans a QR code and sends photos from their phone, with nothing to install. You find them here, one group per customer.')}</p>
    <label class="field">${give ? L('Titolo (lo vede il cliente)', 'Title (the customer sees it)') : L('Nome del negozio o dell’evento', 'Name of the shop or event')} <input type="text" name="title" maxlength="80" value="${esc(was ? was.title : '')}" placeholder="${give ? L('Es. Battesimo di Anna', 'E.g. Anna’s christening') : L('Es. Stampa le tue foto', 'E.g. Print your photos')}"></label>
    <div class="fields"><label class="field">${L('Funziona per', 'Works for')} <select name="hours">${was ? o('keep', was.expires ? L('come adesso', 'as it is now') : L('sempre (cartello fisso)', 'always (fixed sign)'), true) : ''}${give || (was && !was.expires) ? '' : o('', L('sempre (cartello fisso)', 'always (fixed sign)'), !was)}${o(2, L('2 ore', '2 hours'))}${o(24, L('un giorno', 'one day'))}${o(168, L('una settimana', 'one week'), give && !was)}${o(720, L('un mese', 'one month'))}</select></label>
    ${give ? '' : `<label class="field">${L('Tieni le foto per', 'Keep photos for')} <select name="keep">${keep ? o(keep, L(`${keep} giorni`, `${keep} days`), true) : ''}${[[1, L('un giorno', 'one day')], [3, L('3 giorni', '3 days')], [7, L('una settimana', 'one week')], [30, L('un mese', 'one month')]].map(([d, t]) => o(d, t, d === (was ? was.keep_days : 7))).join('')}</select></label>`}</div>
    ${give ? `<label class="chk"><input type="checkbox" name="choose" ${!was || was.choose ? 'checked' : ''}> ${L('Può segnare le foto che vuole', 'Can mark the photos they want')}</label><label class="chk"><input type="checkbox" name="download" ${was && was.download ? 'checked' : ''}> ${L('Può scaricare gli originali (altrimenti vede solo anteprime piccole)', 'Can download the originals (otherwise only small previews)')}</label>
    <label class="field" data-mark>${L('Scritta sopra le anteprime, per esempio il nome del negozio (facoltativa)', 'Text over the previews, such as the shop’s name (optional)')} <input type="text" name="mark" maxlength="40" value="${esc(was ? was.mark_text || '' : localStorage.getItem('lanusb-gmark') || '')}"></label><p class="meta" data-mark>${L('Con la scritta il cliente può vederle a tutto schermo; senza, restano piccole. Uno screenshot non si può impedire: per questo sopra le anteprime compaiono anche il titolo, il nome del cliente e il numero d’ordine.', 'With the text the customer can view them full screen; without it they stay small. A screenshot cannot be prevented: that is why the previews also show the title, the customer’s name and the order number.')}</p>` : ''}
    <label class="field">${L('Formati da far scegliere, uno per riga, con il prezzo se vuoi (facoltativo)', 'Formats to choose from, one per line, with the price if you like (optional)')} <textarea name="formats" rows="3" spellcheck="false" placeholder="10×15 = 0,30&#10;13×18 = 0,60&#10;20×30">${esc(list)}</textarea></label>
    <p class="meta">${L('Lo apre solo chi inquadra il QR. Ognuno vede solo le sue cose.', 'Only people who scan the QR code can open it. Everyone sees only their own things.')}</p>
    <div class="actions"><button class="btn" value="">${L('Annulla', 'Cancel')}</button><button class="btn p" value="ok">${was ? L('Salva', 'Save') : L('Crea il QR', 'Create the QR code')}</button></div>`, { onOpen: (d) => { b = d; d.querySelector('[name=title]').focus(); const w = d.querySelector('[name=download]'); if (w) (w.onchange = () => d.querySelectorAll('[data-mark]').forEach((x) => (x.hidden = w.checked)))(); } });
  if (ok !== 'ok') return null;
  const v = (n) => b.querySelector(`[name=${n}]`), body = { kind, title: v('title').value, hours: +v('hours').value || null, keep_time: v('hours').value === 'keep', client: S.me.name, ...parseFormats(v('formats').value) };
  if (!was) localStorage.setItem('lanusb-gformats', v('formats').value);
  if (give) { body.choose = v('choose').checked; body.download = v('download').checked; const m = v('mark').value.trim(); body.mark_text = m; if (!was) localStorage.setItem('lanusb-gmark', m); if (m && !body.download && !(was && was.mark && was.mark_text === m)) body.mark = markOf(m); } else body.keep_days = +v('keep').value;
  return was ? act(() => srv('/guests/' + was.id, { method: 'PUT', json: body }), L('Salvato', 'Saved')) : act(() => srv('/guests', { method: 'POST', json: body }));
}

/** Dalla galleria: le foto scelte diventano un QR per il cliente. */
async function giveFromDisk(photos, o) {
  const l = await newGuestLink('give'); if (!l) return;
  try {
    await giveFiles(l.id, photos.map((f) => ({ name: isRaw(f.name) ? f.name.replace(/\.\w+$/, '.jpg') : f.name, get: async () => { if (f.file) return f.file; const r = await fetch(isRaw(f.name) ? o.thumb(f, 2) : o.url(f.name), { credentials: 'same-origin' }); if (!r.ok) throw new Error(`${f.name}: ${L('non leggibile', 'not readable')}`); return r.blob(); } })), o.bar);
  } catch (e) { srv('/guests/' + l.id, { method: 'DELETE' }).catch(() => {}); throw e; } finally { o.bar(''); }
  location.hash = '#/clienti';
}

/** Il QR che fa entrare un telefono in una rete Wi‑Fi. */
const wifiQr = (s, p) => { const x = (t) => t.replace(/([\\;,:"])/g, '\\$1'); return `WIFI:T:${p ? 'WPA' : 'nopass'};S:${x(s)};${p ? `P:${x(p)};` : ''};`; };

// Cartello A4 da mettere sul banco: titolo, QR, e se serve il Wi‑Fi.
async function guestSign(link, url, out, wifi) {
  let b; const at = url.replace(/\/c\/.*/, ''), keep = jsonOf('lanusb-wifi', {});
  const ok = wifi ? 'ok' : await dialog(`<h3>${L('Cartello da stampare', 'Sign to print')}</h3>${out ? `<p class="meta">${L('Funziona con la connessione del telefono, anche senza il tuo Wi‑Fi. Il QR resta valido finché tieni questo indirizzo:', 'It works with the phone’s own connection, even without your Wi‑Fi. The QR code stays valid as long as you keep this address:')} <b>${esc(at)}</b></p>` : `<p class="meta">${L('Il telefono del cliente deve stare sulla tua rete. Se vuoi, il cartello ha anche un QR che lo collega al Wi‑Fi: meglio quello per gli ospiti, se riesce a vedere il server.', 'The customer’s phone must be on your network. If you like, the sign also has a QR code that joins the Wi‑Fi: better the guest one, if it can see the server.')}</p>
    <p class="gb-warn">${L(`Il QR resta valido finché il server ha l’indirizzo <b>${esc(at.replace(/^https?:\/\//, ''))}</b>. Prima di stampare, nelle impostazioni del router riserva questo indirizzo al server (si chiama «prenotazione DHCP» o «IP fisso»): così non cambia più.`, `The QR code stays valid as long as the server has the address <b>${esc(at.replace(/^https?:\/\//, ''))}</b>. Before printing, reserve this address for the server in your router’s settings (it is called “DHCP reservation” or “static IP”), so it never changes.`)}</p>`}
    <div class="fields"${out ? ' hidden' : ''}><label class="field">${L('Nome del Wi‑Fi (facoltativo)', 'Wi‑Fi name (optional)')} <input type="text" name="ssid" maxlength="32" autocomplete="off" value="${esc(keep.s || '')}"></label><label class="field">${L('Password del Wi‑Fi', 'Wi‑Fi password')} <input type="text" name="psk" maxlength="63" autocomplete="off" value="${esc(keep.p || '')}"></label></div>
    <p class="meta"${out ? ' hidden' : ''}>${L('La password resta solo su questo PC, ma chi legge il cartello può usarla.', 'The password stays only on this PC, but anyone who reads the sign can use it.')}</p>
    <div class="actions"><button class="btn" value="">${L('Annulla', 'Cancel')}</button><button class="btn p" value="ok">${L('Crea il PDF', 'Create the PDF')}</button></div>`, { onOpen: (d) => { b = d; } });
  if (ok !== 'ok') return;
  const s = wifi ? wifi.s : b.querySelector('[name=ssid]').value.trim(), p = wifi ? wifi.p : b.querySelector('[name=psk]').value; if (!out && !wifi) localStorage.setItem('lanusb-wifi', JSON.stringify({ s, p }));
  const texts = [url, ...(s && !out ? [wifiQr(s, p)] : [])];
  const qr = await call('/api/qr', { method: 'POST', json: texts }), W = 1654, H = 2339, c = canvasOf(W, H), g = c.getContext('2d'), F = 'system-ui, "Segoe UI", sans-serif';
  g.fillStyle = '#fff'; g.fillRect(0, 0, W, H); g.fillStyle = '#005FB8'; g.fillRect(0, 0, W, 34); g.fillStyle = '#111'; g.textAlign = 'center';
  const text = (t, y, px, max, w = 700) => { const ws = t.split(' '); let ls; for (;; px -= 4) { g.font = `${w} ${px}px ${F}`; ls = ['']; for (const k of ws) { const n = (ls[ls.length - 1] + ' ' + k).trim(); if (g.measureText(n).width > max && ls[ls.length - 1]) ls.push(k); else ls[ls.length - 1] = n; } if ((ls.length <= 2 && ls.every((l) => g.measureText(l).width <= max)) || px < 30) break; } ls.forEach((l, i) => g.fillText(l, W / 2, y + i * px * 1.2)); return y + ls.length * px * 1.2; };
  const code = (q, x0, y0, side) => { const m = Math.floor(side / q.n), o = Math.round((side - m * q.n) / 2); for (let r = 0; r < q.n; r++) for (let k = 0; k < q.n; k++) if (q.bits[r * q.n + k] === '1') g.fillRect(x0 + o + k * m, y0 + o + r * m, m, m); };
  let y = text(link.title, 230, 120, W - 240); g.fillStyle = '#444';
  y = text(link.kind === 'take' ? L('Manda le foto dal tuo telefono', 'Send photos from your phone') : L('Guarda e scegli le tue foto', 'See and choose your photos'), y + 20, 62, W - 240, 500); g.fillStyle = '#111';
  if (qr[1]) {
    const side = 600, l = 170, r = W - 170 - side, t = y + 190, cap = (n, a, cx, yy) => { for (let z = 54; ; z -= 2) { g.font = `700 ${z}px ${F}`; if (z < 30 || g.measureText(`${n}. ${a}`).width <= side + 60) break; } g.fillText(`${n}. ${a}`, cx, yy); };
    cap(1, L('Entra nel Wi‑Fi', 'Join the Wi‑Fi'), l + side / 2, t - 50); cap(2, L('Apri la pagina', 'Open the page'), r + side / 2, t - 50); code(qr[1], l, t, side); code(qr[0], r, t, side);
    g.font = `500 38px ${F}`; g.fillStyle = '#444'; g.fillText(s, l + side / 2, t + side + 70, side); if (p) g.fillText(p, l + side / 2, t + side + 122, side); y = t + side + 130;
  } else { const side = 1000, t = y + 60; code(qr[0], (W - side) / 2, t, side); y = t + side; }
  g.fillStyle = '#444'; text(L('Inquadra con la fotocamera del telefono. Non serve installare niente.', 'Point your phone’s camera at it. Nothing to install.'), Math.max(y + 150, qr[1] ? 0 : 1880), 46, W - 260, 500); g.fillStyle = '#777'; g.font = `400 28px ${F}`; g.fillText(url.replace('?wifi', ''), W / 2, H - 90, W - 200);
  const jpeg = new Uint8Array(await (await blobOf(c, 'image/jpeg', 0.95)).arrayBuffer()), pdf = makePdf([{ jpeg, dpi: 200 }], link.title), u = URL.createObjectURL(pdf);
  downloadUrl(u, `${link.title.replace(/[\\/:*?"<>|]/g, '_')}.pdf`); setTimeout(() => URL.revokeObjectURL(u), 60000);
  // Il server ricorda l'indirizzo stampato: se cambia, lo dice.
  if (!wifi) await srv(`/guests/${link.id}/printed`, { method: 'POST', json: { base: at } }).catch(() => {});
}

/** Anche senza Wi‑Fi: l'indirizzo pubblico che porta alla sola pagina dei clienti. */
async function guestOutside(o) {
  let b; const to = `http://127.0.0.1:${o.port}`;
  const how = (t, d, c, x = '') => `<details class="gb-how"><summary>${t}</summary><p class="meta">${d}</p><code>${c}</code>${x ? `<p class="meta">${x}</p>` : ''}</details>`;
  const ok = await dialog(`<h3>${L('Clienti senza il tuo Wi‑Fi', 'Customers without your Wi‑Fi')}</h3>
    <p class="meta">${L('Il cliente usa la sua connessione e il QR non dipende più dal router. Serve un indirizzo pubblico che porti a questo PC: lo crei una volta con uno di questi servizi, poi lo scrivi qui sotto. Non si aprono porte sul router.', 'Customers use their own connection and the QR code no longer depends on the router. You need a public address that leads to this PC: create it once with one of these services, then write it below. No ports are opened on the router.')}</p>
    ${how('Cloudflare Tunnel', L('Serve un dominio tuo gestito da Cloudflare. Nel suo pannello crea un tunnel, installa «cloudflared» su questo PC e come servizio da pubblicare indica:', 'You need your own domain on Cloudflare. In its dashboard create a tunnel, install “cloudflared” on this PC, and as the service to publish enter:'), to)}
    ${how('Tailscale Funnel', L('Non serve un dominio. Con Tailscale acceso su questo PC, scrivi una volta nel terminale:', 'No domain needed. With Tailscale running on this PC, type once in the terminal:'), `tailscale funnel --bg ${o.port}`, L('L’indirizzo lo scrive il comando. Il piano gratuito di Tailscale è solo per uso personale: per un negozio serve un piano a pagamento.', 'The command prints the address. Tailscale’s free plan is for personal use only: a shop needs a paid plan.'))}
    <label class="field">${L('Indirizzo pubblico', 'Public address')} <input type="text" name="addr" autocomplete="off" spellcheck="false" placeholder="https://${L('clienti.tuodominio.it', 'customers.yourdomain.com')}" value="${esc(o.address)}"></label>
    <p class="meta">${L('Da fuori si apre solo la pagina dei clienti, e solo con il codice del QR: dispositivi, comandi e impostazioni restano nella tua rete. Chi fotografa il cartello può però mandare foto anche da casa.', 'From outside only the customer page opens, and only with the code in the QR: devices, commands and settings stay on your network. Anyone who photographs the sign can also send photos from home.')}</p>
    <div class="actions">${o.on ? `<button class="btn danger" value="off">${L('Spegni', 'Turn off')}</button>` : ''}<button class="btn" value="">${L('Annulla', 'Cancel')}</button><button class="btn p" value="ok">${o.on ? L('Salva e prova', 'Save and test') : L('Accendi e prova', 'Turn on and test')}</button></div>`, { onOpen: (d) => { b = d; } });
  if (ok !== 'ok' && ok !== 'off') return false;
  const address = b.querySelector('[name=addr]').value.trim(); if (ok === 'ok') toast(L('Provo l’indirizzo…', 'Testing the address…'));
  const r = await act(() => srv('/guests/outside', { method: 'POST', json: { on: ok === 'ok', address } })); if (!r) return false;
  if (ok === 'off') toast(L('Spento: la pagina si apre solo dalla tua rete.', 'Off: the page opens only from your network.')); else if (r.ok && !r.error) toast(L('Funziona: i nuovi QR vanno bene anche senza Wi‑Fi. Ristampa i cartelli.', 'It works: the new QR codes are fine even without Wi‑Fi. Print the signs again.')); else toast(r.error || L('L’indirizzo non risponde ancora: LanUSB riprova da solo.', 'The address does not answer yet: LanUSB keeps trying.'), true);
  return true;
}

/** Una rete Wi‑Fi del server solo per i clienti: chi entra trova la loro pagina e basta. */
async function guestHotspot(h, signs) {
  let b; const cards = await srv('/guests/hotspot', { fresh: true }).catch(() => []), pin = () => [...crypto.getRandomValues(new Uint8Array(8))].map((x) => x % 10).join('');
  const ok = await dialog(`<h3>${L('Wi‑Fi per i clienti', 'Wi‑Fi for customers')}</h3>
    <p class="meta">${L('Questo PC accende una sua rete con la scheda Wi‑Fi interna o con una USB. Il cliente inquadra il QR, entra e trova la pagina per mandare le foto: niente internet, niente altri dispositivi.', 'This PC turns on its own network with the built‑in Wi‑Fi adapter or a USB one. The customer scans the QR code, joins, and finds the page to send photos: no internet, no other devices.')}</p>
    ${signs.length ? '' : `<p class="gb-warn">${L('Prima crea un cartello con «Ricevi foto»: è la pagina che si apre ai clienti.', 'First create a sign with “Receive photos”: it is the page customers will see.')}</p>`}
    <div class="fields"><label class="field">${L('Nome della rete', 'Network name')} <input type="text" name="ssid" maxlength="32" autocomplete="off" value="${esc(h.ssid || L('Foto clienti', 'Customer photos'))}"></label>
    <label class="field">${h.need_password ? 'Password' : L('Password (vuota = rete aperta)', 'Password (empty = open network)')} <input type="text" name="psk" maxlength="63" autocomplete="off" spellcheck="false" value="${esc(h.password || (h.need_password || !h.ssid ? pin() : ''))}"></label></div>
    ${h.need_password ? `<p class="meta">${L('Windows non permette reti senza password, ma il cliente non la scrive: la mette il QR.', 'Windows does not allow networks without a password, but customers do not type it: the QR code fills it in.')}</p>` : ''}
    ${signs.length > 1 ? `<label class="field">${L('Pagina che si apre', 'Page that opens')} <select name="link">${signs.map((l) => `<option value="${l.id}"${l.id === h.link ? ' selected' : ''}>${esc(l.title)}</option>`).join('')}</select></label>` : ''}
    ${h.can_pick && cards.length ? `<label class="field">${L('Scheda Wi‑Fi', 'Wi‑Fi adapter')} <select name="iface"><option value="">${L('scegli da solo (meglio una libera)', 'choose automatically (a free one if possible)')}</option>${cards.map((c) => `<option value="${esc(c.id)}"${c.id === h.iface ? ' selected' : ''}>${esc(c.name)}${c.busy ? L(' · adesso collegata a una rete', ' · connected to a network now') : ''}</option>`).join('')}</select></label>` : ''}
    ${!cards.length ? `<p class="gb-warn">${L('Su questo PC non vedo una scheda Wi‑Fi: collega una chiavetta Wi‑Fi USB.', 'No Wi‑Fi adapter found on this PC: plug in a USB Wi‑Fi adapter.')}</p>` : cards.every((c) => c.busy) ? `<p class="gb-warn">${L('La scheda Wi‑Fi serve già a questo PC per collegarsi: la connessione può rallentare o cadere. Meglio il cavo di rete, o una chiavetta Wi‑Fi USB in più.', 'This PC already uses the Wi‑Fi adapter for its own connection, which may slow down or drop. Better use a network cable, or an extra USB Wi‑Fi adapter.')}</p>` : ''}
    <div class="actions">${h.on ? `<button class="btn danger" value="off">${L('Spegni', 'Turn off')}</button>` : ''}<button class="btn" value="">${L('Annulla', 'Cancel')}</button><button class="btn p" value="ok"${signs.length ? '' : ' disabled'}>${h.on ? L('Salva', 'Save') : L('Accendi', 'Turn on')}</button></div>`, { onOpen: (d) => { b = d; } });
  if (ok !== 'ok' && ok !== 'off') return false;
  const v = (n) => { const e = b.querySelector(`[name=${n}]`); return e ? e.value : ''; }; if (ok === 'ok') toast(L('Accendo la rete…', 'Turning the network on…'));
  const r = await act(() => srv('/guests/hotspot', { method: 'POST', json: { on: ok === 'ok', ssid: v('ssid'), password: v('psk'), iface: v('iface') || (h.can_pick ? '' : h.iface), link: v('link') || (signs[0] || {}).id || '' } })); if (!r) return false;
  if (ok === 'off') toast(L('Rete dei clienti spenta.', 'Customer network off.')); else if (r.phase === 'error') toast(r.error, true); else toast(L('Accesa: stampa il cartello con i due QR.', 'On: print the sign with the two QR codes.'));
  return true;
}

/** Lo schermo del banco: i numeri degli ordini, a tutto schermo. Niente nomi. */
async function numberBoard(urlOf) {
  const root = document.createElement('div'); root.className = 'nb'; root.tabIndex = -1;
  root.innerHTML = `<section class="nb-r"><h2>${L('Pronti da ritirare', 'Ready to collect')}</h2><div class="nb-n" aria-live="polite"></div></section><section class="nb-w"><h2>${L('In preparazione', 'Being prepared')}</h2><div class="nb-n"></div></section><footer class="nb-q" hidden><div class="nb-c"></div><p><b></b><span>${L('Inquadra il codice e manda le tue foto da stampare', 'Scan the code and send your photos to print')}</span></p></footer><button type="button" class="nb-x" aria-label="${L('Chiudi', 'Close')}" title="${L('Chiudi (Esc)', 'Close (Esc)')}">✕</button>`;
  document.body.append(root); root.focus(); if (root.requestFullscreen) root.requestFullscreen().catch(() => {});
  let ready = null, on = true, qrOf = '', lock = null; const wake = async () => { try { lock = navigator.wakeLock && await navigator.wakeLock.request('screen'); } catch (_) { /* non serve */ } }; wake();
  const close = () => { on = false; clearInterval(t); root.remove(); document.removeEventListener('keydown', key, true); document.removeEventListener('visibilitychange', back); if (lock) lock.release().catch(() => {}); if (document.fullscreenElement) document.exitFullscreen().catch(() => {}); };
  const key = (e) => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(); } }, back = () => { if (!document.hidden) wake(); };
  document.addEventListener('keydown', key, true); document.addEventListener('visibilitychange', back); root.querySelector('.nb-x').onclick = close;
  // A schermo intero Esc lo prende il browser: uscendo da lì si chiude anche questo.
  root.onfullscreenchange = () => { if (!document.fullscreenElement && on) close(); };
  const chime = () => { try { const a = new AudioContext(); [[880, 0], [1175, 0.18]].forEach(([f, at]) => { const o = a.createOscillator(), g = a.createGain(); o.frequency.value = f; g.gain.setValueAtTime(0.0001, a.currentTime + at); g.gain.exponentialRampToValueAtTime(0.22, a.currentTime + at + 0.02); g.gain.exponentialRampToValueAtTime(0.0001, a.currentTime + at + 0.7); o.connect(g).connect(a.destination); o.start(a.currentTime + at); o.stop(a.currentTime + at + 0.75); }); setTimeout(() => a.close(), 1500); } catch (_) { /* senza audio */ } };
  // Resta nel DOM chi c'era già: si anima solo il numero nuovo.
  const fill = (box, l) => { const have = new Map([...box.children].map((e) => [e.dataset.n, e])); l.forEach((v) => { let e = have.get(v.k); if (!e) { e = document.createElement('b'); e.dataset.n = v.k; e.textContent = v.n; } have.delete(v.k); box.append(e); }); have.forEach((e) => e.remove()); box.classList.toggle('few', l.length < 4); box.classList.toggle('none', !l.length); };
  const draw = async () => {
    const r = await srv('/guests', { fresh: true }); if (!on) return; const all = r.links.filter((x) => !x.link.booth).flatMap((x) => x.visitors.filter((v) => v.done && v.number && Date.now() / 1000 - v.at < 172800).map((v) => ({ k: `${x.link.id} ${v.id}`, n: v.number, ready: v.ready, at: v.at }))).sort((a, b) => b.at - a.at || b.n - a.n);
    const up = all.filter((v) => v.ready).slice(0, 12), wait = all.filter((v) => !v.ready).slice(0, 18).reverse(); fill(root.querySelector('.nb-r .nb-n'), up); fill(root.querySelector('.nb-w .nb-n'), wait);
    if (ready && up.some((v) => !ready.has(v.k))) chime(); ready = new Set(up.map((v) => v.k));
    const l = (r.links.find((x) => x.link.kind === 'take' && !x.link.booth && (!x.link.expires || x.link.expires * 1000 > Date.now())) || {}).link, u = l ? urlOf(l) : ''; if (u === qrOf) return; qrOf = u; const q = root.querySelector('.nb-q'); q.hidden = !l; if (l) { q.querySelector('.nb-c').innerHTML = qrSvg((await call('/api/qr', { method: 'POST', json: [u] }))[0]); q.querySelector('b').textContent = l.title; }
  };
  const t = setInterval(() => draw().catch(() => {}), 3000); await draw();
}

async function pageGuests(main, _arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  main.innerHTML = `<div class="head"><div><h1>${L('Clienti con il telefono', 'Customers with a phone')}</h1><p class="sub">${L('Un QR e il cliente ti manda le foto da stampare, o guarda e sceglie le sue. Niente app, niente chiavette, niente e‑mail.', 'One QR code and the customer sends you photos to print, or looks at theirs and chooses. No app, no memory sticks, no e‑mail.')}</p></div>
    <div class="actions"><button class="btn" type="button" id="gb-board" hidden title="${L('Da mettere su un monitor al banco: i numeri in preparazione e quelli da ritirare, senza nomi', 'For a monitor at the counter: the numbers being prepared and those to collect, without names')}">${L('Schermo dei numeri', 'Number board')}</button><button class="btn" type="button" id="gb-give">${L('Consegna foto…', 'Hand over photos…')}</button><button class="btn p" type="button" id="gb-take">${L('Ricevi foto…', 'Receive photos…')}</button></div></div><div id="gb"><div class="empty">…</div></div><input type="file" id="gb-f" multiple hidden accept="image/*,application/pdf,video/mp4,video/quicktime">`;
  if (!(await features()).includes('guests')) { if (alive()) { $('#gb').innerHTML = `<div class="empty">${L('Il server va aggiornato a LanUSB 0.4.4.', 'The server needs LanUSB 0.4.4.')}</div>`; $('#gb-give').disabled = $('#gb-take').disabled = true; } return; }
  let data = null, shown = '', base = localStorage.getItem('lanusb-gbase') || ''; const qr = new Map(), open = new Set(); let target = null, out = '';
  // Il QR mostrato è lo stesso del cartello stampato, finché porta qui.
  const gurl = (l) => `${out || (data.bases.includes(l.printed) ? l.printed : base)}/c/${l.id}`;
  const left = (l) => { if (!l.expires) return L('sempre attivo', 'always on'); const h = (l.expires - Date.now() / 1000) / 3600; return h <= 0 ? L('scaduto', 'expired') : h < 1 ? L('meno di un’ora', 'less than an hour') : h < 48 ? L(`ancora ${Math.round(h)} ore`, `${Math.round(h)} more hours`) : L(`ancora ${Math.round(h / 24)} giorni`, `${Math.round(h / 24)} more days`); };
  const ago = (t) => new Date(t * 1000).toLocaleString(LOC, { weekday: 'short', hour: '2-digit', minute: '2-digit' });
  const strip = (id, who, files, del) => `<div class="gb-strip">${files.slice(0, open.has(id + who) ? 500 : 9).map((f) => `${del ? '<span class="gb-w">' : ''}<a class="gb-ph" href="${gbUrl(id, f.name, who, '&inline=1')}" target="_blank" rel="noopener" title="${esc(f.name)} · ${size(f.size)}">${thumbable(f.name) ? `<img loading="lazy" alt="" src="${gbUrl(id, f.name, who, '&thumb=1&v=' + f.size)}">` : ''}<span>${esc(extOf(f.name).toUpperCase())}</span></a>${del ? `<button class="gb-x" type="button" data-delf="${id} ${esc(f.name)}" aria-label="${L('Togli', 'Remove')} ${esc(f.name)}" title="${L('Togli', 'Remove')}">✕</button></span>` : ''}`).join('')}${files.length > 9 && !open.has(id + who) ? `<button class="gb-ph more" type="button" data-more="${id}${who}">+${files.length - 9}</button>` : ''}</div>`;
  const by = (x, v) => (x.link.kind === 'take' ? v.files : x.files.filter((f) => v.picks.includes(f.name)));
  /** Formati di un ordine, anche quelli tolti dal listino dopo. */
  const names = (x, v) => [...new Set([...x.link.formats.map((f) => f.name), ...v.order.map((o) => o.format)])];
  const guest = (x, v) => {
    const f = by(x, v), who = x.link.kind === 'take' ? v.id : '', b = f.reduce((a, y) => a + y.size, 0);
    // L'ordine, formato per formato: ognuno si stampa con le sue copie.
    const groups = names(x, v).map((name, i) => { const o = v.order.filter((y) => y.format === name), m = x.link.formats.find((y) => y.name === name) || {}, n = o.reduce((a, y) => a + y.copies, 0); return o.length ? { i, name, n, o, sum: o.reduce((a, y) => a + y.copies * ((y.price === undefined ? m.price : y.price) || 0), 0) } : null; }).filter(Boolean), sum = groups.reduce((a, g) => a + g.sum, 0);
    const ord = groups.length ? `<div class="gb-o">${groups.map((g) => `<div><b>${esc(g.name)}</b><span class="meta">${L(`${g.o.length} foto, ${g.n} ${g.n === 1 ? 'copia' : 'copie'}`, `${g.o.length} photos, ${g.n} ${g.n === 1 ? 'copy' : 'copies'}`)}${g.sum ? ` · ${money(g.sum, x.link.currency)}` : ''}</span><button class="btn p" type="button" data-print="${x.link.id} ${v.id} ${g.i}">${L('Stampa…', 'Print…')}</button></div>`).join('')}${sum ? `<div class="tot"><span class="meta">${L('Totale', 'Total')}</span><b>${money(sum, x.link.currency)}</b></div>` : ''}</div>` : '';
    return `<div class="gb-v${v.ready ? ' rdy' : ''}"><div class="row">${v.number ? `<span class="gb-n" title="${L('Numero d’ordine', 'Order number')}">${v.number}</span>` : ''}<b>${esc(v.name || L('Senza nome', 'No name'))}</b>${v.done ? '' : `<span class="pill warn">${L('sta mandando…', 'sending…')}</span>`}<span class="meta">${x.link.kind === 'take' ? L(`${f.length} file · ${size(b)}`, `${f.length} files · ${size(b)}`) : L(`${f.length} scelte`, `${f.length} chosen`)} · ${ago(v.at)}</span><span class="grow"></span>
      ${!groups.length && f.some((y) => isPhoto(y.name)) ? `<button class="btn p" type="button" data-print="${x.link.id} ${v.id}">${L('Stampa…', 'Print…')}</button>` : ''}${f.length ? `<button class="btn" type="button" data-zip="${x.link.id} ${v.id}">${L('Scarica', 'Download')}</button>` : ''}${v.done ? `<button class="btn" type="button" data-rdy="${x.link.id} ${v.id}" aria-pressed="${!!v.ready}" title="${L('Sul telefono del cliente compare che può ritirare', 'The customer’s phone shows it is ready to collect')}">${v.ready ? L('✓ Pronto', '✓ Ready') : L('Pronto', 'Ready')}</button>` : ''}<button class="btn danger" type="button" data-dv="${x.link.id} ${v.id}">${L('Elimina', 'Delete')}</button></div>
      ${v.note ? `<p class="gb-note">“${esc(v.note)}”</p>` : ''}${ord}${(v.low || []).length ? `<p class="gb-warn">${v.low.length === 1 ? L('Una foto ha pochi punti e in stampa può venire sgranata', 'One photo has a very low resolution and may print grainy') : L(`${v.low.length} foto hanno pochi punti e in stampa possono venire sgranate`, `${v.low.length} photos have a very low resolution and may print grainy`)}: ${v.low.slice(0, 5).map(esc).join(', ')}${v.low.length > 5 ? '…' : ''}. ${L('Il cliente è stato avvisato.', 'The customer was told.')}</p>` : ''}${strip(x.link.id, who, f)}</div>`;
  };
  /** Il cartello stampato non porta più qui, o solo dal Wi‑Fi. */
  const old = (l) => { if (!l.printed || l.printed === out || (!out && data.bases.includes(l.printed))) return ''; const a = `<b>${esc(l.printed.replace(/^https?:\/\//, ''))}</b>`; return data.bases.includes(l.printed) ? `<p class="gb-warn">${L(`Il cartello stampato (${a}) funziona solo dal tuo Wi‑Fi: ristampalo e andrà bene ovunque.`, `The printed sign (${a}) works only from your Wi‑Fi: print it again and it will work anywhere.`)}</p>` : `<p class="gb-warn bad">${L(`Il cartello stampato non funziona più: porta a ${a}, ma l’indirizzo del server è cambiato. Ridagli quell’indirizzo dal router, oppure ristampa il cartello.`, `The printed sign no longer works: it leads to ${a}, but the server’s address has changed. Give the server that address again in the router, or print the sign again.`)}</p>`; };
  async function draw() {
    const r = await srv('/guests', { fresh: true }); if (!alive()) return; data = r; const booth = r.links.filter((x) => x.link.booth); r.links = r.links.filter((x) => !x.link.booth);
    if (!r.enabled) { $('#gb').innerHTML = `<div class="empty"><p>${L('La pagina per i telefoni è spenta su questo server.', 'The phone page is off on this server.')}</p>${S.local ? `<a class="btn p" href="#/server">${L('Apri le impostazioni del server', 'Open the server settings')}</a>` : L('Si accende sul PC server, in Impostazioni del server.', 'It is turned on at the server PC, in Server settings.')}</div>`; $('#gb-give').disabled = $('#gb-take').disabled = true; return; }
    if (!r.bases.includes(base)) base = r.bases[0] || '';
    const o = r.outside; out = o && o.on && o.ok ? o.address : '';
    const url = gurl, miss = r.links.map((x) => url(x.link)).filter((u) => !qr.has(u));
    if (miss.length) { const q = await call('/api/qr', { method: 'POST', json: miss.slice(0, 400) }); miss.forEach((u, i) => qr.set(u, q[i])); if (!alive()) return; }
    $('#gb-board').hidden = !r.links.length;
    const k = JSON.stringify([r, booth.map((x) => x.link.id), base, [...open], Math.floor(Date.now() / 60000)]); if (k === shown) return; shown = k;
    $('#gb').innerHTML = r.links.length ? r.links.map((x) => {
      const l = x.link;
      return `<section class="card gb-l"><div class="gb-side">${qrSvg(qr.get(url(l)))}<div class="btns"><button class="btn" type="button" data-sign="${l.id}">${L('Cartello', 'Sign')}</button><button class="btn" type="button" data-copy="${esc(url(l))}">${L('Copia link', 'Copy link')}</button></div></div>
        <div class="gb-main"><div class="row"><h2>${esc(l.title)}</h2><span class="pill">${l.kind === 'take' ? L('riceve foto', 'receives photos') : l.download ? L('da scaricare', 'for download') : L('da guardare', 'to look at')}</span><span class="meta">${left(l)}</span><span class="grow"></span>${l.kind === 'give' ? `<button class="btn" type="button" data-add="${l.id}">${L('Aggiungi foto…', 'Add photos…')}</button>` : ''}${r.outside ? `<button class="btn" type="button" data-ed="${l.id}">${L('Modifica…', 'Change…')}</button>` : ''}<button class="btn danger" type="button" data-dl="${l.id}">${L('Elimina', 'Delete')}</button></div>
        ${old(l)}${l.kind === 'give' ? `<p class="meta" data-bar="${l.id}">${x.files.length ? L(`${x.files.length} foto pronte`, `${x.files.length} photos ready`) : L('Ancora vuoto: aggiungi le foto.', 'Still empty: add the photos.')}</p>${strip(l.id, '', x.files, !!r.outside)}` : ''}
        ${x.visitors.map((v) => guest(x, v)).join('') || `<p class="meta">${l.kind === 'take' ? L('Ancora nessuno. Stampa il cartello e mettilo sul banco, o fai inquadrare questo QR.', 'Nobody yet. Print the sign and put it on the counter, or have this QR code scanned.') : l.choose ? L('Il cliente non ha ancora scelto.', 'The customer has not chosen yet.') : ''}</p>`}</div></section>`;
    }).join('') + (r.bases.length > 1 && !out ? `<label class="field gb-base">${L('Indirizzo del server nel QR', 'Server address in the QR code')} <select id="gb-base">${r.bases.map((b) => `<option ${b === base ? 'selected' : ''}>${esc(b)}</option>`).join('')}</select></label>` : '')
      : booth.length ? '' : `<div class="gb-hello"><div><span>1</span><b>${L('Crea un QR', 'Create a QR code')}</b><p>${L('«Ricevi foto» per un cartello fisso sul banco, «Consegna foto» per un lavoro finito.', '“Receive photos” for a fixed sign on the counter, “Hand over photos” for finished work.')}</p></div><div><span>2</span><b>${L('Il cliente lo inquadra', 'The customer scans it')}</b><p>${L('Con la fotocamera, senza installare niente. La pagina parla la sua lingua.', 'With the camera, nothing to install. The page speaks their language.')}</p></div><div><span>3</span><b>${L('Tu stampi', 'You print')}</b><p>${L('Arriva un avviso con il nome: le foto sono qui, pronte per la stampante.', 'A notice arrives with the name: the photos are here, ready for the printer.')}</p></div></div>`;
    if (o && (S.local || o.on)) { const d = document.createElement('section'), st = !o.on ? '' : o.error ? 'bad' : o.ok ? 'ok' : 'warn'; d.className = 'card gb-bo gb-out'; d.innerHTML = `<div><b>${L('Clienti senza il tuo Wi‑Fi', 'Customers without your Wi‑Fi')}</b> ${o.on ? `<span class="pill ${st}">${o.error ? L('non raggiungibile', 'not reachable') : o.ok ? L('acceso', 'on') : L('in prova…', 'testing…')}</span>` : ''}<p class="meta">${!o.on ? L('Il QR può funzionare anche con la connessione del telefono, e non cambiare più.', 'The QR code can also work with the phone’s own connection, and never change.') : o.error ? esc(o.error) : esc(o.address)}</p></div>${S.local ? `<button class="btn" type="button">${o.on ? L('Modifica…', 'Change…') : L('Come si fa…', 'How it works…')}</button>` : ''}`; if (S.local) d.querySelector('button').onclick = async () => { if (await guestOutside(o)) { shown = ''; draw().catch((e) => toast(e.message, true)); } }; $('#gb').append(d); }
    const h = r.hotspot, takes = r.links.map((x) => x.link).filter((l) => l.kind === 'take');
    if (h && h.supported && (S.local || h.on)) {
      const d = document.createElement('section'), at = h.phase === 'on' || h.phase === 'waiting', st = !h.on ? '' : h.phase === 'error' ? 'bad' : at ? 'ok' : 'warn', sg = takes.find((l) => l.id === h.link) || takes[0];
      d.className = 'card gb-bo gb-out gb-hot';
      d.innerHTML = `<div><b>${L('Wi‑Fi per i clienti', 'Wi‑Fi for customers')}</b> ${h.on ? `<span class="pill ${st}">${h.phase === 'error' ? L('non si accende', 'does not turn on') : at ? L('acceso', 'on') : L('si accende…', 'turning on…')}</span>` : ''}<p class="meta">${!h.on ? L('Una rete accesa da questo PC, solo per mandare le foto: chi entra trova la pagina e nient’altro.', 'A network turned on by this PC, only to send photos: whoever joins finds the page and nothing else.') : h.phase === 'error' ? esc(h.error) : `«${esc(h.ssid)}»${h.password ? ` · password ${esc(h.password)}` : L(' · senza password', ' · no password')}${h.phones ? ` · ${h.phones === 1 ? L('1 telefono di recente', '1 phone recently') : L(`${h.phones} telefoni di recente`, `${h.phones} phones recently`)}` : ''}`}</p>${h.on && h.phase === 'error' && h.need_password ? `<p class="meta">${L('Puoi anche accendere tu l’«Hotspot mobile» nelle impostazioni di Windows, con lo stesso nome e la stessa password: LanUSB lo riconosce. In quel caso però i telefoni possono arrivare anche a internet.', 'You can also turn on “Mobile hotspot” yourself in the Windows settings, with the same name and password: LanUSB recognises it. In that case, however, phones may also reach the internet.')}</p>` : ''}${at && h.manual ? `<p class="gb-warn">${L('La pagina non si apre da sola', 'The page does not open by itself')}: ${esc(h.manual)}. ${L('Con il secondo QR del cartello funziona lo stesso.', 'The second QR code on the sign still works.')}</p>` : ''}</div>
        <div class="btns">${at && sg && h.base ? `<button class="btn" type="button" data-hs>${L('Cartello', 'Sign')}</button>` : ''}${S.local ? `<button class="btn" type="button" data-hc>${h.on ? L('Modifica…', 'Change…') : L('Accendi…', 'Turn on…')}</button>` : ''}</div>`;
      const c = d.querySelector('[data-hc]'), g = d.querySelector('[data-hs]'); if (c) c.onclick = async () => { if (await guestHotspot(h, takes)) { shown = ''; draw().catch((e) => toast(e.message, true)); } }; if (g) g.onclick = () => guestSign(sg, `${h.base}/c/${sg.id}?wifi`, false, { s: h.ssid, p: h.password }).catch((e) => toast(e.message, true)); $('#gb').append(d);
    }
    // La cabina foto fa un QR per ogni giro: qui basta una riga.
    if (booth.length) { const d = document.createElement('section'), seen = booth.reduce((a, x) => a + x.files.reduce((b, f) => b + f.size, 0), 0); d.className = 'card gb-bo'; d.innerHTML = `<div><b>${L('Cabina foto', 'Photo booth')}</b><p class="meta">${booth.length === 1 ? L('Un giro di foto da ritirare con il QR', 'One set of photos to collect with the QR code') : L(`${booth.length} giri di foto da ritirare con il QR`, `${booth.length} sets of photos to collect with the QR code`)} · ${size(seen)} · ${L('si cancellano da soli dopo un giorno', 'deleted by themselves after one day')}</p></div><button class="btn danger" type="button">${L('Elimina subito', 'Delete now')}</button>`;
      d.querySelector('button').onclick = async () => { if (!(await sure(L('Eliminare le foto della cabina dal server? Chi non le ha ancora scaricate non potrà più farlo.', 'Delete the booth photos from the server? People who have not downloaded them yet will no longer be able to.')))) return; await act(async () => { for (const x of booth) await srv('/guests/' + x.link.id, { method: 'DELETE' }); }); shown = ''; draw().catch((e) => toast(e.message, true)); }; $('#gb').append(d); }
    const each = (a, f) => $('#gb').querySelectorAll(`[data-${a}]`).forEach((b) => (b.onclick = () => f(b.dataset[a], b)));
    const find = (s) => { const [id, v] = s.split(' '), x = data.links.find((y) => y.link.id === id); return [x, x && x.visitors.find((y) => y.id === v)]; }, again = () => { shown = ''; return draw().catch((e) => toast(e.message, true)); };
    if ($('#gb-base')) $('#gb-base').onchange = (e) => { base = e.target.value; localStorage.setItem('lanusb-gbase', base); again(); };
    each('more', (k2) => { open.add(k2); again(); }); each('copy', (u) => navigator.clipboard.writeText(u).then(() => toast(L('Copiato', 'Copied')), () => toast(u)));
    each('sign', (id) => { const [x] = find(id); if (x) guestSign(x.link, url(x.link), !!out).then(() => again()).catch((e) => toast(e.message, true)); }); each('add', (id) => { target = id; $('#gb-f').click(); });
    each('dl', async (id) => { const [x] = find(id); if (!x || !(await sure(L(`Eliminare «${x.link.title}» con tutte le foto che contiene? Il QR smette di funzionare${x.link.printed ? ' e il cartello stampato è da buttare: quello nuovo avrà un altro codice' : ''}.`, `Delete “${x.link.title}” with all its photos? The QR code stops working${x.link.printed ? L(' e il cartello stampato è da buttare: quello nuovo avrà un altro codice', ' and the printed sign must be thrown away: a new one will have a different code') : ''}.`)))) return; await act(() => srv('/guests/' + id, { method: 'DELETE' })); again(); });
    each('ed', async (id) => { const [x] = find(id); if (x && await newGuestLink(x.link.kind, x.link)) again(); });
    each('delf', async (s) => { const i = s.indexOf(' '), n = s.slice(i + 1); if (!(await sure(L(`Togliere «${n}» dalle foto del cliente?`, `Remove “${n}” from the customer’s photos?`)))) return; await act(() => srv(`/guests/${s.slice(0, i)}/put/${enc(n)}`, { method: 'DELETE' })); again(); });
    each('rdy', async (s) => { const [x, v] = find(s); if (!v) return; await act(() => srv(`/guests/${x.link.id}/v/${v.id}`, { method: 'POST', json: { ready: !v.ready } })); again(); });
    each('dv', async (s) => { const [x, v] = find(s); if (!v || !(await sure(L(`Eliminare quello che ha mandato ${v.name || 'questo cliente'}?`, `Delete what ${v.name || L('questo cliente', 'this customer')} sent?`)))) return; await act(() => srv(`/guests/${x.link.id}/v/${v.id}`, { method: 'DELETE' })); again(); });
    each('zip', (s) => { const [x, v] = find(s); if (!v) return; const f = by(x, v), who = x.link.kind === 'take' ? v.id : ''; downloadUrl(f.length === 1 ? gbUrl(x.link.id, f[0].name, who) : `/api/p/s/guests/${x.link.id}/zip?who=${who}${who ? '' : `&only=${enc(v.picks.join('\n'))}`}`, f.length === 1 ? f[0].name : `${v.name || L('foto', 'photos')}.zip`); });
    each('print', (s, b) => { const [x, v] = find(s); if (!v) return; const who = x.link.kind === 'take' ? v.id : '', t = b.textContent; const m = names(x, v)[s.split(' ')[2]], ls = m && v.order.filter((o) => o.format === m), fs = by(x, v).filter((f) => isPhoto(f.name)); printFromDisk(ls ? ls.map((o) => ({ ...(fs.find((f) => f.name === o.file) || {}), copies: o.copies })).filter((f) => f.name) : fs, { preset: m, url: (n) => gbUrl(x.link.id, n, who), thumb: (f, lv) => gbUrl(x.link.id, f.name, who, `&thumb=${lv}`), bar: (m) => { b.disabled = !!m; b.textContent = m || t; } }).catch((e) => toast(e.message, true)); });
  }
  const fresh = () => { shown = ''; return draw(); };
  $('#gb-board').onclick = () => numberBoard(gurl).catch((e) => toast(e.message, true));
  const add = async (id, files) => { if (files.length) await giveFiles(id, files, (t) => { const b = $(`[data-bar="${id}"]`); if (b && t) b.textContent = t; }).catch((e) => toast(e.message, true)); if (alive()) fresh(); };
  $('#gb-f').onchange = async (e) => { const f = [...e.target.files]; e.target.value = ''; if (target) await add(target, f); };
  $('#gb-take').onclick = async () => { if (await newGuestLink('take')) fresh(); };
  $('#gb-give').onclick = async () => { const l = await newGuestLink('give'); if (l) { await fresh(); target = l.id; $('#gb-f').click(); } };
  await draw(); every(4000, () => { if (!document.hidden && !$('#dlg').open) draw().catch(() => {}); });
}
