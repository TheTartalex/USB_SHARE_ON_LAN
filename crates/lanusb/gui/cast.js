// LanUSB · programmi di questo PC da guardare dai telefoni.
'use strict';

async function pageCast(main, _arg, alive) {
  if (!(await ensureConnected())) return needServer(main);
  const old = !(await features()).includes('cast'); if (!alive()) return;
  main.innerHTML = `<div class="head"><div><h1>${L('Programmi sul telefono', 'Programs on the phone')}</h1><p class="sub">${L('I telefoni e i tablet autorizzati guardano dal vivo la finestra dei programmi che scegli qui. Non possono toccare niente.', 'Authorised phones and tablets watch live the window of the programs you choose here. They cannot touch anything.')}</p></div><div class="actions"><a class="btn" href="#/strumenti">${L('Strumenti', 'Tools')}</a></div></div><div id="cast"></div>`;
  const box = $('#cast');
  if (old) { box.innerHTML = `<div class="empty">${L('Il server va aggiornato alla 0.4.9 per questa funzione.', 'The server needs version 0.4.9 for this.')}</div>`; return; }
  let r = await call('/api/cast', { fresh: true }), st = r.settings, shown = ''; if (!alive()) return;
  box.innerHTML = `<section class="card desk"><div class="clip-h"><h2>${L('Su questo PC', 'On this PC')}</h2>${swHtml('cast-on', st.on, L('Programmi sul telefono', 'Programs on the phone'))}</div>
    <p class="meta">${L('Si trasmette solo la finestra dei programmi scelti, mai il resto dello schermo, e solo mentre qualcuno guarda. Sul telefono: pagina di LanUSB → Guarda → Programmi.', 'Only the window of the chosen programs is sent, never the rest of the screen, and only while someone is watching. On the phone: LanUSB page → Watch → Programs.')}</p>
    ${r.unsupported ? `<div class="notice">${esc(r.unsupported)}</div>` : ''}
    <div id="cast-more" class="fold"><div><div class="lbl">${L('Programmi aperti: tocca quelli da mostrare', 'Open programs: touch the ones to show')}</div><div class="people" id="cast-list"></div><p class="meta" id="cast-s" role="status"></p>
    <p class="meta">${L('Se riduci il programma a icona, sul telefono si ferma sull’ultima immagine: lascialo aperto, anche dietro ad altre finestre.', 'If you minimize the program, the phone stays on the last picture: leave it open, even behind other windows.')}</p></div></div></section>`;
  const on = $('input[name=cast-on]', box); if (r.unsupported) on.disabled = true;
  const save = async () => { const n = await act(() => call('/api/cast', { method: 'PUT', json: st })); if (n) st = n; draw(); };
  const draw = () => {
    if (!alive()) return;
    const all = [...new Set([...st.programs, ...r.open])].sort((a, b) => a.localeCompare(b)), live = r.state.watched || [];
    const note = (n, on) => (live.includes(n) ? L('lo stanno guardando', 'being watched') : !on ? L('non si vede', 'not shown') : r.open.includes(n) ? L('si può guardare', 'can be watched') : L('adesso è chiuso', 'closed right now'));
    const html = all.map((n) => { const on = st.programs.includes(n); return `<span class="person${on ? ' on' : ''}"><button type="button" data-p="${esc(n)}" aria-pressed="${on}"><i class="dot ${on && r.open.includes(n) ? 'on' : ''}"></i>${esc(n)}<small>${note(n, on)}</small></button></span>`; }).join('') || `<span class="meta">${L('Apri il programma da mostrare: compare qui.', 'Open the program to show: it appears here.')}</span>`;
    if (html !== shown) { shown = html; $('#cast-list').innerHTML = html; $('#cast-list').querySelectorAll('[data-p]').forEach((b) => (b.onclick = () => { const n = b.dataset.p; st.programs = st.programs.includes(n) ? st.programs.filter((x) => x !== n) : [...st.programs, n]; save(); })); }
    $('#cast-more').classList.toggle('open', st.on); $('#cast-more').inert = !st.on;
    $('#cast-s').textContent = !st.on ? '' : r.agent === false ? L('L’icona di LanUSB vicino all’orologio non è attiva: serve per trasmettere.', 'The LanUSB icon near the clock is not running: it is needed to send the windows.') : !st.programs.length ? L('Tocca i programmi da mostrare.', 'Touch the programs to show.') : r.state.connected ? L('Pronto: li vedono i telefoni e i tablet autorizzati.', 'Ready: authorised phones and tablets can see them.') : L('Collegamento al server…', 'Connecting to the server…');
  };
  on.onchange = () => { st.on = on.checked; save(); };
  draw();
  every(2500, async () => { if (document.hidden) return; const n = await call('/api/cast', { fresh: true }).catch(() => null); if (n && alive()) { r = n; draw(); } });
}
