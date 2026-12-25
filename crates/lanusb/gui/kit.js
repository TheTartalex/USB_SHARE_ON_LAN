// LanUSB: pagina «Strumenti», tutto quello che si può fare oltre ai singoli dispositivi.
'use strict';

const KIT_IC = {
  web: '<path d="M2 9a15 15 0 0 1 20 0M5 12.5a10 10 0 0 1 14 0M8.5 16a5 5 0 0 1 7 0"/><circle cx="12" cy="19.5" r="1"/>',
  booth: '<rect x="4" y="3" width="16" height="18" rx="2"/><circle cx="12" cy="9" r="3"/><path d="M7 17.5c.8-2.3 2.7-3.5 5-3.5s4.2 1.2 5 3.5"/>', studio: '<path d="M3 8.5A1.5 1.5 0 0 1 4.5 7H7l1.5-2.5h7L17 7h2.5A1.5 1.5 0 0 1 21 8.5v9a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z"/><circle cx="12" cy="12.7" r="3.7"/>',
  choice: '<rect x="3" y="4.5" width="18" height="15" rx="2.5"/><path d="M12 15.6l-2.9-2.8a1.9 1.9 0 0 1 2.9-2.4 1.9 1.9 0 0 1 2.9 2.4z"/>',
  guests: '<rect x="7" y="2.5" width="10" height="19" rx="2.5"/><path d="M10 7h1.5v1.5H10zM12.8 7h1.5v1.5h-1.5zM10 9.8h1.5v1.5H10zM12.8 9.8h1.5v1.5h-1.5zM11 18.5h2"/>', labels: '<path d="M3.5 11V5A1.5 1.5 0 0 1 5 3.5h6l9.5 9.5-7.5 7.5z"/><circle cx="8" cy="8" r="1.3"/>', reprint: '<path d="M4 12a8 8 0 0 1 13.7-5.6L20 8.5M20 4v4.5h-4.5M20 12a8 8 0 0 1-13.7 5.6L4 15.5M4 20v-4.5h4.5"/>',
  regia: '<rect x="3" y="4" width="8" height="7" rx="1.5"/><rect x="13" y="4" width="8" height="7" rx="1.5"/><rect x="3" y="13" width="8" height="7" rx="1.5"/><rect x="13" y="13" width="8" height="7" rx="1.5"/>', clip: '<rect x="5" y="4.5" width="14" height="16.5" rx="2"/><path d="M9 4.5V3h6v3H9zM8.5 11h7M8.5 14.5h5"/>', cast: '<rect x="2.5" y="4" width="14" height="11" rx="1.8"/><path d="M6 19h5"/><rect x="14.5" y="9" width="7" height="12" rx="1.6" fill="var(--panel)"/><path d="M17.3 18.4h1.4"/>', mouse: '<rect x="7" y="3" width="10" height="18" rx="5"/><path d="M12 7v3.5"/>',
  send: '<path d="M21 3L10.5 13.5M21 3l-6.5 18-4-7.5L3 9.5z"/>', net: '<path d="M4 18a9 9 0 1 1 16 0M12 14l4-5"/><circle cx="12" cy="14.5" r="1.3"/>', pad: '<path d="M7 8h10a4 4 0 0 1 4 4.3l-.4 4a2.3 2.3 0 0 1-4.1 1.2L15 15.5H9l-1.5 2a2.3 2.3 0 0 1-4.1-1.2l-.4-4A4 4 0 0 1 7 8zM8 10.5v3M6.5 12h3M15.5 11h.01M17.5 13h.01"/>', keys: '<rect x="2.5" y="6" width="19" height="12" rx="2"/><path d="M6 9.5h.01M9 9.5h.01M12 9.5h.01M15 9.5h.01M18 9.5h.01M6 12h.01M9 12h.01M12 12h.01M15 12h.01M18 12h.01M8.5 15h7"/>', serial: '<rect x="3" y="4.5" width="18" height="15" rx="2"/><path d="M7 9.5l3 2.5-3 2.5M12.5 15h4.5"/>',
};

// Novità di una versione: una riga in «Dispositivi» e un puntino sul menu, finché
// non si apre la pagina o si chiude la riga. Una volta sola.
const NEWS = '0.4.4';
const newsNew = () => localStorage.getItem('lanusb-news') !== NEWS;
function newsSeen() {
  if (newsNew()) localStorage.setItem('lanusb-news', NEWS);
  document.querySelectorAll('.nav .dot-new').forEach((x) => x.remove()); const l = $('#dev-news'); if (l) l.innerHTML = '';
}
/** Sul server: avvisa una volta per versione che questa è più avanti di quella ufficiale. */
async function betaLine(box) {
  if (!box || !S.local) return;
  const st = await loc('/update/status').catch(() => null), v = (x) => (x ? (typeof x === 'string' ? x : x.join ? x.join('.') : `${x.major}.${x.minor}.${x.patch}`) : ''), mine = st && v(st.current);
  if (!st || !st.official || !box.isConnected || localStorage.getItem('lanusb-beta') === mine) return;
  box.innerHTML = `<div class="news"><p><b>${L(`Stai usando una versione di prova: ${esc(mine)}`, `You are using a test version: ${esc(mine)}`)}</b><span>${L(`È più avanti dell’ultima ufficiale, la ${esc(v(st.official))}. Se qualcosa non va puoi tornare indietro.`, `It is ahead of the latest official one, ${esc(v(st.official))}. If something is wrong you can go back.`)}</span></p><a class="btn" href="#/aggiornamenti">${L('Aggiornamenti', 'Updates')}</a><button type="button" class="btn x" aria-label="${L('Chiudi', 'Close')}">✕</button></div>`;
  box.querySelector('.x').onclick = () => { localStorage.setItem('lanusb-beta', mine); box.innerHTML = ''; };
}
function newsLine(box) {
  if (!newsNew()) return;
  const a = $('.nav a[data-r=strumenti]'); if (a && !a.querySelector('.dot-new')) a.insertAdjacentHTML('beforeend', `<i class="dot-new" title="${L('Novità', 'New')}"></i>`);
  box.innerHTML = `<div class="news"><span class="kit a"><span class="kit-ic"><svg viewBox="0 0 24 24" aria-hidden="true" fill="none"><path d="M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9zM18.5 15.5l.8 2.2 2.2.8-2.2.8-.8 2.2-.8-2.2-2.2-.8 2.2-.8z"/></svg></span></span><p><b>${L('Ci sono cose nuove da provare', 'There are new things to try')}</b><span>${L('Cabina foto, scatto in studio, clienti con il telefono, etichette, ristampa, appunti condivisi e un mouse per più PC.', 'Photo booth, studio shooting, customers with a phone, labels, reprint, shared clipboard and one mouse for several PCs.')}</span></p><a class="btn p" href="#/strumenti">${L('Vedi gli strumenti', 'See the tools')}</a><button class="btn x" type="button" aria-label="${L('Chiudi', 'Close')}">×</button></div>`;
  box.querySelector('.x').onclick = newsSeen;
}

async function pageKit(main, _arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  const [feats, devs] = await Promise.all([features(), srv('/devices').then((r) => r.devices || r).catch(() => [])]); if (!alive()) return; S.devices = devs;
  const n = (x) => devs.filter((d) => d.online && isShared(d) && servicesOf(d).includes(x)).length, has = (f) => feats.includes(f), cam = L('Serve una webcam in AutoShare', 'Needs an AutoShare webcam'), prn = L('Serve una stampante in AutoShare', 'Needs an AutoShare printer'), old9 = L('Il server va aggiornato alla 0.4.9', 'The server needs version 0.4.9'), old = L('Il server va aggiornato alla 0.4.4', 'The server needs version 0.4.4');
  const groups = [
    [L('Foto e stampa', 'Photos and printing'), 'a', [
      ['booth', L('Cabina foto', 'Photo booth'), L('Conto alla rovescia, scatti, striscia e stampa con una webcam', 'Countdown, shots, strip and print with a webcam'), '#/cabina', n('video') ? '' : cam],
      ['studio', L('Scatto in studio', 'Studio shooting'), L('Ogni foto della fotocamera subito grande sullo schermo, da scegliere e stampare', 'Every camera photo large on the screen at once, to choose and print'), '#/scatto', ''],
      ['choice', 'LanChoice', L('I tuoi eventi: i clienti scelgono le foto sui tablet dello studio', 'Your events: customers choose photos on the studio’s tablets'), '#/lanchoice', has('choice') ? '' : L('Il server va aggiornato alla 0.4.15', 'The server needs version 0.4.15')],
      ['guests', L('Clienti con il telefono', 'Customers with a phone'), L('Un QR sul banco: ti mandano le foto da stampare', 'A QR on the counter: they send you photos to print'), '#/clienti', has('guests') ? '' : old],
      ['labels', L('Etichette', 'Labels'), L('Con QR e codici a barre, anche in serie da una tabella', 'With QR and bar codes, also in series from a table'), '#/etichette', n('print') ? '' : prn],
      ['reprint', L('Ristampa', 'Reprint'), L('Le ultime stampe con l’anteprima, da rifare con un clic', 'The last prints with a preview, to print again with one click'), '#/attivita/ristampa', has('reprint') ? '' : old]]],
    [L('Tra i PC', 'Between PCs'), 'b', [
      ['clip', L('Appunti condivisi', 'Shared clipboard'), L('Copi su un PC, incolli su un altro: testo, immagini e file', 'Copy on one PC, paste on another: text, images and files'), '#/condivisi/appunti', has('clip') ? '' : old],
      ['mouse', L('Un mouse e una tastiera per più PC', 'One mouse and keyboard for several PCs'), L('Il puntatore passa dal bordo dello schermo', 'The pointer crosses the screen edge'), '#/mouse', has('desk') ? '' : old],
      ['cast', L('Programmi sul telefono', 'Programs on the phone'), L('I telefoni guardano dal vivo solo le finestre che scegli, senza toccarle', 'Phones watch live only the windows you choose, without touching them'), '#/trasmetti', has('cast') ? '' : old9],
      ['send', L('Invia a un PC', 'Send to a PC'), L('File e testi, anche se il PC adesso è spento', 'Files and texts, even if the PC is off right now'), '#/condivisi', has('post') ? '' : old],
      ['regia', L('Regia', 'Control room'), L('Tutte le webcam insieme sullo stesso schermo', 'All the webcams together on one screen'), '#/regia', n('video') ? '' : cam]]],
    [L('Prove e strumenti', 'Tests and tools'), 'c', [
      ['web', 'Internet', L('La connessione del server condivisa con i client, e il suo Wi‑Fi', 'The server’s connection shared with the clients, and its Wi‑Fi'), '#/rete', ''],
      ['net', L('Prova la rete', 'Test the network'), L('Velocità, ritardo e stabilità verso il server', 'Speed, latency and stability to the server'), netTestDialog, has('probe') ? '' : old],
      ['pad', L('Prova un controller', 'Test a controller'), L('Pulsanti, levette, vibrazione e deriva', 'Buttons, sticks, rumble and drift'), padDialog, ''],
      ['keys', L('Prova tastiera, mouse e lettore', 'Test keyboard, mouse and reader'), L('Tasti, frequenza in Hz, doppi clic difettosi, codici a barre', 'Keys, rate in Hz, faulty double clicks, bar codes'), inputDialog, ''],
      ['serial', L('Console seriale', 'Serial console'), L('Arduino, bilance e stampanti 3D, con il grafico dei valori', 'Arduino, scales and 3D printers, with a chart of the values'), () => { const d = devs.find((x) => x.online && isShared(x) && servicesOf(x).includes('serial')); return serialDialog(d || null, !!d); }, '']]],
  ];
  main.innerHTML = `<div class="head"><div><h1>${L('Strumenti', 'Tools')}</h1><p class="sub">${L('Quello che puoi fare con i dispositivi di', 'What you can do with the devices of')} ${esc(S.current.name)}</p></div></div>${groups.map(([t, c, list], g) => `<h2 class="kit-h">${t}</h2><div class="kit ${c}">${list.map(([i, name, text, to, why], k) => { const inner = `<span class="kit-ic">${'<svg viewBox="0 0 24 24" aria-hidden="true">'}${KIT_IC[i]}</svg></span><span><b>${name}</b><small>${text}</small>${why ? `<em>${why}</em>` : ''}</span>`; return typeof to === 'string' ? `<a class="kit-c${why ? ' off' : ''}" href="${to}">${inner}</a>` : `<button type="button" class="kit-c${why ? ' off' : ''}" data-k="${g}:${k}">${inner}</button>`; }).join('')}</div>`).join('')}`;
  main.querySelectorAll('[data-k]').forEach((b) => (b.onclick = () => { const [g, k] = b.dataset.k.split(':'); groups[g][2][k][3](); }));
}
