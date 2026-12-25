// LanUSB: lettore del video delle webcam, usato dalla finestra di LanUSB e
// dalla pagina per OBS («lanusb webcam … --serve»).
'use strict';
const VL = (it, en) => ((document.documentElement.lang || navigator.language || '').toLowerCase().startsWith('it') ? it : typeof LX === 'function' ? LX(en, it) : en);
let videoAcceptCache = null;

// Codec che questo PC decodifica nel chip video (WebCodecs).
const VIDEO_PROBES = [['av1', 'av01.0.13M.08'], ['hevc', 'hev1.1.6.L153.B0'], ['h264', 'avc1.640033']];
async function videoAccept() {
  if (videoAcceptCache) return videoAcceptCache;
  const out = [];
  if (window.VideoDecoder && window.EncodedVideoChunk) {
    for (const [name, codec] of VIDEO_PROBES) {
      try {
        const hw = await VideoDecoder.isConfigSupported({ codec, hardwareAcceleration: 'prefer-hardware' });
        if (hw.supported) { out.push(name); continue; }
        // Senza chip video: H.264 costa poco e va sempre; gli altri («sw:»)
        // il server li usa solo se scelti nelle impostazioni della webcam.
        if ((await VideoDecoder.isConfigSupported({ codec })).supported) out.push(name === 'h264' ? name : 'sw:' + name);
      } catch (e) { /* codec sconosciuto a questo browser */ }
    }
  }
  return (videoAcceptCache = out);
}

// Lettore del video: legge il flusso multipart del server, decodifica JPEG
// (createImageBitmap) o H.264/H.265/AV1 (WebCodecs), disegna sempre
// l'immagine più recente e ogni secondo dice al server quante ne mostra.
// Facoltativi: `quality()` (null = automatica, 0 = originale, altezza)
// mandata al server col riscontro, `filter()` (filtro del disegno, es.
// regolazioni fatte su questo PC), `onLadder(altezze)`, `reconnect` (se il
// flusso cade si ricollega da solo).
function videoPlayer(canvas, urls, { onInfo, onError, onLive, quality, filter, onLadder, reconnect }) {
  const ctl = new AbortController();
  const sid = Math.random().toString(16).slice(2, 10);
  const ctx = canvas.getContext('2d');
  const st = { shown: 0, busyMs: 0, bytes: 0, w: 0, h: 0, codec: '', info: '', hw: false };
  let latest = null; let decoder = null; let cfg = ''; let waitKey = true; let ts = 0;
  let jpegBusy = false; let jpegNext = null; let stopped = false;
  const starts = new Map();
  const show = (img, w, h, t0) => {
    if (latest) latest.close();
    latest = img; st.w = w; st.h = h;
    st.busyMs += performance.now() - t0;
  };
  const paint = () => {
    if (stopped) return;
    if (latest) {
      if (canvas.width !== st.w || canvas.height !== st.h) { canvas.width = st.w; canvas.height = st.h; }
      const f = (filter && filter()) || 'none';
      if (ctx.filter !== f) ctx.filter = f;
      ctx.drawImage(latest, 0, 0, st.w, st.h);
      latest.close(); latest = null; st.shown++;
    }
    requestAnimationFrame(paint);
  };
  requestAnimationFrame(paint);
  const jpeg = (data) => {
    if (jpegBusy) { jpegNext = data; return; } // si tiene solo la più recente
    jpegBusy = true;
    const t0 = performance.now();
    createImageBitmap(new Blob([data], { type: 'image/jpeg' })).then((b) => show(b, b.width, b.height, t0)).catch(() => {}).finally(() => {
      jpegBusy = false;
      if (jpegNext) { const n = jpegNext; jpegNext = null; jpeg(n); }
    });
  };
  const coded = (data, h) => {
    const key = h['x-key'] === '1';
    const want = `${h['x-codec'] || ''}|${h['x-size'] || ''}`;
    if (!decoder || decoder.state === 'closed' || (key && want !== cfg)) {
      if (!key || !h['x-codec']) return; // si aspetta un fotogramma che si decodifica da solo
      if (decoder && decoder.state !== 'closed') decoder.close();
      decoder = new VideoDecoder({
        output: (f) => { const t0 = starts.get(f.timestamp) ?? performance.now(); starts.delete(f.timestamp); show(f, f.displayWidth, f.displayHeight, t0); },
        error: (e) => { console.warn('video decoder:', e && e.message); waitKey = true; decoder = null; },
      });
      // Il browser usa da solo il chip video quando c'è.
      decoder.configure({ codec: h['x-codec'], optimizeForLatency: true });
      cfg = want; waitKey = false;
    }
    if (waitKey && !key) return;
    // Il PC non tiene il passo: si salta al prossimo fotogramma chiave (il
    // server intanto scende di gradino).
    if (decoder.decodeQueueSize > 4) { waitKey = true; return; }
    waitKey = false;
    ts += 1000;
    starts.set(ts, performance.now());
    if (starts.size > 64) starts.delete(starts.keys().next().value);
    decoder.decode(new EncodedVideoChunk({ type: key ? 'key' : 'delta', timestamp: ts, data }));
  };
  let tries = 0; let ladder = '';
  // Flusso caduto (cambio di modalità della webcam, rete): si riprova.
  const again = (m) => {
    if (stopped) return;
    if (!reconnect || tries >= 30) { onError(m); return; }
    tries++;
    onError(m + VL(' · ricollegamento…', ' · reconnecting…'));
    decoder = null; waitKey = true;
    setTimeout(() => { if (!stopped) run(); }, Math.min(5000, 800 * tries));
  };
  const run = async () => {
    const accept = await videoAccept();
    const url = urls.stream(accept, sid);
    let r;
    try { r = await fetch(url, { signal: ctl.signal, cache: 'no-store' }); } catch (e) { if (!stopped) again(VL('Server non raggiungibile: ', 'Server not reachable: ') + e.message); return; }
    if (!r.ok) { const j = await r.json().catch(() => null); again(VL('Video non disponibile: ', 'Video not available: ') + ((j && j.error) || r.status)); return; }
    const reader = r.body.getReader();
    let buf = new Uint8Array(0);
    const dec = new TextDecoder();
    for (;;) {
      let chunk;
      try { chunk = await reader.read(); } catch (e) { break; }
      if (chunk.done) break;
      st.bytes += chunk.value.length;
      const nb = new Uint8Array(buf.length + chunk.value.length); nb.set(buf); nb.set(chunk.value, buf.length); buf = nb;
      for (;;) {
        // --confine, intestazioni, riga vuota, Content-Length byte.
        let he = -1;
        for (let i = 0; i + 3 < buf.length; i++) if (buf[i] === 13 && buf[i + 1] === 10 && buf[i + 2] === 13 && buf[i + 3] === 10) { he = i; break; }
        if (he < 0) break;
        const head = dec.decode(buf.subarray(0, he));
        const h = {};
        for (const line of head.split('\r\n')) { const c = line.indexOf(':'); if (c > 0) h[line.slice(0, c).trim().toLowerCase()] = line.slice(c + 1).trim(); }
        const len = +h['content-length'];
        if (!(len >= 0)) { buf = buf.subarray(he + 4); continue; }
        if (buf.length < he + 4 + len) break;
        const data = buf.slice(he + 4, he + 4 + len);
        buf = buf.subarray(he + 4 + len);
        // Salta il «\r\n» dopo i dati.
        while (buf.length && (buf[0] === 13 || buf[0] === 10)) buf = buf.subarray(1);
        const type = h['content-type'] || 'image/jpeg';
        st.codec = type; st.info = h['x-info'] || st.info;
        tries = 0;
        const lad = (st.info.split(';')[3] || '');
        if (lad !== ladder) { ladder = lad; if (onLadder) onLadder(lad ? lad.split(',').map(Number) : []); }
        if (h['x-size']) { const [w, hh] = h['x-size'].split('x').map(Number); st.sw = w; st.sh = hh; }
        onLive();
        try { if (type === 'image/jpeg') jpeg(data); else coded(data, h); } catch (e) { console.warn('video:', e && e.message); waitKey = true; decoder = null; }
      }
    }
    if (!stopped) again(reconnect ? VL('Il video si è interrotto', 'The video stopped') : VL('Il video si è interrotto: riapri la finestra', 'The video stopped: reopen the window'));
  };
  run();
  // Ogni secondo: statistiche a video e riscontro al server.
  let last = { shown: 0, busy: 0, bytes: 0 };
  const timer = setInterval(() => {
    const n = st.shown - last.shown;
    const busy = st.busyMs - last.busy;
    const mbit = ((st.bytes - last.bytes) * 8) / 1e6;
    last = { shown: st.shown, busy: st.busyMs, bytes: st.bytes };
    const names = { 'image/jpeg': 'MJPEG', 'video/h264': 'H.264', 'video/hevc': 'H.265', 'video/av1': 'AV1' };
    const [rung, enc2, why] = (st.info || '').split(';');
    const whyText = { rete: VL('limitato dalla rete', 'limited by the network'), postazione: VL('limitato da questo PC', 'limited by this PC'), server: VL('limitato dal server', 'limited by the server'), originale: VL('immagini originali della webcam, ridotte da questo PC (il server non ce la fa)', 'original webcam images, scaled by this PC (the server cannot keep up)'), margine: VL('qualità in salita', 'quality going up'), scelta: VL('qualità scelta a mano', 'quality chosen by hand') }[why] || '';
    onInfo(`${st.w || st.sw || '?'}×${st.h || st.sh || '?'} · ${n} fps · ${names[st.codec] || st.codec}${enc2 && enc2 !== 'mjpeg' ? ' (' + enc2 + ')' : ''} · ${mbit.toFixed(1)} Mbit/s${rung ? ' · ' + VL('gradino ', 'step ') + rung : ''}${whyText ? ' · ' + whyText : ''}`);
    const q = quality ? quality() : null;
    fetch(urls.feedback, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ sid, fps: n, decode_ms: n ? busy / n : 0, quality: q === undefined ? null : q }) }).catch(() => {});
  }, 1000);
  return () => {
    stopped = true; clearInterval(timer); ctl.abort();
    if (decoder && decoder.state !== 'closed') decoder.close();
    if (latest) latest.close();
  };
}

