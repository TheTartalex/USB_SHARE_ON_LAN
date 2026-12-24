// LanUSB · strumenti per i dispositivi: audio (livelli, spettro,
// registrazione), prova dei controller, console seriale.
'use strict';

/** File scritto man mano sul disco (Edge, Chrome) o, dove non si può, tenuto
 * in memoria e scaricato alla fine. */
async function fileSink(name, type, ext) {
  if (window.showSaveFilePicker) {
    let h;
    try { h = await showSaveFilePicker({ suggestedName: name, types: [{ description: ext.toUpperCase(), accept: { [type]: ['.' + ext] } }] }); } catch (e) { if (e.name === 'AbortError') return null; }
    if (h) {
      const w = await h.createWritable();
      let q = Promise.resolve();
      return { write: (b, position) => { q = q.then(() => w.write(position === undefined ? b : { type: 'write', position, data: b })); return q; }, end: async () => { await q; await w.close(); return h.name; } };
    }
  }
  const parts = [];
  return { write: (b, position) => { if (position === undefined) parts.push(b); else parts[0] = b; return Promise.resolve(); }, end: async () => { const u = URL.createObjectURL(new Blob(parts, { type })); downloadUrl(u, name); setTimeout(() => URL.revokeObjectURL(u), 60000); return name; } };
}

const stamp = () => new Date().toLocaleString(IT ? 'it-IT' : 'en-GB').replace(/[/:]/g, '-').replace(',', '');
const cssVar = (n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim();

// ---------------------------------------------------------------- audio

function wavHeader(rate, ch, bytes) {
  const b = new DataView(new ArrayBuffer(44)); const t = (o, x) => [...x].forEach((c, i) => b.setUint8(o + i, c.charCodeAt(0)));
  // Oltre 4 GB la misura non ci sta: i programmi leggono fino alla fine.
  const n = Math.min(bytes, 0xffffffff - 36);
  t(0, 'RIFF'); b.setUint32(4, 36 + n, true); t(8, 'WAVEfmt '); b.setUint32(16, 16, true); b.setUint16(20, 1, true); b.setUint16(22, ch, true); b.setUint32(24, rate, true); b.setUint32(28, rate * ch * 2, true); b.setUint16(32, ch * 2, true); b.setUint16(34, 16, true); t(36, 'data'); b.setUint32(40, n, true);
  return b.buffer;
}

async function audioDialog(d) {
  let p = null, rec = null, raf = 0, fmt = null; const peak = [], hold = [], clip = [];
  const finish = async () => { const r = rec; rec = null; if (!r) return ''; await r.out.write(wavHeader(r.rate, r.ch, r.bytes), 0); const n = await r.out.end(); return `«${n}» · ${clock(r.bytes / (r.rate * r.ch * 2))} · ${size(r.bytes)}`; };
  await dialog(`<h3>${esc(d.name)}</h3>
    <div class="vu" id="vu" role="img" aria-label="${L('Livello dei canali', 'Channel level')}"></div>
    <canvas class="spec" id="spec" height="120" aria-hidden="true"></canvas>
    <p class="meta" id="aud-msg" role="status">${L('Collegamento all’audio…', 'Connecting to the audio…')}</p>
    <p class="meta" id="aud-stats"></p>
    <div class="row"><button class="btn" type="button" id="aud-rec" disabled>● ${L('Registra', 'Record')}</button><button class="btn" type="button" id="aud-mute" aria-pressed="false">${L('Silenzia qui', 'Mute here')}</button>
      <label class="aud-vol">${L('Volume', 'Volume')} <input type="range" id="aud-vol" min="0" max="2" step="0.05" value="1"></label></div>
    <p class="meta">${L('La registrazione è un file WAV identico a quello che arriva dal server; volume e «Silenzia» valgono solo per l’ascolto.', 'The recording is a WAV file identical to what arrives from the server; volume and “Mute” only affect listening.')}</p>
    <div class="dlg-actions"><button class="btn p" value="">${L('Chiudi', 'Close')}</button></div>`, {
    onOpen: () => {
      const db = (x) => (x > 0 ? 20 * Math.log10(x) : -90), pos = (x) => Math.max(0, Math.min(100, (db(x) + 60) / 60 * 100));
      const say = (t) => { const e = $('#aud-msg'); if (e) e.textContent = t; };
      p = audioPlayer(`/api/p/s/devices/${enc(d.key)}/audio?client=${enc(S.me.name)}&format=pcm`, {
        onLive: (rate, ch) => {
          fmt = { rate, ch }; say(L('Dal vivo dal server', 'Live from the server')); $('#aud-rec').disabled = false;
          $('#vu').innerHTML = Array.from({ length: ch }, (_, i) => `<div class="vu-row"><span>${ch === 2 ? L(['Sx', 'Dx'][i], ['L', 'R'][i]) : ch === 1 ? '' : i + 1}</span><div class="vu-bar"><i></i><b></b></div><output>−∞</output></div>`).join('');
        },
        onLevel: () => {},
        onInfo: (t) => { const e = $('#aud-stats'); if (e) e.textContent = t; },
        onError: say,
        onData: (buf, rate, ch) => {
          const v = new Int16Array(buf.slice().buffer);
          for (let c = 0; c < ch; c++) { let m = 0; for (let i = c; i < v.length; i += ch) { const a = Math.abs(v[i]); if (a > m) m = a; } m /= 32768; peak[c] = Math.max(peak[c] || 0, m); if (m >= 0.999) clip[c] = performance.now(); if (m >= (hold[c] ? hold[c][0] : 0)) hold[c] = [m, performance.now()]; }
          if (rec) { rec.bytes += buf.length; rec.out.write(buf.slice()).catch((e) => { rec = null; say(e.message); }); }
        },
      });
      const cv = $('#spec'), g = cv.getContext('2d'); let shown = 0;
      p.an.fftSize = 2048; const fq = new Uint8Array(p.an.frequencyBinCount); p.an.smoothingTimeConstant = 0.75;
      const draw = (now) => {
        raf = requestAnimationFrame(draw); if (now - shown < 33 || !fmt) return; shown = now;
        document.querySelectorAll('#vu .vu-row').forEach((r, c) => {
          const x = peak[c] || 0; peak[c] = x * 0.86; const h = hold[c]; if (h && now - h[1] > 1400) hold[c] = [x, now];
          r.querySelector('i').style.clipPath = `inset(0 ${(100 - pos(x)).toFixed(1)}% 0 0)`; r.querySelector('b').style.left = pos(h ? h[0] : 0) + '%';
          r.classList.toggle('clip', now - (clip[c] || -9e9) < 1500); r.querySelector('output').textContent = h && h[0] > 0.0005 ? db(h[0]).toFixed(1).replace('.', IT ? ',' : '.') + ' dB' : '−∞';
        });
        const w = cv.clientWidth, dpr = devicePixelRatio || 1; if (cv.width !== Math.round(w * dpr)) { cv.width = Math.round(w * dpr); cv.height = Math.round(120 * dpr); }
        g.setTransform(dpr, 0, 0, dpr, 0, 0); g.clearRect(0, 0, w, 120); p.an.getByteFrequencyData(fq);
        const n = 56, lo = 40, hi = Math.min(18000, fmt.rate / 2), step = w / n; g.fillStyle = cssVar('--accent') || '#005fb8';
        for (let i = 0; i < n; i++) { const f = (k) => Math.round(lo * (hi / lo) ** (k / n) / (p.ctx.sampleRate / 2) * fq.length); let m = 0; for (let k = f(i); k <= Math.max(f(i), f(i + 1) - 1); k++) m = Math.max(m, fq[k] || 0); const y = Math.max(2, m / 255 * 98); g.beginPath(); g.roundRect(i * step + 1, 102 - y, Math.max(1, step - 2), y, 2); g.fill(); }
        g.fillStyle = cssVar('--muted') || '#666'; g.font = '11px system-ui'; for (const [q, t] of [[100, '100'], [1000, '1k'], [10000, '10k']]) g.fillText(t, Math.log(q / lo) / Math.log(hi / lo) * w, 117);
        if (rec) say(`● ${L('Registrazione', 'Recording')} ${clock(rec.bytes / (rec.rate * rec.ch * 2))} · ${size(rec.bytes)}`);
      };
      raf = requestAnimationFrame(draw);
      const gain = () => { p.gain.gain.value = $('#aud-mute').getAttribute('aria-pressed') === 'true' ? 0 : +$('#aud-vol').value; };
      $('#aud-vol').oninput = gain; $('#aud-mute').onclick = (e) => { const on = e.currentTarget.getAttribute('aria-pressed') !== 'true'; e.currentTarget.setAttribute('aria-pressed', on); e.currentTarget.classList.toggle('on', on); gain(); };
      $('#aud-rec').onclick = async () => {
        const b = $('#aud-rec');
        if (rec) { b.textContent = '● ' + L('Registra', 'Record'); b.classList.remove('rec'); const t = await finish(); say(L('Salvata ', 'Saved ') + t); return; }
        const out = await fileSink(fixName(`${d.name} ${stamp()}.wav`), 'audio/wav', 'wav').catch((e) => { say(e.message); return null; }); if (!out || !p) return;
        await out.write(wavHeader(fmt.rate, fmt.ch, 0)); rec = { out, bytes: 0, ...fmt }; b.textContent = '■ ' + L('Ferma', 'Stop'); b.classList.add('rec');
      };
    },
  });
  cancelAnimationFrame(raf);
  // Chiudendo si smette di ascoltare (il server ferma la cattura).
  if (p) p.stop();
  p = null;
  if (rec) toast(L('Registrazione salvata: ', 'Recording saved: ') + await finish());
}

// ---------------------------------------------------------------- controller

async function padDialog() {
  let raf = 0; const st = {};
  await dialog(`<h3>${L('Prova del controller', 'Controller test')}</h3><div id="pads"><p class="notice">${L('Premi un pulsante qualsiasi del controller: il browser lo mostra solo dopo il primo tocco.', 'Press any button of the controller: the browser shows it only after the first press.')}</p></div>
    <p class="meta">${L('La finestra deve restare in primo piano. La frequenza è quella con cui arrivano dati nuovi mentre muovi le levette: muovile in tondo per misurarla.', 'Keep this window in front. The rate is how often new data arrives while you move the sticks: move them in circles to measure it.')}</p>
    <div class="dlg-actions"><button class="btn p" value="">${L('Chiudi', 'Close')}</button></div>`, {
    onOpen: () => {
      const box = $('#pads'); let ids = '';
      const stick = (i) => `<div class="stick"><svg viewBox="-60 -60 120 120" width="120" height="120" aria-hidden="true"><circle r="50" class="ring"/><path d="M-50 0H50M0-50V50" class="ax"/><polyline class="trace" data-trace="${i}"/><circle r="6" class="knob" data-knob="${i}"/></svg><output data-xy="${i}"></output></div>`;
      const draw = () => {
        raf = requestAnimationFrame(draw);
        const pads = [...navigator.getGamepads()].filter(Boolean); const now = pads.map((g) => g.index + g.id).join('|');
        if (now !== ids) {
          ids = now; if (!pads.length) return;
          box.innerHTML = pads.map((g) => `<section class="pad" data-pad="${g.index}"><div class="row"><b style="flex:1">${esc(g.id.replace(/\s*\((STANDARD GAMEPAD )?Vendor.*\)$/i, ''))}</b><span class="pill" data-hz></span>${g.vibrationActuator ? `<button class="btn" type="button" data-rumble="${g.index}">${L('Vibra', 'Rumble')}</button>` : ''}</div>
            <div class="sticks">${Array.from({ length: Math.floor(g.axes.length / 2) }, (_, i) => stick(i)).join('')}</div><div class="padb">${g.buttons.map((_, i) => `<span data-b="${i}"><i></i>${i + 1}</span>`).join('')}</div><p class="meta" data-drift></p></section>`).join('');
          box.querySelectorAll('[data-rumble]').forEach((b) => { b.onclick = () => { const g = navigator.getGamepads()[+b.dataset.rumble]; if (g) g.vibrationActuator.playEffect('dual-rumble', { duration: 500, strongMagnitude: 1, weakMagnitude: 0.6 }).catch((e) => toast(e.message, true)); }; });
        }
        for (const g of pads) {
          const el = box.querySelector(`[data-pad="${g.index}"]`); if (!el) continue;
          const s = (st[g.index] = st[g.index] || { t: 0, times: [], trace: [], rest: null, first: performance.now() });
          if (g.timestamp !== s.t) { if (s.t) s.times.push(g.timestamp - s.t); s.t = g.timestamp; if (s.times.length > 120) s.times.shift(); }
          const moving = performance.now() - s.t < 300; const avg = s.times.filter((x) => x < 100); const hz = avg.length > 20 ? 1000 / (avg.reduce((a, b) => a + b, 0) / avg.length) : 0;
          el.querySelector('[data-hz]').textContent = hz && moving ? `${Math.round(hz)}${hz > 50 ? '+' : ''} Hz` : L('fermo', 'idle');
          for (let i = 0; i < Math.floor(g.axes.length / 2); i++) {
            const x = g.axes[i * 2], y = g.axes[i * 2 + 1], tr = (s.trace[i] = s.trace[i] || []); tr.push(`${(x * 50).toFixed(1)},${(y * 50).toFixed(1)}`); if (tr.length > 240) tr.shift();
            const k = el.querySelector(`[data-knob="${i}"]`); k.setAttribute('cx', x * 50); k.setAttribute('cy', y * 50); el.querySelector(`[data-trace="${i}"]`).setAttribute('points', tr.join(' ')); el.querySelector(`[data-xy="${i}"]`).textContent = `${x.toFixed(2)} ; ${y.toFixed(2)}`;
          }
          g.buttons.forEach((b, i) => { const e = el.querySelector(`[data-b="${i}"]`); e.classList.toggle('on', b.pressed); e.firstElementChild.style.height = `${Math.round(b.value * 100)}%`; });
          // Levette ferme da un po' ma fuori dal centro: deriva.
          if (!moving || performance.now() - s.first < 1500) { const off = g.axes.slice(0, 4).map(Math.abs); const m = Math.max(0, ...off); el.querySelector('[data-drift]').textContent = m > 0.5 ? '' : m > 0.12 ? L(`A riposo una levetta segna ${m.toFixed(2)}: può esserci deriva, serve una zona morta più ampia nel gioco.`, `At rest a stick reads ${m.toFixed(2)}: there may be drift, use a wider dead zone in the game.`) : L('Levette ben centrate a riposo.', 'Sticks well centred at rest.'); }
        }
      };
      draw();
    },
  });
  cancelAnimationFrame(raf);
}

// ---------------------------------------------------------------- console seriale

const BAUDS = [9600, 19200, 38400, 57600, 74880, 115200, 230400, 250000, 460800, 500000, 921600, 1000000];

async function serialDialog(d) {
  if (!('serial' in navigator)) { await dialog(`<h3>${L('Console seriale', 'Serial console')}</h3><p>${L('Serve la finestra di LanUSB con Microsoft Edge o Google Chrome.', 'It needs the LanUSB window with Microsoft Edge or Google Chrome.')}</p><div class="dlg-actions"><button class="btn p" value="">${L('Chiudi', 'Close')}</button></div>`); return; }
  let port = null, reader = null, open = false, text = ''; const past = []; let at = 0; const MAX = 400000;
  const gcode = !d || d.special === 'printer3d' || d.special === 'laser' || d.usage === 'long_jobs';
  const saved = (() => { try { return JSON.parse(localStorage.getItem('lanusb-serial') || '{}'); } catch (e) { return {}; } })();
  const stop = async () => { open = false; if (reader) await reader.cancel().catch(() => {}); if (port) await port.close().catch(() => {}); reader = null; port = null; };
  await dialog(`<h3>${L('Console seriale', 'Serial console')}${d ? ` · ${esc(d.name)}` : ''}</h3>
    <div class="row wrap"><label>${L('Velocità', 'Speed')} <select id="se-baud">${BAUDS.map((b) => `<option${b === (saved.baud || 115200) ? ' selected' : ''}>${b}</option>`).join('')}</select></label>
      <label>${L('Fine riga', 'Line end')} <select id="se-eol">${[['\n', 'LF'], ['\r\n', 'CR+LF'], ['\r', 'CR'], ['', L('niente', 'none')]].map(([v, t]) => `<option value="${esc(encodeURIComponent(v))}"${encodeURIComponent(v) === saved.eol ? ' selected' : ''}>${t}</option>`).join('')}</select></label>
      <button class="btn p" type="button" id="se-go">${L('Scegli la porta e collega…', 'Choose the port and connect…')}</button><span class="meta" id="se-st" role="status"></span></div>
    <pre class="serial" id="se-out" tabindex="0" aria-label="${L('Messaggi ricevuti', 'Received messages')}"></pre>
    ${gcode ? `<div class="chips" id="se-quick">${[['M115', L('Che macchina è', 'Which machine')], ['M105', L('Temperature', 'Temperatures')], ['M114', L('Posizione', 'Position')], ['M27', L('Avanzamento', 'Progress')]].map(([c, t]) => `<button type="button" class="chip" data-c="${c}" title="${c}" disabled>${t}</button>`).join('')}</div>` : ''}
    <div class="row"><input type="text" id="se-in" style="flex:1" spellcheck="false" autocomplete="off" disabled placeholder="${L('Comando, poi Invio (freccia su: quelli di prima)', 'Command, then Enter (up arrow: previous ones)')}"><button class="btn" type="button" id="se-clear">${L('Pulisci', 'Clear')}</button><button class="btn" type="button" id="se-save">${L('Salva', 'Save')}</button></div>
    <p class="meta">${L('Una porta la usa un programma alla volta: chiudi prima PrusaSlicer, LightBurn, Arduino IDE o quello che la sta usando. Collegarsi può riavviare la scheda: non farlo durante una stampa.', 'A port is used by one program at a time: first close PrusaSlicer, LightBurn, Arduino IDE or whatever is using it. Connecting may restart the board: do not do it during a print.')}</p>
    <div class="dlg-actions"><button class="btn" value="">${L('Chiudi', 'Close')}</button></div>`, { wide: true,
    onOpen: () => {
      const out = $('#se-out'), inp = $('#se-in'); let dirty = false;
      const say = (t) => { const e = $('#se-st'); if (e) e.textContent = t; };
      const add = (t) => { text += t; if (text.length > MAX) text = text.slice(-MAX * 0.8); if (dirty) return; dirty = true; requestAnimationFrame(() => { dirty = false; if (!out.isConnected) return; const end = out.scrollHeight - out.scrollTop - out.clientHeight < 40; out.textContent = text.slice(-60000); if (end) out.scrollTop = out.scrollHeight; }); };
      const live = (on) => { open = on; inp.disabled = !on; document.querySelectorAll('#se-quick button').forEach((b) => (b.disabled = !on)); $('#se-go').textContent = on ? L('Scollega', 'Disconnect') : L('Scegli la porta e collega…', 'Choose the port and connect…'); if (on) inp.focus(); };
      const send = async (c) => { if (!open) return; const w = port.writable.getWriter(); add(`${text && !text.endsWith('\n') ? '\n' : ''}› ${c}\n`); try { await w.write(new TextEncoder().encode(c + decodeURIComponent($('#se-eol').value))); } catch (e) { say(e.message); } finally { w.releaseLock(); } };
      $('#se-go').onclick = async () => {
        if (open) { await stop(); live(false); say(L('Scollegata', 'Disconnected')); return; }
        try { port = await navigator.serial.requestPort(); } catch (e) { return; }
        const baud = +$('#se-baud').value; localStorage.setItem('lanusb-serial', JSON.stringify({ baud, eol: $('#se-eol').value }));
        try { await port.open({ baudRate: baud, bufferSize: 65536 }); } catch (e) { port = null; say(L('La porta non si apre: la sta usando un altro programma?', 'The port does not open: is another program using it?')); return; }
        live(true); say(`${L('Collegata', 'Connected')} · ${baud}`);
        const dec = new TextDecoder();
        (async () => { while (open && port && port.readable) { reader = port.readable.getReader(); try { for (;;) { const { value, done } = await reader.read(); if (done) break; add(dec.decode(value, { stream: true })); } } catch (e) { if (open) say(e.message); if (e.name === 'NetworkError') { open = false; } } finally { reader && reader.releaseLock(); } } if (out.isConnected && !open) live(false); })();
      };
      inp.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); if (inp.value) past.push(inp.value); at = past.length; send(inp.value); inp.value = ''; } else if (e.key === 'ArrowUp' && at > 0) { e.preventDefault(); inp.value = past[--at]; } else if (e.key === 'ArrowDown') { e.preventDefault(); at = Math.min(past.length, at + 1); inp.value = past[at] || ''; } };
      document.querySelectorAll('#se-quick button').forEach((b) => { b.onclick = () => send(b.dataset.c); });
      $('#se-clear').onclick = () => { text = ''; add(''); };
      $('#se-save').onclick = () => { const u = URL.createObjectURL(new Blob([text], { type: 'text/plain' })); downloadUrl(u, fixName(`${L('seriale', 'serial')} ${stamp()}.txt`)); setTimeout(() => URL.revokeObjectURL(u), 60000); };
    } });
  await stop();
}

// ------------------------------------------------------------ importa foto

/** Foto e video di una scheda su questo PC, per giorno e senza doppioni. */
async function importDialog(d) {
  const q = `/api/import?key=${enc(d.key)}&name=${enc(d.name)}`;
  const { settings: o, status: s0, agent } = await call(q, { fresh: true });
  let timer = 0, was = s0.running && s0.key === d.key;
  const chk = (n, t, h = '') => `<label class="choice"><input type="checkbox" name="${n}" ${o[n] ? 'checked' : ''}><span><b>${t}</b>${h ? `<span class="meta">${h}</span>` : ''}</span></label>`;
  await dialog(`<h3>${L('Importa foto', 'Import photos')} · ${esc(d.name)}</h3>
    <p class="meta">${L('Copia su questo PC le foto e i video della scheda. Quelli già importati si saltano; sulla scheda non si cancella niente.', 'Copies the photos and videos of the card to this PC. Those already imported are skipped; nothing is deleted from the card.')}</p>
    <label class="field">${L('Cartella', 'Folder')} <input type="text" name="folder" value="${esc(o.folder)}" spellcheck="false"></label>
    <div class="choices">${chk('by_day', L('Una cartella per giorno di scatto', 'One folder per shooting day'), L('es. 2026-12-24', 'e.g. 2026-12-24'))}
      ${chk('all', L('Anche gli altri file', 'Other files too'), L('non solo foto, negativi digitali e video', 'not only photos, raw files and videos'))}
      ${chk('eject', L('Alla fine rimozione sicura', 'Safe removal at the end'), L('la scheda si può togliere appena finito', 'the card can be removed as soon as it is done'))}
      ${chk('auto', L('Da sola quando inserisco una scheda', 'By itself when I insert a card'), L('parte entro pochi secondi, con una notifica alla fine', 'starts within a few seconds, with a notification at the end') + (agent === false ? ` · <b class="bad">${L('serve l\'icona di LanUSB vicino all\'orologio, ora non attiva', 'needs the LanUSB icon near the clock, not running now')}</b>` : ''))}</div>
    <div class="imp" id="im-st" role="status"></div>
    <div class="dlg-actions"><button class="btn" type="button" id="im-open">${L('Apri la cartella', 'Open the folder')}</button><span class="grow"></span><button class="btn" value="">${L('Chiudi', 'Close')}</button><button class="btn" type="button" id="im-save">${L('Salva', 'Save')}</button><button class="btn p" type="button" id="im-go">${L('Importa adesso', 'Import now')}</button></div>`, { onOpen: () => {
    const el = $('#dlg-form').elements, body = (what) => ({ do: what, ...o, folder: el.folder.value.trim(), by_day: el.by_day.checked, all: el.all.checked, eject: el.eject.checked, auto: el.auto.checked });
    const post = (what, msg) => act(async () => { await call('/api/import', { method: 'POST', json: body(what) }); return true; }, msg);
    const paint = (s) => {
      const mine = s.key === d.key, go = $('#im-go');
      if (!go) return;
      go.textContent = s.running && mine ? L('Ferma', 'Stop') : L('Importa adesso', 'Import now'); go.classList.toggle('p', !(s.running && mine)); go.dataset.on = s.running && mine ? 1 : '';
      const box = $('#im-st');
      if (!mine && !s.running) { box.innerHTML = ''; return; }
      const pct = s.total ? (s.bytes / s.total) * 100 : 0, left = s.speed > 0 ? (s.total - s.bytes) / s.speed : 0;
      const old = s.skipped ? L(` · ${num(s.skipped)} già importate`, ` · ${num(s.skipped)} already imported`) : '';
      box.innerHTML = s.running ? (s.looking ? `<p class="busy">${L('Lettura della scheda…', 'Reading the card…')}</p>`
          : `<div class="row"><b>${num(s.done + s.failed)} ${L('di', 'of')} ${num(s.files)}</b><span class="meta" style="flex:1">${esc(s.current)}</span><span class="meta">${size(s.bytes)} / ${size(s.total)} · ${size(s.speed)}/s${left > 2 ? ` · ${L('ancora', 'left')} ${clock(left)}` : ''}</span></div><div class="bar big"><i style="width:${pct.toFixed(1)}%"></i></div><p class="meta">${mine ? '' : esc(s.name)}${old}</p>`)
        : s.error ? `<p class="bad">${esc(s.error)}</p>` + (s.done ? `<p class="meta">${L(`${num(s.done)} file copiati prima di fermarsi`, `${num(s.done)} files copied before stopping`)}</p>` : '')
        : `<p><span class="okk">✓</span> ${s.done ? L(`${num(s.done)} file importati · ${size(s.bytes)}`, `${num(s.done)} files imported · ${size(s.bytes)}`) : L('Niente di nuovo da importare', 'Nothing new to import')}${old}${s.failed ? ` · <span class="bad">${L(`${num(s.failed)} non riusciti: ripeti`, `${num(s.failed)} failed: try again`)}</span>` : ''}${s.ejected ? ` · <b>${L('puoi togliere la scheda', 'you can remove the card')}</b>` : ''}</p>`;
    };
    const tick = async () => {
      clearTimeout(timer);
      if (!$('#im-go')) return;
      const { status } = await call(q, { fresh: true }).catch(() => ({}));
      // Appena partita lo stato può essere ancora quello di prima.
      if (status) { if (!(was === 'start' && !status.running && status.at <= s0.at)) { paint(status); was = status.running; } }
      timer = setTimeout(tick, was ? 500 : 2500);
    };
    $('#im-go').onclick = async () => { if ($('#im-go').dataset.on) { await post('stop'); return; } if (await post('run')) { was = 'start'; $('#im-st').innerHTML = `<p class="busy">${L('Lettura della scheda…', 'Reading the card…')}</p>`; setTimeout(tick, 250); } };
    $('#im-save').onclick = () => post('save', L('Salvato', 'Saved'));
    $('#im-open').onclick = () => post('open');
    if (s0.key === d.key || s0.running) paint(s0);
    tick();
  } });
  clearTimeout(timer);
}

// ------------------------------------------------------------ copia di sicurezza

/** Cartelle di questo PC tenute copiate su un disco del server. */
async function backupDialog(d, vol, v) {
  const every = [[1, L('sempre (ogni minuto)', 'always (every minute)')], [5, L('ogni 5 minuti', 'every 5 minutes')], [30, L('ogni mezz\'ora', 'every half hour')], [120, L('ogni 2 ore', 'every 2 hours')], [1440, L('una volta al giorno', 'once a day')]];
  const keep = [[0, L('non tenerle', 'do not keep them')], [7, L('7 giorni', '7 days')], [30, L('30 giorni', '30 days')], [90, L('3 mesi', '3 months')], [365, L('un anno', 'one year')]];
  const opts = (list, on) => list.map(([k, t]) => `<option value="${k}" ${k === on ? 'selected' : ''}>${t}</option>`).join('');
  const read = () => call('/api/backup', { fresh: true });
  let r = await read(), timer = 0, sig = '';
  const mine = () => r.list.filter((x) => x.backup.key === d.key);
  const line = (s) => (s.running ? `<div class="bar big"><i style="width:${(s.total ? (s.bytes / s.total) * 100 : 0).toFixed(1)}%"></i></div><span class="meta">${s.total ? `${size(s.bytes)} ${L('di', 'of')} ${size(s.total)} · ${esc(s.current)}` : L('Controllo dei file…', 'Checking the files…')}</span>`
    : s.error ? `<span class="bad">${esc(s.error)}</span> <span class="meta">${s.ok_at ? L('ultima copia: ', 'last backup: ') + ago(s.ok_at) : ''}</span>`
    : s.ok_at ? `<span class="okk">✓</span> <span class="meta">${num(s.files)} ${L('file al sicuro', 'files safe')} · ${ago(s.ok_at)}${s.busy ? ` · ${num(s.busy)} ${L('in uso, al prossimo giro', 'in use, next time')}` : ''}</span>`
    : `<span class="meta">${L('in attesa di partire', 'waiting to start')}</span>`);
  await dialog(`<h3>${L('Copia di sicurezza', 'Backup')} · ${esc((v && v.label) || d.name)}</h3>
    <p class="meta">${L('Tiene copiate su questo disco le cartelle del PC. Quando un file cambia, quello di prima resta tra le versioni; quello che cancelli dal PC resta nella copia.', 'Keeps the folders of this PC copied on this disk. When a file changes the previous one stays among the versions; what you delete from the PC stays in the backup.')}</p>
    <div id="bk-list" class="bk"></div>
    ${r.agent === false ? `<div class="notice">${L('Le copie le fa l\'icona di LanUSB vicino all\'orologio, che ora non è attiva: avviala o accendi l\'avvio automatico nelle Impostazioni.', 'Backups are made by the LanUSB icon near the clock, not running now: start it or turn on automatic start in Settings.')}</div>` : ''}
    <div class="card bk-new"><b>${L('Aggiungi una cartella', 'Add a folder')}</b>
      <label class="field"><input type="text" name="folder" list="bk-ideas" spellcheck="false" placeholder="${S.os === 'windows' ? 'C:\\Users\\…\\Documents' : '/home/…/Documenti'}"><datalist id="bk-ideas">${r.ideas.map((x) => `<option value="${esc(x)}">`).join('')}</datalist></label>
      <div class="row wrap">${r.ideas.map((x) => `<button type="button" class="btn small" data-idea="${esc(x)}">${esc(x.split(/[\\/]/).pop())}</button>`).join('')}</div>
      <div class="row wrap"><label class="field">${L('Controlla', 'Check')} <select name="every">${opts(every, 5)}</select></label><label class="field">${L('Versioni di prima', 'Previous versions')} <select name="keep">${opts(keep, 30)}</select></label><span class="grow"></span><button class="btn p" type="button" id="bk-add">${L('Aggiungi e copia', 'Add and back up')}</button></div></div>
    <div class="dlg-actions"><span class="grow"></span><button class="btn" value="">${L('Chiudi', 'Close')}</button></div>`, { cls: 'dlg-bk', onOpen: () => {
    const el = $('#dlg-form').elements;
    const post = (json, msg) => act(async () => { await call('/api/backup', { method: 'POST', json }); return true; }, msg);
    const paint = () => {
      const box = $('#bk-list'); if (!box) return false;
      const list = mine(), k = list.map((x) => x.backup.id + x.backup.every + x.backup.keep).join();
      if (k !== sig) {
        sig = k;
        box.innerHTML = list.map(({ backup: b }) => `<div class="bk-i" data-id="${b.id}"><div class="grow"><b title="${esc(b.folder)}">${esc(b.folder)}</b><small title="${esc(b.dest)}">→ ${esc(b.dest)}</small><div class="bk-s"></div></div>
          <div class="bk-b"><select data-k="every" aria-label="${L('Controlla', 'Check')}">${opts(every, b.every)}</select><button type="button" class="btn small" data-run>${L('Copia adesso', 'Back up now')}</button><button type="button" class="btn small danger" data-rm>${L('Togli', 'Remove')}</button></div></div>`).join('');
        box.querySelectorAll('.bk-i').forEach((n) => {
          const b = list.find((x) => x.backup.id === n.dataset.id).backup;
          n.querySelector('[data-run]').onclick = async () => { await post({ do: 'run', id: b.id }); setTimeout(tick, 200); };
          n.querySelector('[data-rm]').onclick = async () => { if (confirm(L('Smettere di copiare questa cartella? Quello che è già sul disco resta lì.', 'Stop backing up this folder? What is already on the disk stays there.'))) { await post({ do: 'remove', id: b.id }); tick(); } };
          n.querySelector('[data-k]').onchange = (e) => post({ do: 'save', id: b.id, every: +e.target.value, keep: b.keep }, L('Salvato', 'Saved'));
        });
      }
      list.forEach((x) => { const n = box.querySelector(`[data-id="${x.backup.id}"] .bk-s`), h = line(x.status); if (n && n.innerHTML !== h) n.innerHTML = h; });
      return list.some((x) => x.status.running);
    };
    const tick = async () => { clearTimeout(timer); r = await read().catch(() => r); if ($('#bk-list')) timer = setTimeout(tick, paint() ? 600 : 3000); };
    $('#dlg-form').querySelectorAll('[data-idea]').forEach((b) => (b.onclick = () => { el.folder.value = b.dataset.idea; }));
    $('#bk-add').onclick = async () => { if (await post({ do: 'save', key: d.key, name: d.name, vol, disk: v ? `${v.label}|${v.fs}|${v.total}` : '', folder: el.folder.value.trim(), every: +el.every.value, keep: +el.keep.value })) { el.folder.value = ''; setTimeout(tick, 200); } };
    paint(); tick();
  } });
  clearTimeout(timer);
}

// ------------------------------------------------------------ riavvio di un dispositivo

/** Come staccare e riattaccare il cavo. Se lo sto usando io: rilascio, riavvio, riprendo. */
async function restartDevice(d) {
  const seen = () => srv('/devices').then((r) => (r.devices || r).find((x) => x.key === d.key)).catch(() => null);
  const mine = S.uses.some((u) => u.key === d.key && u.running), pause = (ms) => new Promise((r) => setTimeout(r, ms));
  if (!confirm(L(`Riavviare ${d.name}? È come staccare e riattaccare il cavo: resta fermo per qualche secondo.`, `Restart ${d.name}? It is like unplugging the cable and plugging it back in: it stops for a few seconds.`) + (mine ? L('\n\nLo stai usando: viene rilasciato e poi ripreso da solo.', '\n\nYou are using it: it is released and then taken back by itself.') : ''))) return;
  toast(L(`${d.name}: riavvio in corso…`, `${d.name}: restarting…`));
  if (mine) {
    if ((await act(() => call(`/api/use/${enc(d.key)}`, { method: 'DELETE' }).then(() => true))) === null) return;
    for (let i = 0; i < 20; i++) { await pause(500); const n = (await seen()); if (!n || !holderOf(n)) break; }
  }
  const done = await act(() => srv(`/devices/${enc(d.key)}/restart?client=${enc(S.me.name)}`, { method: 'POST' }));
  let back = false;
  // Torna quando il server lo riconosce di nuovo.
  for (let i = 0; i < 30 && done && !back; i++) { await pause(700); const n = await seen(); back = !!(n && n.online); }
  if (done) toast(back ? L(`${d.name}: riavviato`, `${d.name}: restarted`) : L(`${d.name}: riavviato, ma il server non lo vede ancora`, `${d.name}: restarted, but the server does not see it yet`), !back);
  if (mine) await act(() => call(`/api/use/${enc(d.key)}`, { method: 'POST', json: { name: d.name } }));
  if ($('#devs') && S.redraw) S.redraw();
}
