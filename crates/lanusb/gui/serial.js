// LanUSB: console seriale. Due sorgenti: la porta di questo PC (Web Serial,
// dopo «Usa in USB fisico») o quella aperta dal server, vista da più PC.
'use strict';

const BAUDS = [1200, 2400, 4800, 9600, 19200, 38400, 57600, 74880, 115200, 230400, 250000, 460800, 500000, 921600, 1000000, 2000000];
const EOLS = () => [['\n', 'LF'], ['\r\n', 'CR+LF'], ['\r', 'CR'], ['', L('niente', 'none')]];

/** Numeri di una riga: «temp:22.5 umid=48», oppure «22.5, 48» → [[nome, valore]]. */
function lineNumbers(s) {
  const out = [], re = /([\p{L}_][\p{L}\p{N}_ .°%/()-]{0,24}?)\s*[:=]\s*(-?\d+(?:\.\d+)?(?:e[+-]?\d+)?)/giu;
  for (let m; (m = re.exec(s));) out.push([m[1].trim(), +m[2]]);
  if (out.length) return out;
  const p = s.trim().split(/[\s,;]+/);
  return p.length && p.every((x) => /^[-+]?\d+(\.\d+)?(e[+-]?\d+)?$/i.test(x)) ? p.map((x, i) => [L('Valore ', 'Value ') + (i + 1), +x]) : [];
}

/** Porta del server: chi la apre per primo decide la velocità. */
function netPort(d, on) {
  const u = `/devices/${enc(d.key)}/serial`, q = `client=${enc(S.me.name)}`, b64 = (b) => btoa(String.fromCharCode(...b)); let run = 0, seq = 0;
  const loop = async (me) => {
    for (let bad = 0; me === run;) {
      try {
        const r = await srv(`${u}?${q}&since=${seq}&wait=20`, { fresh: true }); if (me !== run) return; bad = 0; seq = r.seq;
        for (const c of r.chunks) { const b = Uint8Array.from(atob(c.data), (x) => x.charCodeAt(0)); on.data(b, c.dir, c.by, c.at); }
        on.state(r); if (!r.open) return;
      } catch (e) { if (me !== run) return; if (++bad > 3) { on.state({ open: false, error: e.message }); return; } await new Promise((ok) => setTimeout(ok, 800)); }
    }
  };
  return {
    look: () => srv(`${u}?${q}&since=${Number.MAX_SAFE_INTEGER}`, { fresh: true }),
    join: () => { loop(++run); },
    async open(line, port) { await srv(`${u}?${q}`, { method: 'POST', json: { ...line, port } }); loop(++run); },
    send: (b) => srv(`${u}/send?${q}`, { method: 'POST', json: { data: b64(b) } }),
    reset: () => srv(`${u}/send?${q}`, { method: 'POST', json: { reset: true } }),
    close: () => srv(`${u}?${q}`, { method: 'DELETE' }), leave: () => { run++; },
  };
}

/** Porta di questo PC, dal browser. */
function ownPort(on) {
  let port = null, reader = null, open = false;
  const leave = async () => { open = false; if (reader) await reader.cancel().catch(() => {}); if (port) await port.close().catch(() => {}); reader = port = null; };
  return {
    async open(line) {
      port = await navigator.serial.requestPort();
      try { await port.open({ baudRate: line.baud, dataBits: line.bits, parity: { n: 'none', e: 'even', o: 'odd' }[line.parity], stopBits: line.stop, bufferSize: 65536 }); } catch (e) { port = null; throw new Error(L('La porta non si apre: la sta usando un altro programma?', 'The port does not open: is another program using it?')); }
      open = true; on.state({ open: true, line });
      (async () => { let why = ''; while (open && port && port.readable) { reader = port.readable.getReader(); try { for (;;) { const { value, done } = await reader.read(); if (done) break; on.data(value, 'in', '', Date.now()); } } catch (e) { why = e.message; if (e.name === 'NetworkError') open = false; } finally { if (reader) reader.releaseLock(); } } on.state({ open: false, error: why }); })();
    },
    async send(b) { const w = port.writable.getWriter(); on.data(b, 'out', '', Date.now()); try { await w.write(b); } finally { w.releaseLock(); } },
    async reset() { await port.setSignals({ dataTerminalReady: false, requestToSend: false }); await new Promise((ok) => setTimeout(ok, 100)); await port.setSignals({ dataTerminalReady: true, requestToSend: true }); },
    close: leave, leave,
  };
}

/** Grafico dei numeri che arrivano: una linea per nome, fino a otto. */
function serialPlot(box) {
  const series = new Map(), MAX = 6000; let span = 30, hover = null, raf = 0, last = 0;
  box.innerHTML = `<div class="sp-top"><div class="sp-leg" role="list"></div><label class="meta">${L('Ultimi', 'Last')} <select>${[[10, '10 s'], [30, '30 s'], [120, '2 min'], [600, '10 min']].map(([v, t]) => `<option value="${v}" ${v === 30 ? 'selected' : ''}>${t}</option>`).join('')}</select></label></div><div class="sp-c"><canvas role="img" aria-label="${L('Grafico dei valori ricevuti', 'Chart of the received values')}"></canvas><div class="sp-tip" hidden></div><p class="meta sp-no">${L('Qui compaiono i numeri che arrivano: «nome:valore», o numeri separati da virgole o spazi.', 'Numbers show up here as they arrive: “name:value”, or numbers separated by commas or spaces.')}</p></div>`;
  const cv = box.querySelector('canvas'), g = cv.getContext('2d'), leg = box.querySelector('.sp-leg'), tip = box.querySelector('.sp-tip'), css = (n) => getComputedStyle(box).getPropertyValue(n).trim();
  const fmt = (v) => (Math.abs(v) >= 1000 ? Math.round(v) : +v.toPrecision(5)).toLocaleString(IT ? 'it-IT' : 'en-GB'); let map = null;
  const legend = () => { leg.innerHTML = [...series].map(([n, s]) => `<button type="button" role="listitem" class="${s.off ? 'off' : ''}" data-n="${esc(n)}" title="${L('Mostra o nascondi', 'Show or hide')}"><i style="background:var(--v${s.i})"></i>${esc(n)} <b></b></button>`).join(''); leg.querySelectorAll('button').forEach((b) => (b.onclick = () => { const s = series.get(b.dataset.n); s.off = !s.off; b.classList.toggle('off', s.off); draw(); })); };
  function add(list, t) {
    for (const [n, v] of list) { let s = series.get(n); if (!s) { if (series.size >= 8) continue; s = { i: series.size + 1, p: [], off: false }; series.set(n, s); legend(); } s.p.push([t, v]); if (s.p.length > MAX) s.p.splice(0, MAX / 4); }
    last = Math.max(last, t); draw();
  }
  function draw() { if (!raf) raf = requestAnimationFrame(paint); }
  function paint() {
    raf = 0; if (!cv.isConnected || !box.offsetWidth) return; const W = cv.parentElement.clientWidth, H = cv.parentElement.clientHeight, k = devicePixelRatio || 1; if (cv.width !== Math.round(W * k) || cv.height !== Math.round(H * k)) { cv.width = Math.round(W * k); cv.height = Math.round(H * k); }
    g.setTransform(k, 0, 0, k, 0, 0); g.clearRect(0, 0, W, H); box.querySelector('.sp-no').hidden = series.size > 0; if (!series.size) return;
    const t1 = last, t0 = t1 - span * 1000, on = [...series.values()].filter((s) => !s.off), cut = on.map((s) => [s, s.p.filter((p) => p[0] >= t0)]); let lo = Infinity, hi = -Infinity; for (const [, p] of cut) for (const [, v] of p) { if (v < lo) lo = v; if (v > hi) hi = v; }
    if (lo > hi) return; if (lo === hi) { lo -= 1; hi += 1; } const pad = (hi - lo) * 0.08; lo -= pad; hi += pad;
    const raw = (hi - lo) / 4, mag = 10 ** Math.floor(Math.log10(raw)), st = [1, 2, 5, 10].map((x) => x * mag).find((x) => x >= raw), x0 = 52, x1 = W - 10, y0 = 8, y1 = H - 22, X = (t) => x0 + (t - t0) / (span * 1000) * (x1 - x0), Y = (v) => y1 - (v - lo) / (hi - lo) * (y1 - y0);
    g.font = '11px system-ui, "Segoe UI", sans-serif'; g.fillStyle = css('--muted'); g.strokeStyle = css('--line'); g.lineWidth = 1; g.textAlign = 'right'; g.textBaseline = 'middle';
    for (let v = Math.ceil(lo / st) * st; v <= hi; v += st) { const y = Math.round(Y(v)) + 0.5; g.beginPath(); g.moveTo(x0, y); g.lineTo(x1, y); g.stroke(); g.fillText(fmt(Math.abs(v) < st / 1e6 ? 0 : v), x0 - 8, y); }
    g.textBaseline = 'alphabetic'; for (let i = 0; i <= 3; i++) { g.textAlign = i === 0 ? 'left' : i === 3 ? 'right' : 'center'; const a = span * (1 - i / 3); g.fillText(a ? (span >= 120 ? `−${+(a / 60).toFixed(1)} min` : `−${Math.round(a)} s`) : L('adesso', 'now'), x0 + (x1 - x0) * i / 3, H - 6); }
    g.lineWidth = 2; g.lineJoin = 'round'; for (const [s, p] of cut) { g.strokeStyle = css(`--v${s.i}`); g.beginPath(); p.forEach(([t, v], i) => (i ? g.lineTo(X(t), Y(v)) : g.moveTo(X(t), Y(v)))); g.stroke(); }
    leg.querySelectorAll('button').forEach((b) => { const s = series.get(b.dataset.n), p = s.p[s.p.length - 1]; b.querySelector('b').textContent = p ? fmt(p[1]) : ''; });
    map = { t0, x0, x1, y1, y0, cut, X, Y }; if (hover !== null) {
      const t = t0 + (hover - x0) / (x1 - x0) * span * 1000, rows = cut.map(([s, p]) => { let b = null; for (const q of p) if (!b || Math.abs(q[0] - t) < Math.abs(b[0] - t)) b = q; return b && [s, b]; }).filter(Boolean); if (!rows.length) { tip.hidden = true; return; }
      const x = X(rows[0][1][0]); g.strokeStyle = css('--muted'); g.lineWidth = 1; g.beginPath(); g.moveTo(Math.round(x) + 0.5, y0); g.lineTo(Math.round(x) + 0.5, y1); g.stroke(); for (const [s, p] of rows) { g.fillStyle = css(`--v${s.i}`); g.strokeStyle = css('--panel'); g.lineWidth = 2; g.beginPath(); g.arc(X(p[0]), Y(p[1]), 5, 0, 7); g.fill(); g.stroke(); }
      const nm = (s) => [...series].find((z) => z[1] === s)[0]; tip.hidden = false; tip.innerHTML = `<span class="meta">${new Date(rows[0][1][0]).toLocaleTimeString()}</span>${rows.map(([s, p]) => `<div><i style="background:var(--v${s.i})"></i>${esc(nm(s))} <b>${fmt(p[1])}</b></div>`).join('')}`; const w = tip.offsetWidth; tip.style.left = `${x + 14 + w > W ? x - w - 14 : x + 14}px`;
    } else tip.hidden = true;
  }
  cv.onpointermove = (e) => { const r = cv.getBoundingClientRect(); hover = map ? Math.max(map.x0, Math.min(map.x1, e.clientX - r.left)) : null; draw(); }; cv.onpointerleave = () => { hover = null; draw(); };
  box.querySelector('select').onchange = (e) => { span = +e.target.value; draw(); };
  return { add, draw, clear() { series.clear(); legend(); draw(); }, csv() { const r = []; for (const [n, s] of series) for (const [t, v] of s.p) r.push([t, n, v]); r.sort((a, b) => a[0] - b[0]); return `${L('ora;nome;valore', 'time;name;value')}\r\n${r.map(([t, n, v]) => `${new Date(t).toISOString()};${n};${IT ? String(v).replace('.', ',') : v}`).join('\r\n')}\r\n`; }, get size() { return series.size; } };
}

async function serialDialog(d, net = false) {
  if (!net && !('serial' in navigator)) { await dialog(`<h3>${L('Console seriale', 'Serial console')}</h3><p>${L('Serve la finestra di LanUSB con Microsoft Edge o Google Chrome.', 'It needs the LanUSB window with Microsoft Edge or Google Chrome.')}</p><div class="dlg-actions"><button class="btn p" value="">${L('Chiudi', 'Close')}</button></div>`); return; }
  const mem = `lanusb-serial${d ? ':' + d.key : ''}`, o = { baud: 115200, bits: 8, parity: 'n', stop: 1, eol: '\n', time: false, hex: false, view: 'text', quick: null, ...jsonOf(mem, jsonOf('lanusb-serial-last', {})) }, past = o.past || (o.past = []);
  if (!EOLS().some((x) => x[0] === o.eol)) o.eol = '\n';
  const keep = () => { const { past: p, ...x } = o; localStorage.setItem(mem, JSON.stringify({ ...x, past: p.slice(-40) })); localStorage.setItem('lanusb-serial-last', JSON.stringify({ baud: o.baud, eol: o.eol })); };
  const maker = !d || ['printer3d', 'laser', 'cnc'].includes(d.special);
  if (!o.quick) o.quick = maker ? [['M115', L('Che macchina è', 'Which machine')], ['M105', L('Temperature', 'Temperatures')], ['M114', L('Posizione', 'Position')], ['M27', L('Avanzamento', 'Progress')]] : [];
  let open = false, port, plot; const lines = []; let raw = [], tail = '', dirty = false; const dec = new TextDecoder(), opt = (l, v) => l.map(([k, t]) => `<option value="${esc(encodeURIComponent(k))}" ${String(k) === String(v) ? 'selected' : ''}>${esc(t)}</option>`).join('');
  await dialog(`<h3>${L('Console seriale', 'Serial console')}${d ? ` · ${esc(d.name)}` : ''}</h3>
    <div class="row wrap se-top"><label>${L('Velocità', 'Speed')} <select id="se-baud">${opt(BAUDS.map((b) => [b, b]), o.baud)}</select></label>
      <label ${net ? '' : 'hidden'} id="se-pl" hidden>${L('Porta', 'Port')} <select id="se-port"></select></label>
      <label>${L('Formato', 'Format')} <select id="se-fmt">${opt([['8n1', '8N1'], ['8e1', '8E1'], ['8o1', '8O1'], ['8n2', '8N2'], ['7e1', '7E1'], ['7o1', '7O1']], `${o.bits}${o.parity}${o.stop}`)}</select></label>
      <button class="btn p" type="button" id="se-go"></button><button class="btn" type="button" id="se-rst" disabled title="${L('Come il pulsante RESET di Arduino ed ESP32', 'Like the RESET button of Arduino and ESP32')}">${L('Riavvia la scheda', 'Restart the board')}</button><span class="meta" id="se-st" role="status"></span></div>
    <div class="row wrap se-bar"><div class="seg" role="radiogroup" aria-label="${L('Vista', 'View')}">${[['text', L('Testo', 'Text')], ['plot', L('Grafico', 'Chart')]].map(([v, t]) => `<button type="button" role="radio" aria-checked="${o.view === v}" class="${o.view === v ? 'on' : ''}" data-v="${v}">${t}</button>`).join('')}</div>
      <span id="se-to"><label class="chk"><input type="checkbox" id="se-time" ${o.time ? 'checked' : ''}> ${L('Ora', 'Time')}</label><label class="chk"><input type="checkbox" id="se-hex" ${o.hex ? 'checked' : ''}> ${L('Esadecimale', 'Hex')}</label></span><span class="grow"></span><button class="btn" type="button" id="se-clear">${L('Pulisci', 'Clear')}</button><button class="btn" type="button" id="se-save">${L('Salva', 'Save')}</button></div>
    <pre class="serial" id="se-out" tabindex="0" role="log" aria-live="off" aria-label="${L('Messaggi ricevuti', 'Received messages')}"></pre><div class="sp" id="se-plot" hidden></div>
    <div class="chips" id="se-quick"></div>
    <div class="row"><input type="text" id="se-in" class="grow" spellcheck="false" autocomplete="off" disabled placeholder="${L('Comando, poi Invio (freccia su: quelli di prima)', 'Command, then Enter (up arrow: previous ones)')}"><label class="meta">${L('Fine riga', 'Line end')} <select id="se-eol">${opt(EOLS(), o.eol)}</select></label></div>
    <p class="meta">${net ? L('La porta resta sul server: più PC la vedono insieme, senza driver. Aprirla può riavviare la scheda: non farlo durante una stampa 3D. Se un PC prende il dispositivo in USB fisico, si chiude.', 'The port stays on the server: several PCs see it together, with no driver. Opening it may restart the board: do not do it during a 3D print. If a PC takes the device as physical USB, it closes.') : L('Una porta la usa un programma alla volta: chiudi prima PrusaSlicer, LightBurn, Arduino IDE o quello che la sta usando. Collegarsi può riavviare la scheda: non farlo durante una stampa.', 'A port is used by one program at a time: first close PrusaSlicer, LightBurn, Arduino IDE or whatever is using it. Connecting may restart the board: do not do it during a print.')}</p>
    <div class="dlg-actions"><button class="btn" value="">${L('Chiudi', 'Close')}</button></div>`, { wide: true,
    onOpen: () => {
      const out = $('#se-out'), inp = $('#se-in'), val = (id) => decodeURIComponent($(id).value), GO = net ? L('Apri la porta', 'Open the port') : L('Scegli la porta e collega…', 'Choose the port and connect…'); plot = serialPlot($('#se-plot'));
      const say = (t) => { const e = $('#se-st'); if (e) e.textContent = t; };
      const at = (t) => { const x = new Date(t); return `${x.toLocaleTimeString('it-IT')}.${String(x.getMilliseconds()).padStart(3, '0')}  `; };
      const hexText = () => { let r = ''; const b = raw.slice(-16384 - (raw.length % 16)); for (let i = 0; i < b.length; i += 16) { const p = b.slice(i, i + 16); r += `${p.map((v) => v.toString(16).padStart(2, '0')).join(' ').padEnd(49)} ${p.map((v) => (v > 31 && v < 127 ? String.fromCharCode(v) : '·')).join('')}\n`; } return r; };
      const show = (l) => `${o.time ? at(l.t) : ''}${l.d === 'out' ? `› ${l.s}${l.by && l.by !== S.me.name ? `   (${l.by})` : ''}` : l.d === 'note' ? `— ${l.s}${l.by && l.by !== S.me.name ? ` · ${l.by}` : ''} —` : l.s}`;
      const paint = () => { dirty = false; if (!out.isConnected || o.view !== 'text') return; const end = out.scrollHeight - out.scrollTop - out.clientHeight < 40; out.textContent = o.hex ? hexText() : lines.slice(-2500).map(show).join('\n') + (tail ? `${lines.length ? '\n' : ''}${o.time ? at(Date.now()) : ''}${tail}` : ''); if (end) out.scrollTop = out.scrollHeight; };
      const draw = () => { if (!dirty) { dirty = true; requestAnimationFrame(paint); } };
      const on = {
        data(b, dir, by, t) {
          if (dir !== 'in') { if (tail) { lines.push({ t, d: 'in', s: tail }); tail = ''; } lines.push({ t, d: dir, by, s: new TextDecoder().decode(b).replace(/[\r\n]+$/, '') }); return draw(); }
          raw.push(...b); if (raw.length > 80000) raw = raw.slice(-65536);
          const p = (tail + dec.decode(b, { stream: true })).split(/\r\n|\n|\r(?!$)/); tail = p.pop(); const nums = [];
          for (const s of p) { lines.push({ t, d: 'in', s }); nums.push(lineNumbers(s)); }
          // Più righe arrivate insieme: un attimo l'una dall'altra.
          nums.forEach((n, i) => { if (n.length) plot.add(n, t - (nums.length - 1 - i)); });
          if (tail.length > 4000) { lines.push({ t, d: 'in', s: tail }); tail = ''; } if (lines.length > 12000) lines.splice(0, 3000); draw();
        },
        state(r) {
          if (!out.isConnected) return; const was = open; open = r.open; inp.disabled = $('#se-rst').disabled = !open; ['#se-baud', '#se-fmt', '#se-port'].forEach((i) => ($(i).disabled = open)); document.querySelectorAll('#se-quick [data-c]').forEach((b) => (b.disabled = !open));
          $('#se-go').textContent = open ? L('Chiudi la porta', 'Close the port') : GO; $('#se-go').classList.toggle('p', !open); if (open && !was) inp.focus();
          if (open && r.line && net) $('#se-baud').value = r.line.baud;
          const oth = (r.viewers || []).filter((v) => v !== S.me.name); say(open ? `${r.path && r.path !== 'demo' ? r.path + ' · ' : ''}${r.line.baud} baud${oth.length ? ` · ${L('la vede anche', 'also watched by')} ${oth.join(', ')}` : ''}` : r.error || (was ? L('Chiusa', 'Closed') : ''));
        },
      };
      port = net ? netPort(d, on) : ownPort(on);
      const send = async (c) => { if (!open) return; try { await port.send(new TextEncoder().encode(c + val('#se-eol'))); } catch (e) { say(e.message); } };
      $('#se-go').textContent = GO;
      $('#se-go').onclick = async () => {
        if (open) { await act(() => port.close()); return; }
        const f = val('#se-fmt'); Object.assign(o, { baud: +val('#se-baud'), bits: +f[0], parity: f[1], stop: +f[2], eol: val('#se-eol') }); keep(); say(L('Apro…', 'Opening…'));
        try { await port.open({ baud: o.baud, bits: o.bits, parity: o.parity, stop: o.stop }, net ? $('#se-port').value : ''); } catch (e) { say(e.name === 'NotFoundError' ? '' : e.message); }
      };
      $('#se-rst').onclick = () => act(() => port.reset()); $('#se-eol').onchange = () => { o.eol = val('#se-eol'); keep(); };
      $('#se-time').onchange = (e) => { o.time = e.target.checked; keep(); draw(); }; $('#se-hex').onchange = (e) => { o.hex = e.target.checked; keep(); draw(); };
      const view = (v) => { o.view = v; keep(); document.querySelectorAll('.se-bar [data-v]').forEach((b) => { b.classList.toggle('on', b.dataset.v === v); b.setAttribute('aria-checked', b.dataset.v === v); }); out.hidden = v !== 'text'; $('#se-plot').hidden = v === 'text'; $('#se-to').hidden = v !== 'text'; draw(); plot.draw(); };
      document.querySelectorAll('.se-bar [data-v]').forEach((b) => (b.onclick = () => view(b.dataset.v))); view(o.view);
      let i = past.length;
      inp.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); if (inp.value && past[past.length - 1] !== inp.value) past.push(inp.value); i = past.length; keep(); send(inp.value); inp.value = ''; } else if (e.key === 'ArrowUp' && i > 0) { e.preventDefault(); inp.value = past[--i]; } else if (e.key === 'ArrowDown') { e.preventDefault(); i = Math.min(past.length, i + 1); inp.value = past[i] || ''; } };
      // Comandi con un nome, per questo dispositivo.
      const quick = () => {
        $('#se-quick').innerHTML = o.quick.map(([c, t], n) => `<span class="chip-b"><button type="button" data-c="${esc(c)}" title="${esc(c)}" ${open ? '' : 'disabled'}>${esc(t)}</button><button type="button" data-qx="${n}" aria-label="${L('Togli', 'Remove')} ${esc(t)}">×</button></span>`).join('') + `<button type="button" class="chip" id="se-qa">＋ ${L('Comando rapido', 'Quick command')}</button>`;
        document.querySelectorAll('#se-quick [data-c]').forEach((b) => (b.onclick = () => send(b.dataset.c))); document.querySelectorAll('#se-quick [data-qx]').forEach((b) => (b.onclick = () => { o.quick.splice(+b.dataset.qx, 1); keep(); quick(); }));
        $('#se-qa').onclick = () => { const box = $('#se-quick'); box.innerHTML = `<input type="text" id="se-qn" maxlength="30" placeholder="${L('Nome, es. Tara', 'Name, e.g. Tare')}"><input type="text" id="se-qc" maxlength="200" placeholder="${L('Comando da mandare', 'Command to send')}"><button type="button" class="btn p" id="se-qok">${L('Aggiungi', 'Add')}</button>`; const ok = () => { const c = $('#se-qc').value, t = $('#se-qn').value.trim(); if (c) o.quick.push([c, t || c]); keep(); quick(); }; $('#se-qok').onclick = ok; box.querySelectorAll('input').forEach((x) => (x.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); ok(); } else if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); quick(); } })); $('#se-qn').focus(); };
      };
      quick();
      $('#se-clear').onclick = () => { lines.length = 0; raw = []; tail = ''; plot.clear(); draw(); };
      $('#se-save').onclick = () => { const pl = o.view === 'plot' && plot.size, t = pl ? '\ufeff' + plot.csv() : o.hex ? hexText() : lines.map(show).join('\r\n') + (tail ? '\r\n' + tail : ''), u = URL.createObjectURL(new Blob([t], { type: 'text/plain' })); downloadUrl(u, fixName(`${L('seriale', 'serial')} ${stamp()}.${pl ? 'csv' : 'txt'}`)); setTimeout(() => URL.revokeObjectURL(u), 60000); };
      if (net) port.look().then((r) => { if (!out.isConnected) return; $('#se-port').innerHTML = r.ports.map((p) => `<option>${esc(p)}</option>`).join(''); $('#se-pl').hidden = r.ports.length < 2; if (r.open) port.join(); else if (!r.ports.length) say(L('Il server non vede la porta: manca il driver della scheda?', 'The server does not see the port: is the board driver missing?')); }, (e) => say(e.message));
    } });
  if (port) await port.leave();
}
