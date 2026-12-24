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

// ---------------------------------------- tastiere, mouse, lettori di codici

/** Cifra di controllo di EAN-8, UPC-A, EAN-13 e ITF-14; null se non è uno di questi. */
function eanOk(t) {
  if (!/^(\d{8}|\d{12,14})$/.test(t)) return null;
  const n = [...t].map(Number).reverse(); return n.reduce((a, x, i) => a + x * (i % 2 ? 3 : 1), 0) % 10 === 0;
}

/** Prova di tastiera, mouse e lettore di codici: quello che si scrive resta in questa finestra. */
async function inputDialog() {
  const off = new AbortController(); let raf = 0;
  await dialog(`<h3>${L('Prova tastiera, mouse e lettore di codici', 'Test keyboard, mouse and bar code reader')}</h3>
    <div class="inp"><section><div class="row"><b>${L('Tastiera', 'Keyboard')}</b><span class="pill" id="in-held">0</span></div><div class="in-key" id="in-key"><span>${L('Premi un tasto', 'Press a key')}</span></div><div class="in-last" id="in-last"></div><p class="meta" id="in-kmsg">${L('Tieni giù più tasti insieme per vedere quanti ne riconosce.', 'Hold several keys together to see how many it recognises.')}</p></section>
    <section><div class="row"><b>Mouse</b><span class="pill" id="in-hz">– Hz</span></div><div class="in-pad" id="in-pad"><div class="in-btn">${[L('sinistro', 'left'), L('centrale', 'middle'), L('destro', 'right'), L('indietro', 'back'), L('avanti', 'forward')].map((n, i) => `<span data-m="${i}">${n}</span>`).join('')}</div><p>${L('Muovi in tondo, veloce, e clicca qui', 'Move in fast circles and click here')}</p></div><p class="meta" id="in-mmsg">${L('Il numero è quante posizioni al secondo arrivano davvero.', 'The number is how many positions per second really arrive.')}</p></section></div>
    <div class="notice" id="in-code" role="status">${L('Lettore di codici: leggi un codice adesso, senza cliccare altrove.', 'Bar code reader: scan a code now, without clicking elsewhere.')}</div>
    <p class="meta">${L('Niente di quello che scrivi viene salvato o inviato. Esc chiude.', 'Nothing you type is saved or sent. Esc closes.')}</p>
    <div class="dlg-actions"><button class="btn p" value="">${L('Chiudi', 'Close')}</button></div>`, { wide: true, onOpen: (d) => {
    const on = (el, t, f) => el.addEventListener(t, f, { signal: off.signal, capture: true }), held = new Map(), upAt = {}, last = []; let max = 0, bounce = 0;
    // Un lettore scrive molto più in fretta di una persona, e di solito finisce con Invio o Tab.
    let run = [], timer = 0;
    const codeEnd = (end) => {
      clearTimeout(timer); const r = run; run = []; if (r.length < 5) return; const gap = (r[r.length - 1].t - r[0].t) / (r.length - 1); if (gap > 35) return;
      const t = r.map((x) => x.k).join(''), c = eanOk(t), ends = end === 'Enter' ? L('finisce con Invio', 'ends with Enter') : end ? L('finisce con Tab', 'ends with Tab') : L('non manda Invio alla fine: se il programma lo aspetta, si attiva dal manuale del lettore', 'sends no Enter at the end: if your program expects it, turn it on from the reader’s manual');
      $('#in-code').innerHTML = `<b class="in-num">${esc(t)}</b> ${L(`${r.length} caratteri, ${Math.max(1, Math.round(gap))} ms l’uno`, `${r.length} characters, ${Math.max(1, Math.round(gap))} ms each`)}; ${ends}.${c === null ? '' : c ? L(' Cifra di controllo giusta.', ' Check digit correct.') : L(' <b>Cifra di controllo sbagliata</b>: lettura errata o codice non valido.', ' <b>Wrong check digit</b>: bad read or invalid code.')}`;
    };
    on(d, 'keydown', (e) => {
      if (e.key === 'Escape') return; e.preventDefault(); e.stopPropagation(); if (e.repeat) return;
      const t = e.timeStamp, name = e.key === ' ' ? L('Spazio', 'Space') : e.key;
      if (upAt[e.code] && t - upAt[e.code] < 25 && !run.length) bounce++;
      held.set(e.code, 1); max = Math.max(max, held.size); last.unshift(name); last.length = Math.min(last.length, 14);
      $('#in-key').innerHTML = `<b>${esc(name)}</b><small>${esc(e.code || L('senza codice', 'no code'))}</small>`; $('#in-last').innerHTML = last.map((x) => `<span>${esc(x)}</span>`).join('');
      if (e.key.length === 1) { if (run.length && t - run[run.length - 1].t > 120) run = []; run.push({ k: e.key, t }); clearTimeout(timer); timer = setTimeout(() => codeEnd(''), 160); } else if (e.key === 'Enter' || e.key === 'Tab') codeEnd(e.key);
      keys();
    });
    const keys = () => { $('#in-held').textContent = L(`${held.size} giù · massimo ${max}`, `${held.size} down · most ${max}`); if (bounce > 2) $('#in-kmsg').textContent = L(`${bounce} volte un tasto si è ripetuto da solo in meno di 25 ms: il contatto rimbalza.`, `${bounce} times a key repeated by itself within 25 ms: its contact bounces.`); };
    on(d, 'keyup', (e) => { held.delete(e.code); upAt[e.code] = e.timeStamp; keys(); });
    on(window, 'blur', () => { held.clear(); keys(); });
    // Il browser raggruppa i movimenti: quelli raccolti si contano uno per uno.
    const pad = $('#in-pad'); let moves = [], best = 0, clickUp = {}, dbl = 0;
    const seen = (e) => { const l = e.getCoalescedEvents ? e.getCoalescedEvents() : []; for (const x of l.length ? l : [e]) moves.push(x.timeStamp); };
    on(pad, 'onpointerrawupdate' in window ? 'pointerrawupdate' : 'pointermove', seen);
    const b = (e, v) => { const s = pad.querySelector(`[data-m="${e.button}"]`); if (s) s.classList.toggle('on', v); };
    on(pad, 'mousedown', (e) => { e.preventDefault(); b(e, true); const g = e.timeStamp - (clickUp[e.button] || -1e4); if (g < 45) dbl++; if (dbl > 1) $('#in-mmsg').textContent = L(`${dbl} clic ripetuti in meno di 45 ms: il pulsante fa doppio clic da solo.`, `${dbl} clicks repeated within 45 ms: the button double-clicks by itself.`); });
    on(window, 'mouseup', (e) => { b(e, false); clickUp[e.button] = e.timeStamp; if (e.button > 2) e.preventDefault(); });
    on(pad, 'contextmenu', (e) => e.preventDefault()); on(pad, 'wheel', (e) => { e.preventDefault(); $('#in-mmsg').textContent = L(`Rotella: ${e.deltaY > 0 ? 'giù' : 'su'}`, `Wheel: ${e.deltaY > 0 ? 'down' : 'up'}`); });
    const draw = () => {
      raf = requestAnimationFrame(draw); const now = performance.now(); while (moves.length && now - moves[0] > 400) moves.shift(); if (moves.length < 12) return;
      const gaps = moves.slice(1).map((x, i) => x - moves[i]).filter((x) => x > 0.05).sort((a, c) => a - c), m = gaps[gaps.length >> 1]; if (!m) return; const hz = Math.round(1000 / m); best = Math.max(best, hz);
      $('#in-hz').textContent = L(`${hz} Hz · massimo ${best}`, `${hz} Hz · best ${best}`);
    }; draw();
  } });
  cancelAnimationFrame(raf); off.abort();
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

// ------------------------------------------------------------ prova di un disco

/** Velocità vera e capacità vera di una chiavetta: il lavoro lo fa il server. */
async function diskTestDialog(d, vol, v) {
  const url = `/devices/${enc(d.key)}/storage/test?client=${enc(S.me.name)}&vol=${vol}`, mb = (x) => size(x * 1048576), spd = (x) => num(x, x < 10 ? 1 : 0);
  const avg = (s, k) => { const p = s[k]; return p.length ? p.length / p.reduce((a, x) => a + 1 / Math.max(x, 0.01), 0) : 0; };
  let timer = 0, open = true, mine = false;
  const W = 460, H = 130;
  const chart = (s) => {
    const all = [...s.write, ...s.read]; if (!all.length) return '';
    const top = niceMax(Math.max(...all), 1), n = Math.max(2, s.running && s.phase === 'write' ? 100 : Math.max(s.write.length, s.read.length)), x = (i) => (i + 0.5) / n * W, y = (q) => H - q / top * H;
    const line = (p, c) => (p.length > 1 ? `<polyline class="${c}" points="${p.map((q, i) => `${x(i).toFixed(1)},${y(q).toFixed(1)}`).join(' ')}"/>` : p.length ? `<circle class="${c}" cx="${x(0)}" cy="${y(p[0])}" r="3"/>` : '');
    const bad = s.first_bad == null ? '' : `<rect class="dt-bad" x="${(s.first_bad / s.total * W).toFixed(1)}" y="0" width="${(W - s.first_bad / s.total * W).toFixed(1)}" height="${H}"/>`;
    return `<div class="us-p dt-c"><svg viewBox="-44 -10 ${W + 52} ${H + 34}" role="img" aria-label="${L('Velocità lungo il disco, in MB al secondo', 'Speed along the disk, in MB per second')}">${bad}${[0, 0.5, 1].map((f) => `<line x1="0" x2="${W}" y1="${H - f * H}" y2="${H - f * H}" class="${f ? 'gl' : 'bl'}"/><text x="-8" y="${H - f * H + 4}" text-anchor="end">${num(top * f, top < 4 ? 1 : 0)}</text>`).join('')}${line(s.write, 'dt-w')}${line(s.read, 'dt-r')}<text x="0" y="${H + 20}">${L('inizio', 'start')}</text><text x="${W}" y="${H + 20}" text-anchor="end">${mb(s.total)}</text></svg></div>`;
  };
  const verdict = (s) => {
    if (s.error) return `<div class="notice bad" role="alert">${L('Prova interrotta: ', 'Test interrupted: ')}${esc(s.error)}. ${L('Se il disco è ancora collegato, è probabile che sia rovinato.', 'If the disk is still plugged in, it is probably damaged.')}</div>`;
    if (s.stopped) return `<p class="meta">${L('Prova fermata: i suoi file sono stati tolti.', 'Test stopped: its files were removed.')}</p>`;
    if (s.bad) return `<div class="notice bad" role="alert"><b>${L('Non fidarti di questo disco.', 'Do not trust this disk.')}</b> ${L(`${mb(s.bad)} su ${mb(s.total)} riletti diversi da come erano stati scritti, a partire da ${mb(s.first_bad)}.`, `${mb(s.bad)} out of ${mb(s.total)} were read back different from what was written, starting at ${mb(s.first_bad)}.`)} ${s.full && s.bad > (s.total - s.first_bad) * 0.8 ? L(`È il comportamento delle chiavette false: dichiara ${mb(s.size)}, ne tiene circa ${mb(s.used + s.first_bad)}.`, `This is how fake drives behave: it claims ${mb(s.size)} and keeps about ${mb(s.used + s.first_bad)}.`) : L('La memoria è rovinata: copia via subito quello che ti serve.', 'The memory is damaged: copy away what you need right now.')}</div>`;
    const low = Math.min(...s.write), use = low >= 60 ? L('va bene anche per video 4K a qualità alta e 6K', 'also fine for high quality 4K and 6K video') : low >= 30 ? L('va bene per video 4K', 'fine for 4K video') : low >= 10 ? L('va bene per foto e video Full HD, lento per il 4K', 'fine for photos and Full HD video, slow for 4K') : L('solo per documenti e foto: per i video è troppo lento', 'only for documents and photos: too slow for video');
    return `<div class="notice good"><b>✓ ${s.full ? L('Lo spazio libero è tutto vero e buono.', 'All the free space is real and good.') : L('Tutto quello che è stato scritto è stato riletto uguale.', 'Everything written was read back identical.')}</b> ${L(`Non scende mai sotto ${spd(low)} MB/s in scrittura: ${use}.`, `Writing never drops below ${spd(low)} MB/s: ${use}.`)}${s.full ? '' : ` ${L('Per scoprire una chiavetta falsa serve la prova di tutto lo spazio.', 'Finding a fake drive needs the test of all the space.')}`}</div>`;
  };
  const paint = (s) => {
    const box = $('#dt-st'), go = $('#dt-go'); if (!box) return;
    go.textContent = s.running ? L('Ferma', 'Stop') : L('Prova adesso', 'Test now'); go.classList.toggle('p', !s.running); go.dataset.on = s.running ? 1 : ''; document.querySelectorAll('#dlg [name=amount]').forEach((r) => (r.disabled = s.running));
    if (!s.total) { box.innerHTML = ''; return; }
    const w = avg(s, 'write'), r = avg(s, 'read'), now = s.phase === 'read' ? r || w : w, left = (s.running && now ? (s.total - s.done) / now + (s.phase === 'write' ? s.total / Math.max(now, 1) : 0) : 0);
    box.innerHTML = `${s.running ? `<div class="row"><b>${s.phase === 'read' ? L('2 di 2 · Rilettura e confronto', '2 of 2 · Reading back and comparing') : L('1 di 2 · Scrittura', '1 of 2 · Writing')}</b><span class="meta" style="flex:1"></span><span class="meta">${mb(s.done)} / ${mb(s.total)}${left > 2 ? ` · ${L('ancora circa', 'about')} ${clock(left)}${L('', ' left')}` : ''}</span></div><div class="bar big"><i style="width:${(s.done / s.total * 100).toFixed(1)}%"></i></div>` : verdict(s)}
      <div class="dt-n"><div><span class="dt-k dt-kw"></span>${L('Scrittura', 'Writing')}<b>${w ? spd(w) : '–'} <small>MB/s</small></b><small>${s.write.length ? L(`minimo ${spd(Math.min(...s.write))}`, `lowest ${spd(Math.min(...s.write))}`) : ''}</small></div><div><span class="dt-k dt-kr"></span>${L('Lettura', 'Reading')}<b>${r ? spd(r) : '–'} <small>MB/s</small></b><small>${s.read.length ? L(`minimo ${spd(Math.min(...s.read))}`, `lowest ${spd(Math.min(...s.read))}`) : ''}</small></div></div>${chart(s)}`;
  };
  const tick = async () => { clearTimeout(timer); const s = await srv(url, { fresh: true }).catch(() => null); if (!open) return; if (s) { mine = mine || s.running; if (mine) paint(s); } timer = setTimeout(tick, s && s.running ? 500 : 3000); };
  const free = v ? v.free / 1048576 : 0, opt = (n, on, t, h) => `<label class="choice"><input type="radio" name="amount" value="${n}" ${on ? 'checked' : ''}><span><b>${t}</b><span class="meta">${h}</span></span></label>`;
  await dialog(`<h3>${L('Prova il disco', 'Test the disk')} · ${esc((v && v.label) || d.name)}</h3>
    <p class="meta">${L('Scrive nello spazio libero, rilegge dal disco e confronta. I file che ci sono non vengono toccati; alla fine quelli della prova si cancellano.', 'Writes in the free space, reads back from the disk and compares. The files already there are not touched; at the end the test files are deleted.')}</p>
    <div class="choices">${opt(1024, true, L('Veloce, 1 GB', 'Quick, 1 GB'), L('la velocità, in un minuto o due', 'the speed, in a minute or two'))}${opt('', false, L(`Tutto lo spazio libero, ${mb(free)}`, `All the free space, ${mb(free)}`), L('scopre le chiavette false e le zone rovinate; può durare ore. Meglio con la chiavetta vuota.', 'finds fake drives and damaged areas; it may take hours. Best with an empty drive.'))}</div>
    <div class="imp" id="dt-st" role="status"></div>
    <div class="dlg-actions"><span class="grow"></span><button class="btn" value="">${L('Chiudi', 'Close')}</button><button class="btn p" type="button" id="dt-go">${L('Prova adesso', 'Test now')}</button></div>`, { onOpen: () => {
    $('#dt-go').onclick = async () => {
      if ($('#dt-go').dataset.on) { await act(() => srv(url, { method: 'DELETE' })); return tick(); }
      const n = document.querySelector('#dlg [name=amount]:checked').value; await act(async () => { mine = true; paint(await srv(url, { method: 'POST', json: { mb: n ? +n : null } })); }); tick();
    };
    tick();
  } });
  open = false; clearTimeout(timer);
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
          n.querySelector('[data-rm]').onclick = async () => { if ((await sure(L('Smettere di copiare questa cartella? Quello che è già sul disco resta lì.', 'Stop backing up this folder? What is already on the disk stays there.')))) { await post({ do: 'remove', id: b.id }); tick(); } };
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
  if (!(await sure(L(`Riavviare ${d.name}? È come staccare e riattaccare il cavo: resta fermo per qualche secondo.`, `Restart ${d.name}? It is like unplugging the cable and plugging it back in: it stops for a few seconds.`) + (mine ? L('\n\nLo stai usando: viene rilasciato e poi ripreso da solo.', '\n\nYou are using it: it is released and then taken back by itself.') : '')))) return;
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
