// LanUSB: pagina di un cliente. Manda le sue foto, oppure guarda quelle
// preparate per lui e sceglie. Scarica solo quelle della cabina foto. Niente da installare, niente accesso.
'use strict';

const LANGS = ['it', 'en', 'de', 'fr', 'es', 'pt', 'nl', 'pl'];
const LN = Math.max(0, LANGS.indexOf((navigator.languages || [navigator.language]).map((l) => l.slice(0, 2).toLowerCase()).find((l) => LANGS.includes(l)) || 'en'));
document.documentElement.lang = LANGS[LN];
/** Un testo nelle otto lingue, nell'ordine di LANGS. */
const T = (...t) => t[LN];
const $ = (s, r = document) => r.querySelector(s);
const esc = (s) => String(s == null ? '' : s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const main = $('#main'), ID = location.pathname.split('/').pop(), API = '/api/v1/c/' + encodeURIComponent(ID);
let I = null;
/** Chi rifà la pagina quando il negozio cambia qualcosa. */
let live = null;

function toast(t) { const b = $('#toast'); b.textContent = t; b.classList.add('on'); clearTimeout(toast.t); toast.t = setTimeout(() => b.classList.remove('on'), 4000); }

const store = { get: (k) => { try { return localStorage.getItem('lanusb-c-' + ID + k) || ''; } catch (_) { return ''; } }, set: (k, v) => { try { localStorage.setItem('lanusb-c-' + ID + k, v); } catch (_) { /* navigazione privata */ } } };
const newId = () => [...crypto.getRandomValues(new Uint8Array(8))].map((x) => x.toString(16).padStart(2, '0')).join('');
let who = store.get('id'); if (!/^[0-9a-f]{16}$/.test(who)) { who = newId(); store.set('id', who); }

async function api(path, o = {}) {
  const r = await fetch(API + path, { method: o.method || 'GET', headers: { 'x-lanusb': '1', ...(o.json ? { 'content-type': 'application/json' } : {}) }, body: o.json ? JSON.stringify(o.json) : undefined });
  if (!r.ok) { const e = new Error((await r.json().catch(() => ({}))).error || r.statusText); e.status = r.status; throw e; }
  return r.status === 204 ? null : r.json();
}

/** Le foto si guardano solo sul tablet del negozio: qui non resta niente. */
function shopOnly() {
  document.querySelectorAll('.view, .shade').forEach((x) => x.remove());
  main.innerHTML = `<div class="fine"><h2>${T('Queste foto si guardano in negozio', 'These photos are viewed in the shop', 'Diese Fotos sehen Sie im Geschäft an', 'Ces photos se regardent en magasin', 'Estas fotos se ven en la tienda', 'Estas fotos são vistas na loja', 'Deze foto’s bekijk je in de winkel', 'Te zdjęcia ogląda się w sklepie')}</h2><p>${T('Chiedi al banco: te le fanno vedere sul loro tablet.', 'Ask at the counter: they will show them to you on their tablet.', 'Fragen Sie an der Theke: Man zeigt sie Ihnen dort auf einem Tablet.', 'Demandez au comptoir : on vous les montrera sur une tablette.', 'Pregunta en el mostrador: te las enseñan en su tableta.', 'Pergunte ao balcão: mostram-lhas no tablet da loja.', 'Vraag ernaar bij de balie: ze laten ze je zien op hun tablet.', 'Zapytaj przy ladzie: pokażą je na swoim tablecie.')}</p></div>`;
}
/** Il negozio può cambiare formati, prezzi e foto mentre la pagina è aperta. */
async function sync() {
  const n = await api('?who=' + who).catch((e) => { if (e.message === 'shop-only') { live = null; shopOnly(); } return null; }); if (!n || JSON.stringify(n) === JSON.stringify(I)) return false;
  I = n; document.title = I.title; $('#gt').textContent = I.title; if (live) live(); return true;
}
setInterval(() => { if (I && live && !document.hidden && !$('.view') && !$('.shade') && !/^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement.tagName)) sync(); }, 15000);
const changed = () => toast(T('Il negozio ha appena cambiato qualcosa: controlla l’ordine e rimandalo.', 'The shop has just changed something: check your order and send it again.', 'Das Geschäft hat gerade etwas geändert: bitte Auftrag prüfen und erneut senden.', 'Le magasin vient de modifier quelque chose : vérifiez la commande et renvoyez-la.', 'La tienda acaba de cambiar algo: revisa el pedido y envíalo otra vez.', 'A loja acabou de alterar algo: verifique o pedido e envie-o de novo.', 'De winkel heeft net iets gewijzigd: controleer je bestelling en stuur hem opnieuw.', 'Sklep właśnie coś zmienił: sprawdź zamówienie i wyślij je ponownie.'));

(async () => {
  try { I = await api('?who=' + who); } catch (e) {
    if (e.message === 'shop-only') { $('#gt').textContent = 'LanUSB'; return shopOnly(); }
    $('#gt').textContent = 'LanUSB'; main.innerHTML = `<div class="fine"><div class="ok">⌛</div><h2>${T('Collegamento non disponibile', 'Link not available', 'Link nicht verfügbar', 'Lien indisponible', 'Enlace no disponible', 'Ligação não disponível', 'Link niet beschikbaar', 'Link niedostępny')}</h2><p class="muted">${esc(e.status ? e.message : location.protocol === 'https:' ? T('Controlla la connessione e riprova.', 'Check your connection and try again.', 'Bitte Verbindung prüfen und erneut versuchen.', 'Vérifiez la connexion et réessayez.', 'Comprueba la conexión y vuelve a intentarlo.', 'Verifique a ligação à internet e tente de novo.', 'Controleer je verbinding en probeer het opnieuw.', 'Sprawdź połączenie i spróbuj ponownie.') : T('Il telefono è collegato al Wi‑Fi giusto?', 'Is the phone on the right Wi‑Fi?', 'Ist das Telefon im richtigen WLAN?', 'Le téléphone est-il sur le bon Wi‑Fi ?', '¿El teléfono está en el Wi‑Fi correcto?', 'O telemóvel está no Wi‑Fi certo?', 'Zit de telefoon op de juiste wifi?', 'Czy telefon jest w odpowiedniej sieci Wi‑Fi?'))}</p></div>`; return;
  }
  document.title = I.title; $('#gt').textContent = I.title; $('#gs').textContent = I.server;
  shopWifi();
  // Chi riapre la pagina ritrova il suo ordine.
  const o = await api('/done/' + who).catch(() => ({}));
  if (o.done) end(o.name, o.number); else if (I.kind === 'take') take(); else give();
})();

/** Sul Wi‑Fi dei clienti: la finestrina che il telefono apre da solo a volte
    non dà le foto, e senza internet il telefono cambierebbe rete. */
function shopWifi() {
  if (!/[?&]wifi\b/.test(location.search)) return;
  const free = () => fetch('/api/v1/c-free', { method: 'POST', headers: { 'x-lanusb': '1' } }).catch(() => {});
  const ua = navigator.userAgent, mini = /; wv\)/.test(ua) || (/iPhone|iPad|iPod/.test(ua) && !/Safari\//.test(ua));
  if (!mini) { free(); return; }
  const b = document.createElement('details'), at = `http://${location.host}`; b.className = 'lowr shop'; main.before(b);
  b.innerHTML = `<summary>${T('Le foto non si aprono da qui?', 'Photos do not open from here?', 'Fotos öffnen sich hier nicht?', 'Les photos ne s’ouvrent pas ici ?', '¿Las fotos no se abren aquí?', 'As fotos não abrem aqui?', 'Gaan de foto’s hier niet open?', 'Zdjęcia się tu nie otwierają?')}</summary><p>${T('Tocca il pulsante, apri il browser del telefono e inquadra il secondo QR del cartello, oppure scrivi:', 'Tap the button, open your phone’s browser and scan the second QR code on the sign, or type:', 'Tippen Sie auf die Taste, öffnen Sie den Browser und scannen Sie den zweiten QR-Code auf dem Schild, oder geben Sie ein:', 'Touchez le bouton, ouvrez le navigateur du téléphone et scannez le deuxième QR code de l’affiche, ou écrivez :', 'Toca el botón, abre el navegador del teléfono y escanea el segundo QR del cartel, o escribe:', 'Toque no botão, abra o navegador do telemóvel e leia o segundo código QR do cartaz, ou escreva:', 'Tik op de knop, open de browser van je telefoon en scan de tweede QR-code op het bordje, of typ:', 'Dotknij przycisku, otwórz przeglądarkę w telefonie i zeskanuj drugi kod QR z tabliczki albo wpisz:')} <b>${esc(at)}</b></p><button class="btn block" type="button">${T('Continua nel browser', 'Continue in the browser', 'Im Browser fortfahren', 'Continuer dans le navigateur', 'Continuar en el navegador', 'Continuar no navegador', 'Verdergaan in de browser', 'Dalej w przeglądarce')}</button>`;
  b.querySelector('button').onclick = async (e) => { e.target.disabled = true; await free(); e.target.textContent = T('Fatto: ora apri il browser', 'Done: now open the browser', 'Fertig: jetzt den Browser öffnen', 'C’est fait : ouvrez le navigateur', 'Listo: abre el navegador', 'Pronto: agora abra o navegador', 'Klaar: open nu de browser', 'Gotowe: teraz otwórz przeglądarkę'); };
}

const who2 = () => `<label class="f">${T('Il tuo nome', 'Your name', 'Ihr Name', 'Votre nom', 'Tu nombre', 'O seu nome', 'Je naam', 'Twoje imię')}<input type="text" id="nm" maxlength="60" autocomplete="name" value="${esc(store.get('nm'))}"></label>
  <label class="f">${T('Telefono (facoltativo)', 'Phone (optional)', 'Telefon (optional)', 'Téléphone (facultatif)', 'Teléfono (opcional)', 'Telefone (opcional)', 'Telefoon (optioneel)', 'Telefon (opcjonalnie)')}<input type="tel" id="ph" maxlength="40" autocomplete="tel" value="${esc(store.get('ph'))}"></label><label class="f">${T('E‑mail (facoltativa)', 'E‑mail (optional)', 'E‑Mail (optional)', 'E‑mail (facultatif)', 'Correo electrónico (opcional)', 'E‑mail (opcional)', 'E‑mail (optioneel)', 'E‑mail (opcjonalnie)')}<input type="email" id="em" maxlength="120" autocomplete="email" value="${esc(store.get('em'))}"></label><details class="pv"><summary>${T('Come usiamo i tuoi dati', 'How we use your details', 'Wie wir Ihre Daten verwenden', 'Comment nous utilisons vos données', 'Cómo usamos tus datos', 'Como usamos os seus dados', 'Hoe we je gegevens gebruiken', 'Jak używamy Twoich danych')}</summary><p>${esc(I.privacy || T('Nome, contatti e foto servono solo per quest’ordine. Restano sul computer del negozio e si cancellano insieme all’ordine. Puoi chiedere al negozio di cancellarli prima.', 'Your name, contacts and photos are used only for this order. They stay on the shop’s computer and are deleted together with the order. You can ask the shop to delete them earlier.', 'Name, Kontaktdaten und Fotos werden nur für diesen Auftrag verwendet. Sie bleiben auf dem Computer des Geschäfts und werden zusammen mit dem Auftrag gelöscht. Sie können das Geschäft bitten, sie früher zu löschen.', 'Votre nom, vos coordonnées et vos photos ne servent qu’à cette commande. Ils restent sur l’ordinateur du magasin et sont supprimés avec la commande. Vous pouvez demander au magasin de les supprimer plus tôt.', 'Tu nombre, tus datos de contacto y tus fotos solo se usan para este pedido. Se quedan en el ordenador de la tienda y se borran junto con el pedido. Puedes pedir a la tienda que los borre antes.', 'O nome, os contactos e as fotos servem apenas para este pedido. Ficam no computador da loja e são eliminados juntamente com o pedido. Pode pedir à loja que os elimine antes.', 'Je naam, contactgegevens en foto’s worden alleen voor deze bestelling gebruikt. Ze blijven op de computer van de winkel en worden samen met de bestelling verwijderd. Je kunt de winkel vragen ze eerder te verwijderen.', 'Imię, dane kontaktowe i zdjęcia służą tylko do tego zamówienia. Pozostają na komputerze sklepu i są usuwane razem z zamówieniem. Możesz poprosić sklep o wcześniejsze usunięcie.') + (I.choose ? T(' Il negozio vede anche le foto che segni e poi togli.', ' The shop also sees the photos you mark and then remove.', ' Das Geschäft sieht auch die Fotos, die Sie markieren und wieder entfernen.', ' Le magasin voit aussi les photos que vous marquez puis retirez.', ' La tienda también ve las fotos que marcas y luego quitas.', ' A loja também vê as fotos que marca e depois retira.', ' De winkel ziet ook de foto’s die je markeert en weer weghaalt.', ' Sklep widzi też zdjęcia, które zaznaczysz, a potem usuniesz.') : ''))}</p></details>`;
/** I contatti scritti dal cliente; restano sul suo telefono per la prossima volta. */
const reach = () => { const o = { phone: $('#ph').value.trim(), email: $('#em').value.trim() }; store.set('ph', o.phone); store.set('em', o.email); return o; };
const note = (ph) => `<label class="f">${T('Richieste (facoltativo)', 'Requests (optional)', 'Wünsche (optional)', 'Demandes (facultatif)', 'Peticiones (opcional)', 'Pedidos (opcional)', 'Wensen (optioneel)', 'Uwagi (opcjonalnie)')}<textarea id="nt" rows="2" maxlength="1000" placeholder="${esc(ph)}"></textarea></label>`;

// --------------------------------------------------------- formato e copie

const money = (c) => `${(c / 100).toLocaleString(LANGS[LN], { minimumFractionDigits: 2, maximumFractionDigits: 2 })} ${I.currency || '€'}`;
/** Formato e copie: una scelta per tutte, e quella diversa di qualche foto. */
function ordering(paint) {
  // Con le foto comprese nel servizio una stampa in più si aggiunge solo se la si vuole.
  // Chi sceglie un formato solo per foto trova anche i combinati, come fossero formati.
  const known = () => { const l = [...I.formats, ...(I.pairs || []).filter((p) => p.a !== p.b).map((p) => ({ name: `${p.a} + ${p.b}`, price: p.price, parts: [p.a, p.b] }))]; return I.quota && l.length ? [{ name: '', price: 0 }, ...l] : l; };
  const digital = (n) => I.formats.some((f) => f.name === n && f.digital);
  /** Le righe dell'ordine: un combinato sono due, e un file basta una volta. */
  const lines = (c) => { const f = c.f && F.find((x) => x.name === c.f); return f ? (f.parts || [f.name]).map((n) => [n, digital(n) ? 1 : c.n]) : []; };
  /** Lo stesso conto di `combinati.rs`. */
  const cost = (l) => { const left = new Map(l), of = (n) => left.get(n) || 0; let c = l.reduce((a, [n, k]) => a + k * ((I.formats.find((f) => f.name === n) || {}).price || 0), 0); (I.pairs || []).forEach((p) => { const n = p.a === p.b ? Math.floor(of(p.a) / 2) : Math.min(of(p.a), of(p.b)); left.set(p.a, of(p.a) - n); left.set(p.b, of(p.b) - n); c -= n * p.off; }); return c; };
  let F = known(), draw = paint; const all = { f: F.length ? F[0].name : '', n: 1 }, by = new Map();
  const opts = (v) => F.map((x) => `<option ${x.name === v ? 'selected' : ''} value="${esc(x.name)}">${x.name ? esc(x.name) : T('Solo nel servizio', 'Package only', 'Nur im Paket', 'Seulement le forfait', 'Solo en el servicio', 'Só no serviço', 'Alleen in het pakket', 'Tylko w pakiecie')}${x.price && I.show === 'always' ? ` · ${money(x.price)}` : ''}</option>`).join('');
  const box = (c) => `<div class="fc"><label class="f">${T('Formato', 'Size', 'Format', 'Format', 'Formato', 'Formato', 'Formaat', 'Format')}<select>${opts(c.f)}</select></label><div class="f">${T('Copie', 'Copies', 'Abzüge', 'Tirages', 'Copias', 'Cópias', 'Aantal', 'Odbitki')}<div class="stp"><button type="button" data-n="-1" aria-label="−">−</button><b aria-live="polite">${c.n}</b><button type="button" data-n="1" aria-label="+">+</button></div></div></div>`;
  const wire = (r, c, ch) => { const one = () => (r.querySelector('.stp').parentElement.hidden = digital(c.f)); one(); r.querySelector('select').onchange = (e) => { c.f = e.target.value; one(); ch(); }; r.querySelectorAll('[data-n]').forEach((b) => (b.onclick = () => { c.n = Math.max(1, Math.min(99, c.n + +b.dataset.n)); r.querySelector('.stp b').textContent = c.n; ch(); })); };
  return {
    get on() { return F.length > 0; }, use(p) { draw = p; },
    /** Formati cambiati dal negozio: resta scelto quello che c'è ancora. */
    renew() { F = known(); const has = (f) => F.some((x) => x.name === f); if (!has(all.f)) all.f = F.length ? F[0].name : ''; by.forEach((c, k) => { if (!has(c.f)) by.delete(k); }); },
    of: (k) => by.get(k) || all, drop: (k) => by.delete(k),
    html: '<div id="fbox"></div>',
    wire() { $('#fbox').innerHTML = F.length ? `<div class="card" id="fa"><b>${T('Per tutte le foto', 'For all photos', 'Für alle Fotos', 'Pour toutes les photos', 'Para todas las fotos', 'Para todas as fotos', 'Voor alle foto’s', 'Dla wszystkich zdjęć')}</b>${box(all)}<p class="small muted" id="tot"></p></div>` : ''; if (F.length) wire($('#fa'), all, () => draw()); },
    total(keys) { if (!F.length) return; const all = keys.flatMap((k) => lines(this.of(k))), n = all.reduce((a, [f, k]) => a + (digital(f) ? 0 : k), 0), files = all.filter(([f]) => digital(f)).length, over = I.quota ? Math.max(0, keys.length - I.quota) : 0, c = over * (I.extra || 0) + keys.reduce((a, k) => a + cost(lines(this.of(k))), 0); $('#tot').textContent = `${files ? `${T('File digitali', 'Digital files', 'Digitale Dateien', 'Fichiers numériques', 'Archivos digitales', 'Ficheiros digitais', 'Digitale bestanden', 'Pliki cyfrowe')}: ${files} · ` : ''}${n} ${n === 1 ? T('stampa', 'print', 'Abzug', 'tirage', 'copia', 'impressão', 'afdruk', 'odbitka') : T('stampe', 'prints', 'Abzüge', 'tirages', 'copias', 'impressões', 'afdrukken', 'odbitki')}${c ? ` · ${money(c)} ${T('da pagare al banco', 'to pay at the counter', 'am Tresen zu zahlen', 'à régler au comptoir', 'a pagar en el mostrador', 'a pagar no balcão', 'te betalen aan de balie', 'do zapłaty przy ladzie')}` : I.show === 'never' ? ` · ${T('il totale te lo diciamo al banco', 'we will tell you the total at the counter', 'den Gesamtpreis nennen wir Ihnen am Tresen', 'nous vous indiquerons le total au comptoir', 'el total te lo decimos en el mostrador', 'dizemos-lhe o total no balcão', 'het totaal hoor je aan de balie', 'kwotę podamy przy ladzie')}` : ''}`; },
    tag(k) { const c = this.of(k); return !c.f && I.quota ? '✓' : digital(c.f) ? c.f : `${c.f} ×${c.n}`; },
    order: (names) => names.flatMap((k) => lines(by.get(k) || all).map(([format, copies]) => ({ file: k.name || k, format, copies }))),
    /** Una foto con formato o copie sue. */
    edit(k, src) {
      const c = { ...this.of(k) }, w = document.createElement('div'); w.className = 'shade'; w.innerHTML = `<div class="sheet" role="dialog" aria-modal="true"><div class="row">${src ? `<img src="${src}" alt="">` : ''}<b class="grow">${T('Solo questa foto', 'Only this photo', 'Nur dieses Foto', 'Seulement cette photo', 'Solo esta foto', 'Só esta foto', 'Alleen deze foto', 'Tylko to zdjęcie')}</b></div>${box(c)}<button class="btn primary block">OK</button></div>`; document.body.append(w);
      wire(w, c, () => {}); w.querySelector('.btn').onclick = () => { by.set(k, c); w.remove(); draw(); }; w.onclick = (e) => { if (e.target === w) w.remove(); }; w.querySelector('.btn').focus();
    },
  };
}

// ------------------------------------------------------------- manda foto

/** Lati di un formato in centimetri, dal nome («10×15», «13x18 lucida»). */
const sides = (f) => { const m = /(\d+(?:[.,]\d+)?)\s*[x×*]\s*(\d+(?:[.,]\d+)?)/i.exec(f || ''); if (!m) return null; const s = [m[1], m[2]].map((v) => parseFloat(v.replace(',', '.'))).sort((a, b) => a - b); return s[0] >= 2 && s[1] <= 200 ? s : null; };
/** Una foto da pochi punti si vedrebbe sgranata: '' se va bene, altrimenti fin dove arriva. */
function tooSmall(px, format) {
  if (!px) return ''; const [a, b] = [Math.min(...px), Math.max(...px)], s = sides(format), dpi = Math.min(a / (s || [10])[0], b / (s || [0, 15])[1]) * 2.54;
  if (dpi >= (s ? 100 : 120)) return ''; const cm = (v) => Math.max(1, Math.floor(v / 150 * 2.54)); return `${cm(a)}×${cm(b)} cm`;
}

const fmt = (b) => (b >= 1e6 ? (b / 1e6).toFixed(1) + ' MB' : Math.max(1, Math.round(b / 1e3)) + ' KB');

// Con sole immagini in `accept` il telefono apre la galleria: basta un PDF o
// un video nell'elenco e Android apre le cartelle dei file. Quindi due pulsanti.
function take() {
  const list = []; let busy = false, lock = null; const ord = ordering(() => paint());
  main.innerHTML = `<label class="pickbox"><span class="big">📷</span><b>${T('Scegli le foto', 'Choose photos', 'Fotos auswählen', 'Choisir les photos', 'Elige las fotos', 'Escolher fotos', 'Kies foto’s', 'Wybierz zdjęcia')}</b><span class="small muted">${T('Dalla galleria, anche tante insieme', 'From your gallery, many at once', 'Aus der Galerie, auch viele auf einmal', 'Depuis la galerie, plusieurs à la fois', 'De la galería, muchas a la vez', 'Da galeria, muitas de uma vez', 'Uit je galerij, veel tegelijk', 'Z galerii, wiele naraz')}</span><input type="file" id="fl" multiple accept="${/iP(hone|ad|od)|Macintosh/.test(navigator.userAgent) ? 'image/jpeg,image/png' : 'image/*'}"></label>
    <label class="btn block docs">📄 ${T('PDF, video o altri file', 'PDFs, videos or other files', 'PDFs, Videos oder andere Dateien', 'PDF, vidéos ou autres fichiers', 'PDF, vídeos u otros archivos', 'PDF, vídeos ou outros ficheiros', 'Pdf’s, video’s of andere bestanden', 'PDF, filmy lub inne pliki')}<input type="file" id="fd" multiple accept="${I.types.map((x) => '.' + x).join(',')},application/pdf,video/mp4,video/quicktime"></label>
    <div class="gg" id="gg"></div><p class="small muted center" id="st"></p><p class="lowr" id="lw" role="status" hidden></p>${ord.html}<div class="card">${who2()}${note(T('Es. 10×15, 2 copie di ognuna, lucide', 'E.g. 4×6 in, 2 copies each, glossy', 'Z. B. 10×15, je 2 Abzüge, glänzend', 'Ex. 10×15, 2 tirages de chaque, brillant', 'Ej. 10×15, 2 copias de cada una, brillo', 'Ex.: 10×15, 2 cópias de cada, brilhante', 'Bijv. 10×15, 2 van elk, glanzend', 'Np. 10×15, po 2 sztuki, błysk'))}</div>
    <p class="small muted center">${T(`Le tue foto restano in negozio e si cancellano dopo ${I.keep_days} giorni.`, `Your photos stay in the shop and are deleted after ${I.keep_days} days.`, `Ihre Fotos bleiben im Geschäft und werden nach ${I.keep_days} Tagen gelöscht.`, `Vos photos restent au magasin et sont effacées après ${I.keep_days} jours.`, `Tus fotos se quedan en la tienda y se borran a los ${I.keep_days} días.`, `As suas fotos ficam na loja e são eliminadas após ${I.keep_days} dias.`, `Je foto’s blijven in de winkel en worden na ${I.keep_days} dagen verwijderd.`, `Zdjęcia zostają w sklepie i są usuwane po ${I.keep_days} dniach.`)}</p>
    <div class="cbar"><button class="btn primary" id="go" disabled></button></div>`;
  const good = () => list.filter((x) => x.done && !x.gone), wait = () => list.filter((x) => !x.done && !x.bad && !x.gone);
  const paint = () => {
    const g = good().length, w = wait().length, b = $('#go'); if (!b) return;
    b.disabled = !g || w > 0; b.textContent = w ? T(`Invio… ne restano ${w}`, `Sending… ${w} left`, `Senden… noch ${w}`, `Envoi… reste ${w}`, `Enviando… quedan ${w}`, `A enviar… faltam ${w}`, `Verzenden… nog ${w}`, `Wysyłanie… zostało ${w}`) : g ? T(`Ho finito (${g})`, `I'm done (${g})`, `Fertig (${g})`, `J'ai fini (${g})`, `He terminado (${g})`, `Terminei (${g})`, `Ik ben klaar (${g})`, `Gotowe (${g})`) : T('Prima scegli le foto', 'Choose photos first', 'Zuerst Fotos wählen', "D'abord, choisissez les photos", 'Primero elige las fotos', 'Escolha primeiro as fotos', 'Kies eerst foto’s', 'Najpierw wybierz zdjęcia');
    list.forEach((x) => { x.el.querySelector('.tag').textContent = ord.on ? ord.tag(x) : ''; }); ord.total(good());
    const low = list.filter((x) => { if (x.gone) return false; const l = tooSmall(x.px, ord.on ? ord.of(x).f : ''); x.low = l; x.el.classList.toggle('low', !!l); x.el.title = l; return l; }), lw = $('#lw'); lw.hidden = !low.length;
    if (low.length) lw.innerHTML = `<b>⚠ ${low.length === 1 ? T('Una foto ha una risoluzione molto bassa', 'One photo has a very low resolution', 'Ein Foto hat eine sehr niedrige Auflösung', 'Une photo a une résolution très faible', 'Una foto tiene una resolución muy baja', 'Uma foto tem uma resolução muito baixa', 'Eén foto heeft een erg lage resolutie', 'Jedno zdjęcie ma bardzo niską rozdzielczość') : T(`${low.length} foto hanno una risoluzione molto bassa`, `${low.length} photos have a very low resolution`, `${low.length} Fotos haben eine sehr niedrige Auflösung`, `${low.length} photos ont une résolution très faible`, `${low.length} fotos tienen una resolución muy baja`, `${low.length} fotos têm uma resolução muito baixa`, `${low.length} foto’s hebben een erg lage resolutie`, `Zdjęcia o bardzo niskiej rozdzielczości: ${low.length}`)}</b><br>${low.length === 1 ? T(`Stampata verrebbe sgranata: va bene fino a circa ${low[0].low}. `, `It would look grainy in print: fine up to about ${low[0].low}. `, `Gedruckt wäre es unscharf: gut bis etwa ${low[0].low}. `, `Le tirage serait pixellisé : correct jusqu’à ${low[0].low} environ. `, `Impresa se vería pixelada: bien hasta unos ${low[0].low}. `, `Impressa ficaria com grão: boa até cerca de ${low[0].low}. `, `Afgedrukt zou hij korrelig zijn: goed tot ongeveer ${low[0].low}. `, `Na wydruku będzie nieostre: dobre do około ${low[0].low}. `) : T('Stampate verrebbero sgranate. ', 'They would look grainy in print. ', 'Gedruckt wären sie unscharf. ', 'Les tirages seraient pixellisés. ', 'Impresas se verían pixeladas. ', 'Impressas ficariam com grão. ', 'Afgedrukt zouden ze korrelig zijn. ', 'Na wydruku będą nieostre. ')}${T('Se hai l’originale (non quello ricevuto in chat), manda quello.', 'If you have the original (not the one received in a chat), send that one.', 'Wenn Sie das Original haben (nicht das aus dem Chat), senden Sie bitte dieses.', 'Si vous avez l’original (pas celui reçu par messagerie), envoyez-le.', 'Si tienes el original (no el recibido por chat), envía ese.', 'Se tiver a original (não a recebida num chat), envie essa.', 'Heb je het origineel (niet dat uit een chat), stuur dan dat.', 'Jeśli masz oryginał (nie z czatu), wyślij właśnie jego.')}`;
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
      try { await send(x); x.done = true; } catch (e) { x.bad = true; x.el.classList.add('bad'); if (!x.gone) toast(`${x.f.name}: ${e.status ? e.message : T('rete assente, tocca per riprovare', 'no network, tap to retry', 'kein Netz, zum Wiederholen tippen', 'pas de réseau, touchez pour réessayer', 'sin red, toca para reintentar', 'sem rede, toque para repetir', 'geen netwerk, tik om opnieuw te proberen', 'brak sieci, dotknij, aby ponowić')}`); }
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
  $('#fl').onchange = $('#fd').onchange = async (e) => {
    const got = [...e.target.files]; e.target.value = '';
    for (const one of got) {
      const f = await plain(one);
      const name = f.name.replace(/[\\/:*?"<>|\u0000-\u001f]/g, '_').replace(/^\.+/, '').slice(-120) || 'foto.jpg', ext = (name.split('.').pop() || '').toLowerCase();
      if (!I.types.includes(ext) || f.size > I.max_file || !f.size) { toast(`${f.name}: ${T('non si può mandare', 'cannot be sent', 'kann nicht gesendet werden', "ne peut pas être envoyé", 'no se puede enviar', 'não pode ser enviado', 'kan niet worden verzonden', 'nie można wysłać')}`); continue; }
      const el = document.createElement('div'); el.className = 'gp up'; el.innerHTML = `<span class="nm">${esc(f.name)}</span><i class="pb"></i><button class="x" aria-label="${T('Togli', 'Remove', 'Entfernen', 'Retirer', 'Quitar', 'Remover', 'Weghalen', 'Usuń')}">✕</button><span class="tag"></span>`;
      const x = { f, name, el }; list.push(x); $('#gg').append(el);
      if (/^image\//.test(f.type)) { const im = new Image(), u = URL.createObjectURL(f); im.onload = () => { el.prepend(im); x.px = [im.naturalWidth, im.naturalHeight]; paint(); }; im.onerror = () => URL.revokeObjectURL(u); im.src = u; im.alt = ''; }
      el.querySelector('.x').onclick = (ev) => { ev.stopPropagation(); const sent = x.done; x.gone = true; if (x.req) x.req.abort(); el.remove(); paint(); if (sent || x.req) api(`/up/${who}/${encodeURIComponent(x.name)}`, { method: 'DELETE' }).catch(() => {}); };
      el.onclick = () => { if (x.bad) { x.bad = false; el.classList.remove('bad'); el.classList.add('up'); paint(); work(); } else if (ord.on) ord.edit(x, el.querySelector('img') && el.querySelector('img').src); };
      paint(); work();
    }
  };
  $('#go').onclick = async () => {
    const n = $('#nm').value.trim(); if (!n) { $('#nm').focus(); return toast(T('Scrivi il tuo nome: serve al banco per trovarti', 'Write your name so the shop can find you', 'Bitte Namen angeben, damit wir Sie finden', 'Écrivez votre nom pour vous retrouver', 'Escribe tu nombre para encontrarte', 'Escreva o seu nome para a loja o encontrar', 'Vul je naam in zodat de winkel je kan vinden', 'Wpisz imię, żeby sklep Cię odnalazł')); }
    store.set('nm', n); $('#go').disabled = true;
    let o; try { o = await api('/done/' + who, { method: 'POST', json: { name: n, ...reach(), note: $('#nt').value, order: ord.order(good()), low: good().filter((x) => x.low).map((x) => x.name), rev: I.rev } }); } catch (e) { if (e.status === 409 && await sync()) return changed(); toast(e.message); return paint(); }
    end(n, o.number);
  };
  ord.wire(); paint(); live = () => { ord.renew(); ord.wire(); paint(); };
}

function end(n, number) {
  live = null; if (number) store.set('no', number);
  $('#toast').classList.remove('on');
  const title = I.kind === 'take' ? T('Foto arrivate', 'Photos received', 'Fotos angekommen', 'Photos reçues', 'Fotos recibidas', 'Fotos recebidas', 'Foto’s ontvangen', 'Zdjęcia odebrane') : T('Scelta mandata', 'Choice sent', 'Auswahl gesendet', 'Choix envoyé', 'Selección enviada', 'Escolha enviada', 'Keuze verzonden', 'Wybór wysłany');
  scrollTo(0, 0);
  main.innerHTML = `<div class="fine"><div class="ok">✓</div><h2>${title}</h2>${number ? `<div class="num"><span>${T('Ordine', 'Order', 'Auftrag', 'Commande', 'Pedido', 'Pedido', 'Bestelling', 'Zamówienie')}</span><b>${number}</b></div>` : ''}<p>${T('Grazie', 'Thank you', 'Danke', 'Merci', 'Gracias', 'Obrigado', 'Bedankt', 'Dziękujemy')}, <b>${esc(n)}</b>. ${T('Tieni aperta questa pagina: ti dice quando è pronto.', 'Keep this page open: it tells you when it is ready.', 'Lassen Sie diese Seite offen: Sie sagt Ihnen, wann alles fertig ist.', 'Gardez cette page ouverte : elle vous dira quand ce sera prêt.', 'Deja esta página abierta: te avisará cuando esté listo.', 'Deixe esta página aberta: avisa quando estiver pronto.', 'Laat deze pagina open: hier zie je wanneer het klaar is.', 'Zostaw tę stronę otwartą: powie, kiedy będzie gotowe.')}</p><p><a class="btn" href="${API}/register/${who}" target="_blank" rel="noopener">${T('Riepilogo in PDF', 'Summary as PDF', 'Übersicht als PDF', 'Récapitulatif en PDF', 'Resumen en PDF', 'Resumo em PDF', 'Overzicht als PDF', 'Podsumowanie w PDF')}</a></p></div>
    <div class="stack"><button class="btn block primary" id="more">${I.kind === 'take' ? T('Aggiungi altre foto', 'Add more photos', 'Weitere Fotos hinzufügen', "Ajouter d'autres photos", 'Añadir más fotos', 'Adicionar mais fotos', 'Meer foto’s toevoegen', 'Dodaj więcej zdjęć') : T('Torna alle foto', 'Back to the photos', 'Zurück zu den Fotos', 'Retour aux photos', 'Volver a las fotos', 'Voltar às fotos', 'Terug naar de foto’s', 'Wróć do zdjęć')}</button></div>`;
  // Il negozio preme «Pronto».
  const box = $('.fine'), watch = async () => { if (!box.isConnected) return; const o = await api('/done/' + who).catch(() => null); if (o && o.ready && box.isConnected) { box.classList.add('rdy'); box.querySelector('.ok').textContent = '🎉'; box.querySelector('h2').textContent = T('È tutto pronto!', 'All ready!', 'Alles fertig!', 'Tout est prêt !', '¡Todo listo!', 'Tudo pronto!', 'Alles klaar!', 'Wszystko gotowe!'); box.querySelector('p').textContent = T('Passa al banco a ritirare.', 'Come to the counter to collect.', 'Bitte am Tresen abholen.', 'Venez retirer au comptoir.', 'Pasa por el mostrador a recogerlo.', 'Passe pelo balcão para levantar.', 'Kom het ophalen aan de balie.', 'Zapraszamy do lady po odbiór.'); document.title = '🎉 ' + I.title; if (navigator.vibrate) navigator.vibrate([200, 100, 200]); return; } setTimeout(watch, 6000); };
  watch(); document.onvisibilitychange = () => { if (!document.hidden && !box.classList.contains('rdy') && box.isConnected) watch(); };
  $('#more').onclick = async () => { await sync(); if (I.kind === 'take') take(); else give(); };
}

// --------------------------------------------------------- guarda e scegli

/** Senza permesso di scaricare: uno screenshot non si può impedire, ma ci si
 *  legge sopra di chi è, e la foto si sfoca quando si esce dalla pagina. */
function shield() {
  const on = !I.download; document.body.classList.toggle('safe', on); if (!on) return;
  const no = store.get('no'), t = [I.title, store.get('nm'), no && `n. ${no}`].filter(Boolean).join(' · ').slice(0, 60), w = 90 + t.length * 8;
  const s = `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="110"><g font-family="system-ui,sans-serif" font-size="13" font-weight="600" text-anchor="middle" fill="#fff" fill-opacity=".5" stroke="#000" stroke-opacity=".25" stroke-width=".6"><text transform="translate(${w / 2} 58) rotate(-20)">${esc(t)}</text></g></svg>`;
  document.documentElement.style.setProperty('--wm', `url("data:image/svg+xml,${encodeURIComponent(s).replace(/'/g, '%27')}")`);
}
const away = (on) => document.body.classList.toggle('away', on);
document.addEventListener('visibilitychange', () => away(document.hidden)); addEventListener('pagehide', () => away(true)); addEventListener('pageshow', () => away(false));
addEventListener('blur', () => { if (!/^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement.tagName)) away(true); }); addEventListener('focus', () => away(false)); addEventListener('pointerdown', () => away(false), true);
document.addEventListener('contextmenu', (e) => { if (document.body.classList.contains('safe') && e.target.closest('.gp, .view')) e.preventDefault(); });

function give(was) {
  let sel; try { sel = new Set(JSON.parse(store.get('sel') || '[]')); } catch (_) { sel = new Set(); }
  // Segnate e poi tolte: il negozio le vede, sotto la scelta.
  let off; try { off = new Set(JSON.parse(store.get('off') || '[]')); } catch (_) { off = new Set(); }
  const ord = was || ordering(() => paint()), f = I.files, src = (n, big) => `${API}/file/${encodeURIComponent(n)}?r=${I.rev || 0}&${big && I.download && /\.(jpe?g|png|webp|gif|avif)$/i.test(n) ? 'inline=1' : big && I.mark ? 'thumb=3' : 'thumb=1'}`;
  // I gruppi del negozio: un titolo dove cominciano.
  const heads = new Map(); { let at = 0; (I.groups || []).forEach((g) => { heads.set(at, `<h3 class="gh">${esc(g.name || T('Altre foto', 'Other photos', 'Weitere Fotos', 'Autres photos', 'Otras fotos', 'Outras fotos', 'Andere foto’s', 'Inne zdjęcia'))} <span>${g.n}</span></h3>`); at += g.n; }); }
  const kept = [$('#nm'), $('#nt')].map((x) => (x && was ? x.value : null)); shield(); if (was) { ord.use(() => paint()); ord.renew(); }
  main.innerHTML = `${f.length ? '' : `<div class="fine"><h2>${T('Ancora nessuna foto', 'No photos yet', 'Noch keine Fotos', 'Pas encore de photos', 'Todavía no hay fotos', 'Ainda não há fotos', 'Nog geen foto’s', 'Nie ma jeszcze zdjęć')}</h2></div>`}${I.choose && f.length ? `<p class="note">${T('Tocca il cuore sulle foto che vuoi, poi manda la scelta.', 'Tap the heart on the photos you want, then send your choice.', 'Tippen Sie auf das Herz der gewünschten Fotos und senden Sie die Auswahl.', 'Touchez le cœur des photos voulues, puis envoyez votre choix.', 'Toca el corazón de las fotos que quieras y envía la selección.', 'Toque no coração das fotos que quer e envie a sua escolha.', 'Tik op het hartje bij de foto’s die je wilt en stuur je keuze.', 'Dotknij serca przy wybranych zdjęciach i wyślij wybór.')}</p>` : ''}
    ${I.choose && I.quota && f.length ? '<p class="note" id="pk" role="status"></p>' : ''}
    ${I.download && f.length ? `<p><a class="btn block" id="all" href="${API}/zip" download>⬇ ${T('Scarica tutte', 'Download all', 'Alle herunterladen', 'Tout télécharger', 'Descargar todas', 'Transferir todas', 'Alles downloaden', 'Pobierz wszystkie')} (${f.length} · ${fmt(f.reduce((a, x) => a + x.size, 0))})</a></p>` : ''}
    ${!I.download && f.length ? `<p class="small muted center">🔒 ${T('Anteprime protette: le foto pulite te le dà il negozio.', 'Protected previews: the shop gives you the clean photos.', 'Geschützte Vorschau: die sauberen Fotos bekommen Sie im Geschäft.', 'Aperçus protégés : le magasin vous remet les photos nettes.', 'Vistas previas protegidas: la tienda te da las fotos limpias.', 'Pré-visualizações protegidas: a loja entrega-lhe as fotos limpas.', 'Beveiligde voorbeelden: de winkel geeft je de schone foto’s.', 'Podglądy chronione: czyste zdjęcia dostaniesz w sklepie.')}</p>` : ''}
    <div class="gg">${f.map((x, i) => `${heads.get(i) || ''}<div class="cellg"><button class="gp" data-i="${i}" aria-label="${esc(x.name)}"><img loading="lazy" src="${esc(src(x.name))}" alt=""><span class="nm">${esc(x.name)}</span></button>${I.choose ? `<button class="h ${sel.has(x.name) ? 'on' : ''}" data-h="${i}" aria-pressed="${sel.has(x.name)}" aria-label="${T('Scegli', 'Choose', 'Wählen', 'Choisir', 'Elegir', 'Escolher', 'Kiezen', 'Wybierz')} ${esc(x.name)}">♥</button><span class="tag" data-t="${i}" hidden></span>` : ''}</div>`).join('')}</div>
    ${I.choose ? `<div class="gap"></div>${ord.html}<div class="card">${who2()}${note(T('Es. la seconda in bianco e nero', 'E.g. the second one in black and white', 'Z. B. das zweite in Schwarzweiß', 'Ex. la deuxième en noir et blanc', 'Ej. la segunda en blanco y negro', 'Ex.: a segunda a preto e branco', 'Bijv. de tweede in zwart-wit', 'Np. drugie czarno-białe'))}</div><div class="cbar"><button class="btn primary" id="go"></button></div>` : ''}`;
  main.querySelectorAll('.gp > img').forEach((im) => (im.onerror = () => im.remove())); kept.forEach((v, i) => { const x = [$('#nm'), $('#nt')][i]; if (x && v !== null) x.value = v; });
  if ($('#nm')) $('#nm').onchange = (e) => { store.set('nm', e.target.value.trim()); shield(); };
  const paint = () => {
    store.set('sel', JSON.stringify([...sel])); main.querySelectorAll('[data-h]').forEach((b) => { const on = sel.has(f[b.dataset.h].name); b.classList.toggle('on', on); b.setAttribute('aria-pressed', on); });
    const b = $('#go'), n = f.filter((x) => sel.has(x.name)).length, pk = $('#pk'), over = Math.max(0, n - I.quota);
    if (pk) pk.innerHTML = `<b>${n} / ${I.quota}</b> ${T('comprese nel servizio', 'included in the package', 'im Paket enthalten', 'comprises dans le forfait', 'incluidas en el servicio', 'incluídas no serviço', 'inbegrepen in het pakket', 'w pakiecie')}${over ? ` · <b>+${over}</b>${I.extra && I.show === 'always' ? ` × ${money(I.extra)} = <b>${money(over * I.extra)}</b>` : ''}` : ''}`;
    { main.querySelectorAll('[data-t]').forEach((t) => { const k = f[t.dataset.t].name; t.hidden = !ord.on || !sel.has(k); t.textContent = ord.tag(k); }); ord.total(f.filter((x) => sel.has(x.name)).map((x) => x.name)); const vf = $('#vf'); if (vf && vf.dataset.k) vf.textContent = ord.tag(vf.dataset.k); } if (b) { b.disabled = !n; b.textContent = n ? T(`Manda la scelta (${n})`, `Send choice (${n})`, `Auswahl senden (${n})`, `Envoyer le choix (${n})`, `Enviar selección (${n})`, `Enviar escolha (${n})`, `Keuze verzenden (${n})`, `Wyślij wybór (${n})`) : T('Scegli almeno una foto', 'Choose at least one photo', 'Mindestens ein Foto wählen', 'Choisissez au moins une photo', 'Elige al menos una foto', 'Escolha pelo menos uma foto', 'Kies minstens één foto', 'Wybierz co najmniej jedno zdjęcie'); }
  };
  const flip = (n) => { if (sel.has(n)) { sel.delete(n); off.add(n); } else { sel.add(n); off.delete(n); } store.set('off', JSON.stringify([...off])); if (navigator.vibrate) navigator.vibrate(15); paint(); };
  main.querySelectorAll('[data-h]').forEach((b) => (b.onclick = () => flip(f[b.dataset.h].name)));
  main.querySelectorAll('[data-i]').forEach((b) => (b.onclick = () => view(+b.dataset.i)));
  const view = (i) => {
    const v = document.createElement('div'); v.className = 'view'; v.setAttribute('role', 'dialog'); v.innerHTML = `<div class="cnt"></div><div class="pic"><img alt=""></div><div class="ctl"><button class="btn" data-g="-1" aria-label="${T('Precedente', 'Previous', 'Zurück', 'Précédente', 'Anterior', 'Anterior', 'Vorige', 'Poprzednie')}">‹</button>${I.choose ? '<button class="btn" id="vh">♥</button>' : ''}${ord.on ? '<button class="btn" id="vf" hidden></button>' : ''}${I.download ? `<a class="btn" id="vd" download>⬇</a>` : ''}<button class="btn" id="vx">✕</button><button class="btn" data-g="1" aria-label="${T('Successiva', 'Next', 'Weiter', 'Suivante', 'Siguiente', 'Seguinte', 'Volgende', 'Następne')}">›</button></div>`; document.body.append(v);
    const show = () => { const n = f[i].name; v.querySelector('.cnt').textContent = `${i + 1} / ${f.length}`; const im = v.querySelector('img'); im.src = src(n); const big = src(n, true); if (big !== im.getAttribute('src')) { const j = new Image(); j.onload = () => { if (f[i].name === n) im.src = big; }; j.src = big; } const h = $('#vh', v); if (h) { h.classList.toggle('on', sel.has(n)); h.setAttribute('aria-label', T('Scegli', 'Choose', 'Wählen', 'Choisir', 'Elegir', 'Escolher', 'Kiezen', 'Wybierz')); } const vf = $('#vf', v); if (vf) { vf.hidden = !sel.has(n); vf.dataset.k = n; vf.textContent = ord.tag(n); vf.onclick = () => ord.edit(n, src(n)); } const d = $('#vd', v); if (d) d.href = `${API}/file/${encodeURIComponent(n)}`; };
    const go = (k) => { i = (i + k + f.length) % f.length; show(); }, close = () => { v.remove(); removeEventListener('keydown', key); removeEventListener('popstate', close); }, back = () => { history.back(); };
    const key = (e) => { if (e.key === 'Escape') back(); if (e.key === 'ArrowLeft') go(-1); if (e.key === 'ArrowRight') go(1); };
    // Il tasto «indietro» del telefono chiude la foto, non la pagina.
    history.pushState(1, ''); addEventListener('popstate', close); addEventListener('keydown', key);
    v.querySelectorAll('[data-g]').forEach((b) => (b.onclick = () => go(+b.dataset.g))); $('#vx', v).onclick = back; if ($('#vh', v)) $('#vh', v).onclick = () => { flip(f[i].name); show(); };
    let x0 = null; const p = v.querySelector('.pic'); p.ontouchstart = (e) => { x0 = e.touches.length === 1 ? e.touches[0].clientX : null; }; p.ontouchend = (e) => { if (x0 === null || (window.visualViewport && visualViewport.scale > 1.05)) return; const d = e.changedTouches[0].clientX - x0; if (Math.abs(d) > 50) go(d < 0 ? 1 : -1); x0 = null; };
    show(); $('#vx', v).focus();
  };
  if ($('#go')) $('#go').onclick = async () => {
    const n = $('#nm').value.trim(); if (!n) { $('#nm').focus(); return toast(T('Scrivi il tuo nome', 'Write your name', 'Bitte Namen angeben', 'Écrivez votre nom', 'Escribe tu nombre', 'Escreva o seu nome', 'Vul je naam in', 'Wpisz swoje imię')); }
    store.set('nm', n); $('#go').disabled = true;
    let o; try { o = await api('/done/' + who, { method: 'POST', json: { name: n, ...reach(), note: $('#nt').value, picks: f.filter((x) => sel.has(x.name)).map((x) => x.name), dropped: [...off].filter((x) => !sel.has(x)), order: ord.order(f.filter((x) => sel.has(x.name)).map((x) => x.name)), rev: I.rev } }); } catch (e) { if (e.status === 409 && await sync()) return changed(); toast(e.message); return paint(); }
    end(n, o.number);
  };
  if (I.choose) { if (f.length) ord.wire(); paint(); }
  live = () => give(ord);
}
