// LanUSB · appunti condivisi tra i PC.
'use strict';

const CLIP_WHAT = {
  text: (l) => L('Testo', 'Text'), image: (l) => L(`Immagine · ${size(l.size)}`, `Picture · ${size(l.size)}`),
  files: (l) => `${l.count === 1 ? L('1 file', '1 file') : L(`${num(l.count)} elementi`, `${num(l.count)} items`)} · ${size(l.size)}`,
  too_big: (l) => L(`Troppo grande per essere condiviso${l.size ? ` (${size(l.size)})` : ''}`, `Too big to be shared${l.size ? ` (${size(l.size)})` : ''}`),
};

async function clipBox(box, alive) {
  if (!(await features()).includes('clip')) { box.innerHTML = ''; return; }
  let { settings: st } = await call('/api/clip', { fresh: true }), people = [], shown = '';
  const all = () => st.with.includes('*');
  const has = (n) => st.with.some((w) => w.toLowerCase() === n.toLowerCase());
  box.innerHTML = `<section class="card clip"><div class="clip-h"><h2>${L('Appunti condivisi', 'Shared clipboard')}</h2>${swHtml('clip-on', st.on, L('Appunti condivisi', 'Shared clipboard'))}</div>
    <p class="meta">${L('Copi su un PC e incolli sull\'altro, subito: testo, immagini, file e cartelle. Vanno accesi su ogni PC che partecipa; il passaggio è cifrato e il server non salva niente.', 'Copy on one PC and paste on the other, at once: text, pictures, files and folders. Turn it on on every PC that takes part; the transfer is encrypted and the server stores nothing.')}</p>
    <div id="cb-more" class="fold"><div>
      <div class="clip-w" id="cb-w"></div>
      <div class="lbl">${L('Con chi', 'With whom')}</div><div class="people" id="cb-people"></div>
      <div class="clip-o"><label><input type="checkbox" id="cb-img"> ${L('Immagini', 'Pictures')}</label><label><input type="checkbox" id="cb-files"> ${L('File e cartelle', 'Files and folders')}</label>
        <label>${L('fino a', 'up to')} <select id="cb-max">${[50, 100, 250, 500, 1000, 2000, 5000].map((m) => `<option value="${m}">${m < 1000 ? m + ' MB' : m / 1000 + ' GB'}</option>`).join('')}</select></label></div>
      <p class="meta">${L('Le password copiate da un gestore di password non partono, se il programma le segnala come riservate (lo fanno quasi tutti).', 'Passwords copied from a password manager are not sent, if the program marks them as private (almost all do).')}</p>
    </div></div></section>`;
  const on = $('input[name=clip-on]', box), max = $('#cb-max');
  if (![...max.options].some((o) => +o.value === st.max_mb)) max.add(new Option(`${num(st.max_mb)} MB`, st.max_mb));
  const paint = () => {
    on.checked = st.on;
    $('#cb-more').classList.toggle('open', st.on);
    $('#cb-more').inert = !st.on;
    $('#cb-img').checked = st.images;
    $('#cb-files').checked = st.files;
    max.value = st.max_mb;
    max.disabled = !st.files;
    const chip = (n, label, small, sel, dot) => `<span class="person${sel ? ' on' : ''}"><button type="button" data-cp="${esc(n)}" aria-pressed="${sel}"><i class="dot ${dot ? 'on' : ''}"></i>${esc(label)}<small>${small}</small></button></span>`;
    $('#cb-people').innerHTML = chip('*', L('Tutti i PC', 'All PCs'), L('anche quelli abbinati dopo', 'also those paired later'), all(), true)
      + people.map((p) => { const sel = has(p.name) || (all() && !p.phone); return chip(p.name, p.name, p.phone ? L('telefono: si copia dalla sua pagina', 'phone: copy from its page') : p.clip ? L('li ha accesi', 'has it on') : p.online ? L('non li ha accesi', 'does not have it on') : L('spento', 'off'), sel, p.clip); }).join('');
    $('#cb-people').querySelectorAll('[data-cp]').forEach((b) => (b.onclick = () => {
      const n = b.dataset.cp;
      const phones = people.filter((p) => p.phone && has(p.name)).map((p) => p.name);
      if (n === '*') st.with = all() ? phones : ['*', ...phones];
      else if (all() && !people.find((p) => p.name === n).phone) st.with = [...people.filter((p) => !p.phone && p.name !== n).map((p) => p.name), ...phones];
      else st.with = has(n) ? st.with.filter((w) => w.toLowerCase() !== n.toLowerCase()) : [...st.with, n];
      save();
    }));
  };
  const save = async () => {
    paint();
    const r = await act(() => call('/api/clip', { method: 'PUT', json: st }));
    if (r) st = r;
    setTimeout(live, 1300);
  };
  on.onchange = () => { st.on = on.checked; if (st.on && !st.with.length) st.with = ['*']; save(); };
  $('#cb-img').onchange = (e) => { st.images = e.target.checked; save(); };
  $('#cb-files').onchange = (e) => { st.files = e.target.checked; save(); };
  max.onchange = () => { st.max_mb = +max.value; save(); };

  // Chi c'è e l'ultima copia passata.
  let timer = 0, lastAt = null, off = false;
  async function live() {
    clearTimeout(timer);
    if (!alive()) return;
    timer = setTimeout(live, document.hidden ? 5000 : 1500);
    if (!st.on) return;
    const { state: s, agent } = await call('/api/clip', { fresh: true }).catch(() => ({ state: null }));
    if (!alive() || !s) return;
    const l = s.last, moving = s.moving;
    const text = agent === false ? `<b class="bad">${L('L\'icona di LanUSB vicino all\'orologio non è attiva', 'The LanUSB icon near the clock is not running')}</b><small>${L('Senza, gli appunti non passano:', 'Without it nothing is shared:')} <a href="#/diagnostica">${L('Diagnostica', 'Diagnostics')}</a></small>`
      : off ? `<b class="bad">${L('Il canale cifrato del server è spento', 'The server\'s encrypted channel is off')}</b><small>${L('si riaccende dalle impostazioni del server, alla voce «USB fisico cifrato»', 'turn it back on in the server settings, under "Encrypted physical USB"')}</small>`
      : s.error ? `<b class="bad">${L('Su questo PC non funzionano', 'Not working on this PC')}</b><small>${esc(s.error)}</small>`
      : moving ? `<b>${L('Trasferimento dei file copiati', 'Transferring the copied files')}…</b><small>${size(moving[0])} / ${size(moving[1])}</small><span class="bar"><i style="width:${((moving[0] / Math.max(1, moving[1])) * 100).toFixed(1)}%"></i></span>`
      : l ? `<b>${(CLIP_WHAT[l.what] || CLIP_WHAT.text)(l)}</b><small>${l.from ? L(`da ${esc(l.from)}: incolla quando vuoi`, `from ${esc(l.from)}: paste whenever you like`) : l.what === 'too_big' ? L('alza la misura massima qui sotto, o usa «Invia a un PC»', 'raise the largest size below, or use "Send to a PC"') : l.to.length ? L(`copiato qui, pronto su ${esc(l.to.join(', '))}`, `copied here, ready on ${esc(l.to.join(', '))}`) : L('copiato qui: nessun altro PC collegato', 'copied here: no other PC connected')} · ${ago(l.at)}</small>`
      : `<b>${s.who.length ? L('Pronti', 'Ready') : L('In attesa di un altro PC', 'Waiting for another PC')}</b><small>${s.who.length ? L('copia qualcosa per provare', 'copy something to try') : L('accendili anche sull\'altro PC: LanUSB → Condivisi', 'turn it on on the other PC too: LanUSB → Shared')}</small>`;
    const html = `<span class="cw me">${esc(S.me.name)}</span><span class="cw-l ${s.who.length ? 'ok' : ''}"><i></i></span><span class="cw">${s.who.length ? esc(s.who.join(', ')) : '…'}</span><div class="cw-t">${text}</div>`;
    const w = $('#cb-w');
    if (html !== shown) { shown = html; w.innerHTML = html; }
    // Una copia appena passata: un guizzo sulla linea, nel verso giusto.
    if (l && lastAt !== null && lastAt !== l.at && !fxCalm()) {
      const i = $('.cw-l i', w), d = l.from ? ['100%', '-100%'] : ['-100%', '100%'];
      if (i && i.animate) i.animate([{ transform: `translateX(${d[0]})`, opacity: 1 }, { transform: `translateX(${d[1]})`, opacity: 1 }], { duration: 700, easing: 'ease-in-out' });
    }
    lastAt = l ? l.at : 0;
  }
  async function who() {
    if (!alive()) return;
    const [m, c] = await Promise.all([srv('/post?client=' + enc(S.me.name), { fresh: true }), srv('/clip', { fresh: true })]).catch(() => []);
    if (!alive() || !m) return setTimeout(who, 5000);
    off = !c.port;
    const now = m.people.map((p) => ({ name: p.name, phone: !!p.phone, online: p.online, clip: c.online.some((n) => n.toLowerCase() === p.name.toLowerCase()) }));
    if (JSON.stringify(now) !== JSON.stringify(people)) { people = now; paint(); }
    setTimeout(who, 5000);
  }
  paint();
  who();
  live();
}
