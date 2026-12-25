// LanUSB · un mouse e una tastiera per più PC.
'use strict';

async function pageDesk(main, _arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  main.innerHTML = `<div class="head"><div><h1>${L('Un mouse e una tastiera per più PC', 'One mouse and keyboard for several PCs')}</h1><p class="sub">${L('Il puntatore passa da un PC all’altro oltrepassando il bordo dello schermo.', 'The pointer moves from one PC to the next by crossing the screen edge.')}</p></div><div class="actions"><a class="btn" href="#/strumenti">${L('Strumenti', 'Tools')}</a></div></div><div id="dk2"></div>`;
  await deskBox($('#dk2'), alive); if (alive() && !$('#dk2').innerHTML.trim()) $('#dk2').innerHTML = `<div class="empty">${L('Il server va aggiornato per questa funzione.', 'The server needs an update for this.')}</div>`;
}

async function deskBox(box, alive) {
  if (!(await features()).includes('desk')) { box.innerHTML = ''; return; }
  const first = await call('/api/desk', { fresh: true });
  let st = first.settings, people = [], state = first.state, shown = '';
  const SIDES = [['up', L('sopra', 'above')], ['left', L('a sinistra', 'left')], ['right', L('a destra', 'right')], ['down', L('sotto', 'below')]];
  const eq = (a, b) => String(a || '').toLowerCase() === String(b || '').toLowerCase();
  const allowed = (n) => st.allow.some((a) => eq(a, n));
  box.innerHTML = `<section class="card desk"><div class="clip-h"><h2>${L('Su questo PC', 'On this PC')}</h2>${swHtml('desk-on', st.on, L('Mouse e tastiera per più PC', 'Mouse and keyboard for several PCs'))}</div>
    <p class="meta">${L('Porti il puntatore oltre il bordo dello schermo e continui sul PC accanto, con la stessa tastiera. Insieme agli appunti condivisi copi di qua e incolli di là.', 'Move the pointer past the edge of the screen and go on working on the PC next to it, with the same keyboard. Together with the shared clipboard you copy here and paste there.')}</p>
    ${first.unsupported ? `<div class="notice">${esc(first.unsupported)}</div>` : ''}
    <div id="dk2-more" class="fold"><div>
      <div class="desk-g"><div class="desk-m" id="dk2-map"></div><div>
        <div class="desk-s" id="dk2-s" role="status"></div>
        <div class="lbl">${L('Chi può comandare questo PC', 'Who can control this PC')}</div><div class="people" id="dk2-allow"></div>
        <p class="meta">${L('Sul PC che ha il mouse scegli chi gli sta accanto; sugli altri accendi questa voce e tocca il suo nome qui sopra. <b>Ctrl+Alt+Home</b> riporta sempre tutto sul tuo PC. Se scegli un telefono, nella sua pagina compare «Comanda»: diventa mouse, tastiera e lettore di codici.', 'On the PC with the mouse choose who is next to it; on the others turn this on and tap its name above. <b>Ctrl+Alt+Home</b> always brings everything back to your PC. If you choose a phone, “Control” appears on its page: it becomes a mouse, keyboard and code reader.')}</p></div></div>
    </div></div></section>`;
  const on = $('input[name=desk-on]', box);
  if (first.unsupported) on.disabled = true;
  function paint() {
    on.checked = st.on;
    $('#dk2-more').classList.toggle('open', st.on); $('#dk2-more').inert = !st.on;
    const names = people.filter((p) => !p.phone).map((p) => p.name);
    for (const n of Object.values(st.sides)) if (n && !names.some((x) => eq(x, n))) names.push(n);
    const mon = ([k, label]) => {
      const n = st.sides[k] || '', ready = n && state.ready.some((r) => eq(r, n)), live = n && eq(state.driving, n);
      return `<label class="mon m-${k} ${n ? 'set' : ''} ${ready ? 'ready' : ''} ${live ? 'live' : ''}"><small>${n ? (live ? L('ci sei adesso', 'you are here now') : ready ? L('pronto', 'ready') : L('non pronto', 'not ready')) : label}</small><select data-side="${k}" aria-label="${L('PC', 'PC')} ${label}"><option value="">${L('nessuno', 'none')}</option>${names.map((x) => `<option ${eq(x, n) ? 'selected' : ''}>${esc(x)}</option>`).join('')}</select></label>`;
    };
    const map = $('#dk2-map');
    if (!map.contains(document.activeElement) || document.activeElement.tagName !== 'SELECT') {
      map.innerHTML = SIDES.map(mon).join('') + `<div class="mon me ${state.driving ? '' : 'live'}"><small>${L('questo PC', 'this PC')}</small><b>${esc(S.me.name)}</b></div>`;
      map.querySelectorAll('select').forEach((s) => (s.onchange = () => {
        // Un PC sta da una parte sola: si sposta.
        for (const [k, n] of Object.entries(st.sides)) if (s.value && eq(n, s.value)) delete st.sides[k];
        if (s.value) st.sides[s.dataset.side] = s.value; else delete st.sides[s.dataset.side];
        s.blur(); save();
      }));
    }
    $('#dk2-allow').innerHTML = people.length ? people.map((p) => `<span class="person${allowed(p.name) ? ' on' : ''}"><button type="button" data-al="${esc(p.name)}" aria-pressed="${allowed(p.name)}"><i class="dot ${p.online ? 'on' : ''}"></i>${esc(p.name)}<small>${allowed(p.name) ? p.phone ? L('fa da mouse e tastiera', 'works as mouse and keyboard') : L('può comandarlo', 'can control it') : L('non può', 'cannot')}</small></button></span>`).join('')
      : `<span class="meta">${L('Ancora nessun altro PC abbinato.', 'No other paired PC yet.')}</span>`;
    $('#dk2-allow').querySelectorAll('[data-al]').forEach((b) => (b.onclick = () => { const n = b.dataset.al; st.allow = allowed(n) ? st.allow.filter((a) => !eq(a, n)) : [...st.allow, n]; save(); }));
    const s = state, sides = Object.values(st.sides).filter(Boolean);
    $('#dk2-s').innerHTML = first.agent === false ? `<b class="bad">${L('L\'icona di LanUSB vicino all\'orologio non è attiva', 'The LanUSB icon near the clock is not running')}</b><small>${L('serve perché il mouse passi da un PC all\'altro', 'it is needed to pass the mouse between PCs')}</small>`
      : s.error ? `<b class="bad">${L('Su questo PC non funziona', 'Not working on this PC')}</b><small>${esc(s.error)}</small>`
      : s.driving ? `<b class="okk">${L(`Stai usando ${esc(s.driving)}`, `You are using ${esc(s.driving)}`)}</b><small>${L('torna indietro dal bordo, o Ctrl+Alt+Home', 'go back over the edge, or Ctrl+Alt+Home')}</small>`
      : s.driven_by ? `<b class="okk">${L(`Lo sta comandando ${esc(s.driven_by)}`, `${esc(s.driven_by)} is controlling it`)}</b>`
      : sides.length ? (s.ready.some((r) => sides.some((n) => eq(n, r))) ? `<b>${L('Pronto', 'Ready')}</b><small>${L('spingi il puntatore contro il bordo dove sta l\'altro PC', 'push the pointer against the edge where the other PC is')}</small>` : `<b>${L('In attesa dell\'altro PC', 'Waiting for the other PC')}</b><small>${L('accendi questa voce anche là e permetti a questo PC di comandarlo', 'turn this on there too and allow this PC to control it')}</small>`)
      : st.allow.length ? `<b>${L('Si lascia comandare', 'Can be controlled')}</b><small>${L('da', 'by')} ${esc(st.allow.join(', '))}</small>` : `<b>${L('Scegli chi sta accanto a questo PC', 'Choose who is next to this PC')}</b><small>${L('oppure chi può comandarlo', 'or who can control it')}</small>`;
  }
  async function save() { paint(); const r = await act(() => call('/api/desk', { method: 'PUT', json: st })); if (r) st = r; paint(); }
  on.onchange = () => { st.on = on.checked; save(); };
  async function live() {
    if (!alive()) return;
    setTimeout(live, document.hidden ? 5000 : 1200);
    if (!st.on) return;
    const r = await call('/api/desk', { fresh: true }).catch(() => null);
    if (!r || !alive()) return;
    first.agent = r.agent;
    const k = JSON.stringify([r.state, r.agent]);
    if (k !== shown) { shown = k; state = r.state; paint(); }
  }
  async function who() {
    if (!alive()) return;
    const m = await srv('/post?client=' + enc(S.me.name), { fresh: true }).catch(() => null);
    if (m && alive()) { const now = m.people.map((p) => ({ name: p.name, online: p.online, phone: !!p.phone })); if (JSON.stringify(now) !== JSON.stringify(people)) { people = now; paint(); } }
    setTimeout(who, 6000);
  }
  paint(); live(); who();
}
