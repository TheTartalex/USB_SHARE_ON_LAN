// LanUSB: strumenti di «Guarda live» (ingrandimento, rotazione, fermo immagine,
// griglia, confronto, note e misure, foto, movimento, messa a fuoco,
// finestrella) e la pagina «Regia» con tutte le webcam insieme.
// Tutto si calcola su questo PC: il server non lavora di più.
'use strict';

const LIVE_ICONS = {
  zoomin: '<circle cx="10.5" cy="10.5" r="6.5"/><path d="M15.5 15.5 21 21M10.5 7.8v5.4M7.8 10.5h5.4"/>',
  zoomout: '<circle cx="10.5" cy="10.5" r="6.5"/><path d="M15.5 15.5 21 21M7.8 10.5h5.4"/>',
  fit: '<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>',
  rotate: '<path d="M19.5 12a7.5 7.5 0 1 1-2.4-5.5"/><path d="M19.8 3v4.4h-4.4"/>',
  mirror: '<path d="M12 3v18" stroke-dasharray="2 2.4"/><path d="M9 7 3.5 17H9zM15 7l5.5 10H15z"/>',
  freeze: '<path d="M8.5 5v14M15.5 5v14"/>',
  play: '<path d="M7.5 5v14l11-7z"/>',
  grid: '<rect x="3.5" y="4.5" width="17" height="15" rx="1.5"/><path d="M9.2 4.5v15M14.8 4.5v15M3.5 9.5h17M3.5 14.5h17"/>',
  compare: '<rect x="3.5" y="5" width="17" height="14" rx="1.5"/><path d="M12 3v18M6 15l2.5-3 2 2.2"/>',
  pen: '<path d="M4 20l1-4.5L16.5 4 20 7.5 8.5 19z"/><path d="M14 6.5 17.5 10"/>',
  motion: '<circle cx="12" cy="12" r="2.6"/><path d="M7 7a7 7 0 0 0 0 10M17 7a7 7 0 0 1 0 10M4.4 4.4a10.7 10.7 0 0 0 0 15.2M19.6 4.4a10.7 10.7 0 0 1 0 15.2"/>',
  focus: '<path d="M4 8.5V6a2 2 0 0 1 2-2h2.5M15.5 4H18a2 2 0 0 1 2 2v2.5M20 15.5V18a2 2 0 0 1-2 2h-2.5M8.5 20H6a2 2 0 0 1-2-2v-2.5"/><circle cx="12" cy="12" r="3"/>',
  pip: '<rect x="3" y="4.5" width="18" height="15" rx="2"/><rect x="11.5" y="11.5" width="7" height="5.5" rx="1" fill="currentColor"/>',
  vcam: '<rect x="2.5" y="6" width="12.5" height="12" rx="2.5"/><path d="M15 10.5l6-3.3v9.6l-6-3.3z"/>',
  hold: '<path d="M3 3l18 18"/><path d="M9 6h4a2 2 0 0 1 2 2v2.5l6-3.3v9.6l-2-1.1M15 15v1a2 2 0 0 1-2 2H4.5a2 2 0 0 1-2-2V8a2 2 0 0 1 1.7-2"/>',
  photo: '<path d="M4 8h3l1.6-2.5h6.8L17 8h3a1 1 0 0 1 1 1v9.5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V9a1 1 0 0 1 1-1z"/><circle cx="12" cy="13.4" r="3.6"/>',
};
const liveIcon = (n) => `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${LIVE_ICONS[n]}</svg>`;

// Barra degli strumenti (l'html va nella finestra, gli eventi li mette liveTools).
function liveToolbar() {
  const b = (id, icon, title, key) => `<button class="tool" type="button" id="lt-${id}" title="${esc(title)}${key ? ` (${key})` : ''}" aria-label="${esc(title)}">${liveIcon(icon)}</button>`;
  return `<div class="tools" id="lt" role="toolbar" aria-label="${L('Strumenti', 'Tools')}">
    <span class="tgroup">${b('zoomout', 'zoomout', L('Riduci', 'Zoom out'), '−')}<span class="tval" id="lt-zoom">100%</span>${b('zoomin', 'zoomin', L('Ingrandisci (anche con la rotellina)', 'Zoom in (also with the wheel)'), '+')}${b('fit', 'fit', L('Immagine intera', 'Whole picture'), '0')}</span>
    <span class="tgroup">${b('rotate', 'rotate', L('Ruota di 90°', 'Rotate by 90°'), 'R')}${b('mirror', 'mirror', L('Specchia', 'Mirror'), 'M')}</span>
    <span class="tgroup">${b('freeze', 'freeze', L('Fermo immagine', 'Freeze'), L('Spazio', 'Space'))}${b('grid', 'grid', L('Griglia: terzi, centro, fitta', 'Grid: thirds, centre, fine'), 'G')}${b('compare', 'compare', L('Confronta con una foto', 'Compare with a photo'), 'C')}${b('pen', 'pen', L('Note e misure', 'Notes and measures'), 'N')}</span>
    <span class="tgroup">${b('focus', 'focus', L('Aiuto per la messa a fuoco', 'Focus aid'), 'A')}${b('motion', 'motion', L('Avvisa se qualcosa si muove', 'Alert when something moves'), '')}${b('pip', 'pip', L('Finestrella sempre in primo piano', 'Small window always on top'), 'W')}</span>
    <span class="tgroup">${b('photo', 'photo', L('Foto di quello che vedi', 'Photo of what you see'), 'P')}</span>
    <span class="tgroup" id="lt-vc">${b('vcam', 'vcam', L('Manda questa inquadratura alla webcam virtuale (Zoom, Teams, OBS…): ingrandisci, sposta e gira qui, e chi guarda ti segue', 'Send this framing to the virtual webcam (Zoom, Teams, OBS…): zoom, move and turn here, and viewers follow you'), 'V')}${b('hold', 'hold', L('Pausa per chi guarda: resta l\'ultima immagine', 'Pause for viewers: the last picture stays'), 'H')}</span>
  </div>
  <div class="tpanel" id="lt-cmp" hidden></div>
  <div class="tpanel" id="lt-notes" hidden></div>
  <div class="tpanel" id="lt-mot" hidden></div>`;
}

const LIVE_COLORS = ['#ff3b30', '#ffcc00', '#34c759', '#0a84ff', '#ffffff', '#111111'];

// `view` contiene `stage` (grande come il video, in pixel) con sopra i livelli.
// Restituisce { close, dirty }.
function liveTools({ view, stage, canvas, name, key, msg, full }) {
  const layer = (cls) => { const c = document.createElement('canvas'); c.className = 'clayer ' + cls; c.hidden = true; stage.appendChild(c); return c; };
  const still = layer('still'); const cmp = layer('cmp'); const grid = layer('grid'); const notes = layer('notes');
  notes.hidden = false;
  const saveKey = `lanusb-live:${key}`;
  let saved = {};
  try { saved = JSON.parse(localStorage.getItem(saveKey) || '{}'); } catch (e) { saved = {}; }
  const v = { zoom: 1, x: 0, y: 0, rot: saved.rot || 0, mir: !!saved.mir, fit: 1, w: 0, h: 0 };
  const keep = (o) => { Object.assign(saved, o); try { localStorage.setItem(saveKey, JSON.stringify(saved)); } catch (e) { /* memoria piena */ } };
  const el = (id) => document.getElementById('lt-' + id);
  let closed = false;

  // ---- misura, posizione e rotazione dell'immagine
  const side = () => v.rot % 180 !== 0;
  function lay() {
    if (closed) return;
    const w = canvas.width, h = canvas.height;
    if (w !== v.w || h !== v.h) {
      const kx = v.w ? w / v.w : 1;
      // Cambia la qualità, non l'immagine: note e misure restano al loro posto.
      if (v.w && Math.abs(v.w / v.h - w / h) < 0.02) for (const s of shapes) { s.p = s.p.map(([x, y]) => [x * kx, y * kx]); }
      v.w = w; v.h = h;
      stage.style.width = w + 'px'; stage.style.height = h + 'px';
      drawGrid(); drawCompare(); drawNotes();
    }
    const [vw, vh] = side() ? [h, w] : [w, h];
    const fullscreen = document.fullscreenElement && document.fullscreenElement.contains(view);
    const W = view.clientWidth || 640;
    if (!fullscreen) view.style.height = Math.round(Math.min(W * vh / vw, Math.max(220, Math.min(innerHeight * 0.62, innerHeight - 400)))) + 'px'; else view.style.height = '';
    const H = view.clientHeight;
    v.fit = Math.min(W / vw, H / vh);
    const k = v.fit * v.zoom;
    const mx = Math.max(0, (vw * k - W) / 2), my = Math.max(0, (vh * k - H) / 2);
    v.x = Math.max(-mx, Math.min(mx, v.x)); v.y = Math.max(-my, Math.min(my, v.y));
    stage.style.transform = `translate(-50%, -50%) translate(${v.x}px, ${v.y}px) scale(${k}) rotate(${v.rot}deg) scaleX(${v.mir ? -1 : 1})`;
    if (el('zoom')) el('zoom').textContent = Math.round(v.zoom * 100) + '%';
    view.classList.toggle('zoomed', v.zoom > 1.001);
    if (el('mirror')) el('mirror').classList.toggle('on', v.mir);
    if (vc.on) pushLook();
  }
  // ---- la stessa inquadratura per la webcam virtuale
  const vc = { on: false, hold: false, sent: '' };
  const vcUse = 'vcam:' + key;
  function look() {
    const [rw, rh] = side() ? [v.h, v.w] : [v.w, v.h], k = v.fit * v.zoom || 1;
    const c = (p, len) => (len ? Math.max(0, Math.min(1, 0.5 - p / (k * len))) : 0.5);
    return { zoom: v.zoom, x: c(v.x, rw), y: c(v.y, rh), rot: v.rot, mirror: v.mir, pause: vc.hold };
  }
  // Subito, e poi al massimo una ogni 120 ms mentre si trascina.
  function pushLook() {
    if (pushLook.t || closed) return;
    const go = () => { const b = JSON.stringify(look()); if (b === vc.sent) return; vc.sent = b; call(`/api/look?key=${enc(key)}`, { method: 'PUT', json: JSON.parse(b) }).catch((e) => msg(e.message)); };
    pushLook.t = setTimeout(() => { pushLook.t = 0; if (vc.on) go(); }, 120);
  }
  function drawVc() {
    if (!el('vcam')) return;
    el('vcam').classList.toggle('on', vc.on); el('hold').classList.toggle('on', vc.hold); el('hold').disabled = !vc.on;
  }
  async function toggleVc() {
    if (vc.on) { vc.on = false; vc.hold = false; vc.sent = ''; await call(`/api/look?key=${enc(key)}`, { method: 'PUT', json: {} }); drawVc(); msg(L('Webcam virtuale: di nuovo l\'immagine intera', 'Virtual webcam: the whole picture again')); return; }
    const uses = await call('/api/uses', { fresh: true });
    const running = uses.some((u) => u.key === vcUse && u.running);
    vc.on = true; vc.sent = ''; pushLook(); drawVc();
    if (!running) {
      await call(`/api/use/${enc(vcUse)}`, { method: 'POST', json: { name } }).catch((e) => { vc.on = false; drawVc(); throw e; });
      await new Promise((r) => setTimeout(r, 1500));
      const u = (await call('/api/uses', { fresh: true })).find((x) => x.key === vcUse);
      if (u && !u.running) { vc.on = false; drawVc(); throw new Error(u.log.filter(Boolean).pop() || L('la webcam virtuale non parte', 'the virtual webcam does not start')); }
    }
    msg(L('In onda come «LanUSB Webcam»: chi guarda vede questa inquadratura', 'On air as “LanUSB Webcam”: viewers see this framing'));
  }
  const zoomTo = (z, cx = 0, cy = 0) => {
    const n = Math.max(1, Math.min(12, z));
    const r = n / v.zoom;
    v.x = cx - (cx - v.x) * r; v.y = cy - (cy - v.y) * r; v.zoom = n;
    if (n === 1) { v.x = 0; v.y = 0; }
    lay();
  };
  // Dal puntatore ai pixel del video (inverso della trasformazione).
  const at = (e) => {
    const r = view.getBoundingClientRect();
    let x = e.clientX - r.left - r.width / 2 - v.x, y = e.clientY - r.top - r.height / 2 - v.y;
    const k = v.fit * v.zoom; x /= k; y /= k;
    const a = -v.rot * Math.PI / 180;
    const X = x * Math.cos(a) - y * Math.sin(a), Y = x * Math.sin(a) + y * Math.cos(a);
    return [(v.mir ? -X : X) + v.w / 2, Y + v.h / 2];
  };
  const smooth = () => { stage.classList.add('smooth'); clearTimeout(smooth.t); smooth.t = setTimeout(() => stage.classList.remove('smooth'), 260); };

  // ---- griglia
  const GRIDS = ['', 'terzi', 'centro', 'fitta'];
  let gridKind = GRIDS.includes(saved.grid) ? saved.grid : '';
  function drawGrid() {
    grid.hidden = !gridKind;
    if (el('grid')) el('grid').classList.toggle('on', !!gridKind);
    if (!gridKind || !v.w) return;
    grid.width = v.w; grid.height = v.h;
    const g = grid.getContext('2d');
    const line = (x1, y1, x2, y2) => { g.beginPath(); g.moveTo(x1, y1); g.lineTo(x2, y2); g.stroke(); };
    const all = () => {
      if (gridKind === 'terzi') for (const f of [1 / 3, 2 / 3]) { line(v.w * f, 0, v.w * f, v.h); line(0, v.h * f, v.w, v.h * f); }
      else if (gridKind === 'fitta') { const s = v.w / 16; for (let x = (v.w / 2) % s; x < v.w; x += s) line(x, 0, x, v.h); for (let y = (v.h / 2) % s; y < v.h; y += s) line(0, y, v.w, y); }
      else { line(v.w / 2, 0, v.w / 2, v.h); line(0, v.h / 2, v.w, v.h / 2); for (const r of [0.12, 0.3]) { g.beginPath(); g.arc(v.w / 2, v.h / 2, v.h * r, 0, Math.PI * 2); g.stroke(); } }
    };
    const t = Math.max(1, v.w / 1100);
    g.lineWidth = t * 2.4; g.strokeStyle = 'rgba(0,0,0,.35)'; all();
    g.lineWidth = t; g.strokeStyle = 'rgba(255,255,255,.75)'; all();
  }

  // ---- fermo immagine
  let frozen = false;
  function freeze(on) {
    frozen = on;
    if (on && v.w) { still.width = v.w; still.height = v.h; still.getContext('2d').drawImage(canvas, 0, 0); }
    still.hidden = !on;
    const b = el('freeze');
    if (b) { b.classList.toggle('on', on); b.innerHTML = liveIcon(on ? 'play' : 'freeze'); b.title = on ? L('Riprendi dal vivo (Spazio)', 'Back to live (Space)') : L('Fermo immagine (Spazio)', 'Freeze (Space)'); }
    view.classList.toggle('frozen', on);
  }
  const frame = () => (frozen ? still : canvas);

  // ---- foto di questa visione, in fila sotto l'immagine
  const photos = [];
  const stamp = () => new Date().toLocaleString(IT ? 'it-IT' : 'en-GB').replace(/[/:]/g, '-').replace(',', '');
  const toBlob = (c, q = 0.93) => new Promise((ok, no) => c.toBlob((b) => (b ? ok(b) : no(new Error(L('foto non riuscita', 'photo failed')))), 'image/jpeg', q));
  // Quello che si vede: ritaglio, rotazione, confronto e note, nei pixel del video.
  function compose() {
    const W = view.clientWidth, H = view.clientHeight, k = v.fit * v.zoom;
    const [vw, vh] = side() ? [v.h, v.w] : [v.w, v.h];
    const cw = Math.min(W, vw * k), ch = Math.min(H, vh * k);
    const out = document.createElement('canvas');
    out.width = Math.max(2, Math.round(cw / k)); out.height = Math.max(2, Math.round(ch / k));
    const g = out.getContext('2d');
    g.translate(out.width / 2 + v.x / k, out.height / 2 + v.y / k);
    g.rotate(v.rot * Math.PI / 180);
    g.scale(v.mir ? -1 : 1, 1);
    for (const c of [frame(), cmp, notes]) if (!c.hidden && c.width) { g.globalAlpha = c === cmp ? Number(cmp.style.opacity || 1) : 1; g.drawImage(c, -v.w / 2, -v.h / 2, v.w, v.h); }
    return out;
  }
  async function takePhoto({ save = true, why = '' } = {}) {
    if (!v.w) return null;
    const blob = await toBlob(compose());
    const raw = await toBlob(frame());
    const p = { blob, raw, url: URL.createObjectURL(blob), name: `${name} ${stamp()}${why ? ' ' + why : ''}.jpg`.replace(/[\\/:*?"<>|]/g, '_') };
    photos.unshift(p);
    for (const old of photos.splice(40)) URL.revokeObjectURL(old.url);
    if (save) { downloadUrl(p.url, p.name); view.classList.remove('flash'); void view.offsetWidth; view.classList.add('flash'); }
    drawPhotos();
    return p;
  }
  function drawPhotos() {
    const box = document.getElementById('cam-photos');
    if (!box) return;
    box.innerHTML = photos.length ? `<div class="shots">${photos.map((p, i) => `<figure class="shot"><img src="${p.url}" alt="${esc(p.name)}" data-cmp="${i}" title="${L('Clic: confronta con il video', 'Click: compare with the video')}"><figcaption><button type="button" class="lnk" data-copy="${i}">${L('Copia', 'Copy')}</button><button type="button" class="lnk" data-save="${i}">${L('Salva', 'Save')}</button></figcaption></figure>`).join('')}</div>` : '';
    box.querySelectorAll('[data-cmp]').forEach((im) => { im.onclick = () => useCompare(photos[im.dataset.cmp].raw); });
    box.querySelectorAll('[data-save]').forEach((b) => { b.onclick = () => { const p = photos[b.dataset.save]; downloadUrl(p.url, p.name); }; });
    box.querySelectorAll('[data-copy]').forEach((b) => { b.onclick = () => copyImage(photos[b.dataset.copy].blob); });
  }
  async function copyImage(blob) {
    try {
      const bm = await createImageBitmap(blob);
      const c = document.createElement('canvas'); c.width = bm.width; c.height = bm.height; c.getContext('2d').drawImage(bm, 0, 0);
      const png = await new Promise((r) => c.toBlob(r, 'image/png'));
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': png })]);
      toast(L('Foto copiata: incollala dove vuoi (Ctrl+V)', 'Photo copied: paste it anywhere (Ctrl+V)'));
    } catch (e) { msg(L('Copia non riuscita: ', 'Copy failed: ') + e.message); }
  }

  // ---- confronto con una foto: tendina o trasparenza
  let ref = null; let cmpMode = 'tendina'; let cmpVal = 50;
  async function useCompare(blob) {
    try { const b = await createImageBitmap(blob); if (ref) ref.close(); ref = b; } catch (e) { msg(L('Foto non leggibile', 'Photo not readable')); return; }
    drawCompare(); comparePanel(true);
  }
  function drawCompare() {
    cmp.hidden = !ref;
    if (el('compare')) el('compare').classList.toggle('on', !!ref);
    if (!ref || !v.w) return;
    cmp.width = v.w; cmp.height = v.h;
    const g = cmp.getContext('2d');
    const k = Math.min(v.w / ref.width, v.h / ref.height);
    const w = ref.width * k, h = ref.height * k;
    if (cmpMode === 'tendina') {
      const x = v.w * cmpVal / 100;
      g.save(); g.beginPath(); g.rect(0, 0, x, v.h); g.clip();
      g.fillStyle = '#000'; g.fillRect(0, 0, x, v.h);
      g.drawImage(ref, (v.w - w) / 2, (v.h - h) / 2, w, h); g.restore();
      g.fillStyle = '#fff'; g.fillRect(x - v.w / 700, 0, v.w / 350, v.h);
      cmp.style.opacity = 1;
    } else {
      g.drawImage(ref, (v.w - w) / 2, (v.h - h) / 2, w, h);
      cmp.style.opacity = cmpVal / 100;
    }
  }
  function comparePanel(on) {
    const box = el('cmp'); if (!box) return;
    box.hidden = !on;
    if (!on) return;
    box.innerHTML = `<b>${L('Confronto', 'Compare')}</b>
      ${ref ? `<label class="chk"><input type="radio" name="lt-cm" value="tendina" ${cmpMode === 'tendina' ? 'checked' : ''}> ${L('Tendina', 'Slider')}</label>
      <label class="chk"><input type="radio" name="lt-cm" value="trasparenza" ${cmpMode !== 'tendina' ? 'checked' : ''}> ${L('Trasparenza', 'Transparency')}</label>
      <input type="range" id="lt-cv" min="0" max="100" value="${cmpVal}" aria-label="${L('Quantità', 'Amount')}">
      <button class="btn" type="button" id="lt-cx">${L('Togli', 'Remove')}</button>` : `<span class="meta">${L('Scegli una foto di prima: la vedi sopra il video, per rimettere tutto nella stessa posizione o vedere cosa è cambiato.', 'Pick an earlier photo: it shows over the video, to put everything back in the same position or to see what changed.')}</span>`}
      <button class="btn" type="button" id="lt-cn">${L('Usa l’immagine di adesso', 'Use the current picture')}</button>
      <label class="btn">${L('Da un file…', 'From a file…')}<input type="file" accept="image/*" id="lt-cf" hidden></label>`;
    box.querySelectorAll('[name="lt-cm"]').forEach((r) => { r.onchange = () => { cmpMode = r.value; drawCompare(); }; });
    const cv = el('cv'); if (cv) cv.oninput = () => { cmpVal = Number(cv.value); drawCompare(); };
    const cx = el('cx'); if (cx) cx.onclick = () => { ref.close(); ref = null; drawCompare(); comparePanel(false); };
    el('cn').onclick = async () => useCompare(await toBlob(frame()));
    el('cf').onchange = (e) => { if (e.target.files[0]) useCompare(e.target.files[0]); };
  }

  // ---- note e misure (pixel del video, si ridisegnano a ogni cambio)
  const shapes = []; let tool = ''; let color = LIVE_COLORS[0]; let cur = null;
  let mm = saved.mm || 0; // millimetri per pixel, sulla larghezza del video (mm*w)
  const lenText = (s) => {
    const [a, b] = [s.p[0], s.p[s.p.length - 1]];
    const px = Math.hypot(b[0] - a[0], b[1] - a[1]);
    if (!mm) return Math.round(px) + ' px';
    const l = px / v.w * mm;
    return (l < 1 ? (l * 1000).toFixed(0) + ' µm' : l < 100 ? l.toFixed(2) + ' mm' : (l / 10).toFixed(1) + ' cm').replace('.', IT ? ',' : '.');
  };
  function drawNotes() {
    if (!v.w) return;
    if (!shapes.length && !cur) { notes.width = 1; notes.height = 1; return; }
    if (notes.width !== v.w || notes.height !== v.h) { notes.width = v.w; notes.height = v.h; }
    const g = notes.getContext('2d');
    g.clearRect(0, 0, v.w, v.h);
    const t = Math.max(2, v.w / 380);
    const label = (txt, x, y, c) => {
      const px = Math.max(14, v.w / 46);
      g.save(); g.translate(x, y); g.scale(v.mir ? -1 : 1, 1); g.rotate((v.mir ? 1 : -1) * v.rot * Math.PI / 180);
      g.font = `600 ${px}px system-ui, "Segoe UI", sans-serif`; g.textBaseline = 'middle';
      const w = g.measureText(txt).width;
      g.fillStyle = c === '#111111' ? 'rgba(255,255,255,.85)' : 'rgba(0,0,0,.6)';
      g.beginPath(); g.roundRect(-px * .35, -px * .72, w + px * .7, px * 1.44, px * .3); g.fill();
      g.fillStyle = c; g.fillText(txt, 0, 0); g.restore();
    };
    for (const s of cur ? [...shapes, cur] : shapes) {
      g.strokeStyle = s.c; g.fillStyle = s.c; g.lineWidth = t; g.lineCap = 'round'; g.lineJoin = 'round';
      const a = s.p[0], b = s.p[s.p.length - 1];
      g.beginPath();
      if (s.t === 'penna') { g.moveTo(...a); for (const p of s.p) g.lineTo(...p); g.stroke(); }
      else if (s.t === 'freccia') {
        const an = Math.atan2(b[1] - a[1], b[0] - a[0]), l = t * 5;
        g.moveTo(...a); g.lineTo(...b);
        g.moveTo(b[0] - l * Math.cos(an - .5), b[1] - l * Math.sin(an - .5)); g.lineTo(...b); g.lineTo(b[0] - l * Math.cos(an + .5), b[1] - l * Math.sin(an + .5)); g.stroke();
      } else if (s.t === 'cerchio') { g.ellipse((a[0] + b[0]) / 2, (a[1] + b[1]) / 2, Math.abs(b[0] - a[0]) / 2, Math.abs(b[1] - a[1]) / 2, 0, 0, Math.PI * 2); g.stroke(); }
      else if (s.t === 'testo') label(s.s, a[0], a[1], s.c);
      else if (s.t === 'misura') {
        const an = Math.atan2(b[1] - a[1], b[0] - a[0]) + Math.PI / 2, l = t * 3;
        g.moveTo(...a); g.lineTo(...b);
        for (const p of [a, b]) { g.moveTo(p[0] - l * Math.cos(an), p[1] - l * Math.sin(an)); g.lineTo(p[0] + l * Math.cos(an), p[1] + l * Math.sin(an)); }
        g.stroke(); label(lenText(s), (a[0] + b[0]) / 2 + t * 4, (a[1] + b[1]) / 2 - t * 4, s.c);
      }
    }
  }
  function setTool(t) {
    tool = t; view.classList.toggle('drawing', !!t);
    const box = el('notes'); if (!box) return;
    box.querySelectorAll('[data-tool]').forEach((b) => b.classList.toggle('on', b.dataset.tool === t));
  }
  function notesPanel(on) {
    const box = el('notes'); if (!box) return;
    box.hidden = !on; el('pen').classList.toggle('on', on);
    if (!on) { setTool(''); return; }
    const T = [['penna', L('Penna', 'Pen')], ['freccia', L('Freccia', 'Arrow')], ['cerchio', L('Cerchio', 'Circle')], ['testo', L('Testo', 'Text')], ['misura', L('Misura', 'Measure')]];
    box.innerHTML = `${T.map(([k, l]) => `<button class="btn" type="button" data-tool="${k}">${l}</button>`).join('')}
      <span class="colors">${LIVE_COLORS.map((c) => `<button type="button" class="dotc ${c === color ? 'on' : ''}" data-c="${c}" style="--c:${c}" aria-label="${L('Colore', 'Colour')} ${c}"></button>`).join('')}</span>
      <button class="btn" type="button" data-un>${L('Annulla ultimo', 'Undo')}</button><button class="btn" type="button" data-cl>${L('Cancella tutto', 'Clear all')}</button>
      <button class="btn" type="button" data-cal title="${L('Misura un oggetto di lunghezza nota (un righello), poi scrivi quanto è lungo', 'Measure something of known length (a ruler), then type how long it is')}">${L('Calibra misura…', 'Calibrate…')}</button>
      <span class="meta" data-mm>${mm ? L('Misure in mm (calibrate per questa webcam)', 'Measures in mm (calibrated for this webcam)') : ''}</span>`;
    box.querySelectorAll('[data-tool]').forEach((b) => { b.onclick = () => setTool(tool === b.dataset.tool ? '' : b.dataset.tool); });
    box.querySelectorAll('[data-c]').forEach((b) => { b.onclick = () => { color = b.dataset.c; box.querySelectorAll('[data-c]').forEach((x) => x.classList.toggle('on', x === b)); }; });
    box.querySelector('[data-un]').onclick = () => { shapes.pop(); drawNotes(); };
    box.querySelector('[data-cl]').onclick = () => { shapes.length = 0; drawNotes(); };
    box.querySelector('[data-cal]').onclick = async () => {
      const s = shapes.filter((x) => x.t === 'misura').pop();
      if (!s) { setTool('misura'); msg(L('Traccia una misura su un oggetto di lunghezza nota, poi premi di nuovo «Calibra misura…»', 'Draw a measure on something of known length, then press “Calibrate…” again')); return; }
      const a = s.p[0], b = s.p[s.p.length - 1];
      const n = parseFloat(String((await typed(L('Quanti millimetri è lunga l’ultima misura?', 'How many millimetres is the last measure?'), '10')) || '').replace(',', '.'));
      if (!(n > 0)) return;
      mm = n / (Math.hypot(b[0] - a[0], b[1] - a[1]) / v.w); keep({ mm }); drawNotes();
      box.querySelector('[data-mm]').textContent = L('Misure in mm (valide finché non cambi distanza o ingrandimento ottico)', 'Measures in mm (valid until distance or optical zoom change)');
    };
    setTool('penna');
  }

  // ---- movimento e messa a fuoco: campione piccolissimo, due volte al secondo
  const probe = document.createElement('canvas'); probe.width = 96; probe.height = 54;
  const pg = probe.getContext('2d', { willReadFrequently: true });
  let motion = false; let prev = null; let lastAlert = 0; let hits = 0; let sens = saved.sens || 5; let motPhoto = saved.motPhoto !== false; let warm = 0;
  let focusOn = false; let best = 0;
  const gray = (sx, sy, sw, sh) => {
    pg.drawImage(canvas, sx, sy, sw, sh, 0, 0, 96, 54);
    const d = pg.getImageData(0, 0, 96, 54).data, o = new Int16Array(96 * 54);
    for (let i = 0, j = 0; i < o.length; i++, j += 4) o[i] = (d[j] * 77 + d[j + 1] * 150 + d[j + 2] * 29) >> 8;
    return o;
  };
  function motionPanel() {
    const box = el('mot'); if (!box) return;
    box.hidden = !motion; el('motion').classList.toggle('on', motion);
    if (!motion) return;
    box.innerHTML = `<b>${L('Avviso di movimento', 'Motion alert')}</b><label class="inl">${L('Sensibilità', 'Sensitivity')} <input type="range" id="lt-ms" min="1" max="10" value="${sens}"></label>
      <label class="chk"><input type="checkbox" id="lt-mp" ${motPhoto ? 'checked' : ''}> ${L('Tieni una foto a ogni movimento', 'Keep a photo at every motion')}</label>
      <span class="meta" id="lt-mc">${L('In attesa: funziona finché questa finestra resta aperta.', 'Waiting: it works while this window is open.')}</span>`;
    el('ms').oninput = (e) => { sens = Number(e.target.value); keep({ sens }); };
    el('mp').onchange = (e) => { motPhoto = e.target.checked; keep({ motPhoto }); };
  }
  const timer = setInterval(() => {
    if (!v.w || closed) return;
    if (motion) {
      const g = gray(0, 0, v.w, v.h);
      if (prev && ++warm > 3) {
        // Si toglie la variazione di luce di tutta l'immagine (esposizione automatica).
        let mean = 0; for (let i = 0; i < g.length; i++) mean += g[i] - prev[i];
        mean /= g.length;
        let n = 0; for (let i = 0; i < g.length; i++) if (Math.abs(g[i] - prev[i] - mean) > 22) n++;
        const share = n / g.length;
        if (share > 0.06 / (sens * sens) + 0.0006 && Date.now() - lastAlert > 4000) {
          lastAlert = Date.now(); hits++;
          view.classList.add('moved'); setTimeout(() => view.classList.remove('moved'), 1200);
          const t = L(`Movimento alle ${new Date().toLocaleTimeString('it-IT')} (${hits})`, `Motion at ${new Date().toLocaleTimeString('en-GB')} (${hits})`);
          if (el('mc')) el('mc').textContent = t;
          if (motPhoto) takePhoto({ save: false, why: L('movimento', 'motion') }).catch(() => {});
          if (document.hidden && window.Notification && Notification.permission === 'granted') new Notification(name, { body: t, icon: '/icon.svg' });
        }
      }
      prev = g;
    }
    if (focusOn && document.getElementById('lt-fb')) {
      // Nitidezza al centro: differenze tra pixel vicini, a piena risoluzione.
      const g = gray(v.w / 2 - 96, v.h / 2 - 54, 192, 108);
      let s = 0; for (let y = 1; y < 53; y++) for (let x = 1; x < 95; x++) { const i = y * 96 + x; const l = 4 * g[i] - g[i - 1] - g[i + 1] - g[i - 96] - g[i + 96]; s += l * l; }
      s = Math.sqrt(s / (94 * 52)); best = Math.max(best * 0.999, s, 1);
      const p = Math.min(100, Math.round(s / best * 100));
      document.getElementById('lt-fb').style.setProperty('--v', p + '%');
      document.getElementById('lt-fb').dataset.good = p >= 95 ? '1' : '';
      document.getElementById('lt-ft').textContent = p + '%';
    }
  }, 400);
  function setFocus(on) {
    focusOn = on; best = 0; el('focus').classList.toggle('on', on);
    let b = view.querySelector('.focusbox');
    if (on && !b) { b = document.createElement('div'); b.className = 'focusbox'; b.innerHTML = `<i id="lt-fb"></i><span id="lt-ft"></span><small>${L('nitidezza al centro: cerca il massimo', 'sharpness at the centre: look for the maximum')}</small>`; view.appendChild(b); } else if (!on && b) b.remove();
  }

  // ---- finestrella in primo piano
  let pipVideo = null;
  async function pip() {
    try {
      if (document.pictureInPictureElement) { await document.exitPictureInPicture(); return; }
      if (!pipVideo) {
        pipVideo = document.createElement('video'); pipVideo.muted = true; pipVideo.playsInline = true;
        pipVideo.srcObject = canvas.captureStream();
        await new Promise((ok) => { pipVideo.onloadedmetadata = ok; setTimeout(ok, 3000); });
      }
      await pipVideo.play();
      await pipVideo.requestPictureInPicture();
      el('pip').classList.add('on');
      pipVideo.onleavepictureinpicture = () => { if (el('pip')) el('pip').classList.remove('on'); pipVideo.pause(); };
    } catch (e) { msg(L('Finestrella non disponibile: ', 'Small window not available: ') + e.message); }
  }

  // ---- pulsanti, rotellina, trascinamento, tastiera
  const on = {
    zoomin: () => { smooth(); zoomTo(v.zoom * 1.5); }, zoomout: () => { smooth(); zoomTo(v.zoom / 1.5); }, fit: () => { smooth(); zoomTo(1); },
    rotate: () => { v.rot = (v.rot + 90) % 360; v.x = 0; v.y = 0; keep({ rot: v.rot }); lay(); drawNotes(); },
    mirror: () => { v.mir = !v.mir; keep({ mir: v.mir }); lay(); drawNotes(); },
    freeze: () => freeze(!frozen),
    grid: () => { gridKind = GRIDS[(GRIDS.indexOf(gridKind) + 1) % GRIDS.length]; keep({ grid: gridKind }); drawGrid(); },
    compare: () => comparePanel(el('cmp').hidden),
    pen: () => notesPanel(el('notes').hidden),
    focus: () => setFocus(!focusOn),
    motion: () => { motion = !motion; prev = null; warm = 0; motionPanel(); if (motion && window.Notification && Notification.permission === 'default') Notification.requestPermission().catch(() => {}); },
    pip,
    photo: () => takePhoto().then((p) => p && msg(L('Foto salvata nella cartella Download', 'Photo saved in the Downloads folder'))).catch((e) => msg(e.message)),
  };
  on.vcam = () => toggleVc().catch((e) => msg(e.message));
  on.hold = () => { if (!vc.on) return; vc.hold = !vc.hold; pushLook(); drawVc(); msg(vc.hold ? L('Pausa: chi guarda resta sull\'ultima immagine', 'Paused: viewers stay on the last picture') : L('Di nuovo in onda', 'On air again')); };
  drawVc();
  for (const [id, fn] of Object.entries(on)) if (el(id)) el(id).onclick = fn;
  view.addEventListener('wheel', (e) => {
    e.preventDefault();
    const r = view.getBoundingClientRect();
    zoomTo(v.zoom * Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0016)), e.clientX - r.left - r.width / 2, e.clientY - r.top - r.height / 2);
  }, { passive: false });
  const ptr = new Map(); let pinch = 0;
  view.addEventListener('pointerdown', async (e) => {
    if (e.button > 0 || e.target.closest('button')) return;
    ptr.set(e.pointerId, [e.clientX, e.clientY]);
    if (tool && ptr.size === 1) {
      if (tool === 'testo') {
        const p = at(e); ptr.clear();
        // La domanda dopo aver alzato il dito: prima, il tocco le toglierebbe il cursore.
        await new Promise((ok) => addEventListener('pointerup', () => setTimeout(ok, 30), { once: true }));
        const s = await typed(L('Testo della nota', 'Note text'));
        if (s) { shapes.push({ t: 'testo', c: color, p: [p], s: s.slice(0, 120) }); drawNotes(); }
        return;
      }
      cur = { t: tool, c: color, p: [at(e)] };
    }
    view.setPointerCapture(e.pointerId);
  });
  view.addEventListener('pointermove', (e) => {
    const o = ptr.get(e.pointerId); if (!o) return;
    if (ptr.size === 2) {
      ptr.set(e.pointerId, [e.clientX, e.clientY]);
      const [a, b] = [...ptr.values()]; const d = Math.hypot(a[0] - b[0], a[1] - b[1]);
      if (pinch) zoomTo(v.zoom * d / pinch);
      pinch = d; cur = null; return;
    }
    if (cur) { if (cur.t === 'penna') cur.p.push(at(e)); else cur.p[1] = at(e); drawNotes(); return; }
    v.x += e.clientX - o[0]; v.y += e.clientY - o[1]; ptr.set(e.pointerId, [e.clientX, e.clientY]);
    if (v.zoom > 1) lay();
  });
  const up = (e) => { ptr.delete(e.pointerId); pinch = 0; if (cur) { if (cur.p.length > 1) shapes.push(cur); cur = null; drawNotes(); } };
  view.addEventListener('pointerup', up); view.addEventListener('pointercancel', up);
  const keys = { '+': 'zoomin', '=': 'zoomin', '-': 'zoomout', 0: 'fit', r: 'rotate', m: 'mirror', ' ': 'freeze', g: 'grid', c: 'compare', n: 'pen', a: 'focus', w: 'pip', p: 'photo', v: 'vcam', h: 'hold' };
  const onKey = (e) => {
    if (closed || e.ctrlKey || e.metaKey || e.altKey || /^(INPUT|SELECT|TEXTAREA)$/.test(e.target.tagName)) return;
    const k = e.key.toLowerCase();
    if (k === 'f') { e.preventDefault(); full(); return; }
    if (k === ' ' && e.target.tagName === 'BUTTON') return; // lo spazio preme il pulsante scelto
    if (keys[k]) { e.preventDefault(); on[keys[k]](); }
  };
  document.addEventListener('keydown', onKey);
  const ro = new ResizeObserver(() => lay()); ro.observe(view.parentElement);
  const mo = new MutationObserver(() => lay()); mo.observe(canvas, { attributes: true, attributeFilter: ['width', 'height'] });
  document.addEventListener('fullscreenchange', lay);
  drawGrid(); lay();
  return {
    photo: takePhoto,
    close() {
      closed = true; clearInterval(timer); ro.disconnect(); mo.disconnect();
      document.removeEventListener('keydown', onKey); document.removeEventListener('fullscreenchange', lay);
      if (document.pictureInPictureElement && document.pictureInPictureElement === pipVideo) document.exitPictureInPicture().catch(() => {});
      if (pipVideo && pipVideo.srcObject) pipVideo.srcObject.getTracks().forEach((t) => t.stop());
      photos.forEach((p) => URL.revokeObjectURL(p.url)); if (ref) ref.close();
    },
  };
}

// ------------------------------------------------------------ Regia: tutte le webcam

async function pageRegia(main, _arg, alive) {
  S.devices = await srv('/devices').then((r) => r.devices || r);
  if (!alive()) return;
  const cams = S.devices.filter((d) => d.online && isShared(d) && servicesOf(d).includes('video'));
  const cols = localStorage.getItem('lanusb-regia') || 'auto';
  main.innerHTML = `<div class="head"><div><h1>${L('Regia', 'Control room')}</h1><p class="sub">${L('Tutte le webcam del server insieme, in piccolo per non pesare. Clic su una per aprirla a piena qualità.', 'All the server webcams together, small to stay light. Click one to open it in full quality.')}</p></div>
    <div class="actions"><label class="meta">${L('Colonne', 'Columns')} <select id="regia-cols">${['auto', '1', '2', '3', '4'].map((c) => `<option value="${c}" ${c === cols ? 'selected' : ''}>${c === 'auto' ? L('automatiche', 'automatic') : c}</option>`).join('')}</select></label>
    <a class="btn" href="#/cabina">📸 ${L('Cabina foto', 'Photo booth')}</a><button class="btn" type="button" id="regia-full">⛶ ${L('Schermo intero', 'Full screen')}</button></div></div>
    ${cams.length ? `<div class="regia" id="regia">${cams.map((d, i) => `<button type="button" class="shot-tile" data-i="${i}" style="--i:${i}"><canvas></canvas><span class="tname"><i></i>${esc(d.name)}</span><span class="tinfo"></span></button>`).join('')}</div>` : `<div class="empty">${L('Nessuna webcam disponibile in questo momento.', 'No webcam available right now.')}</div>`}`;
  if (!cams.length) return;
  const box = $('#regia');
  const setCols = (c) => { box.style.gridTemplateColumns = c === 'auto' ? '' : `repeat(${c}, minmax(0, 1fr))`; };
  setCols(cols);
  $('#regia-cols').onchange = (e) => { localStorage.setItem('lanusb-regia', e.target.value); setCols(e.target.value); };
  $('#regia-full').onclick = () => box.requestFullscreen().catch(() => {});
  const q = `client=${enc(S.me.name)}`;
  let stops = [];
  const start = () => {
    stops = cams.map((d, i) => {
      const tile = box.children[i]; const base = `/api/p/s/devices/${enc(d.key)}`;
      let small = null;
      return videoPlayer(tile.querySelector('canvas'), {
        stream: (accept, sid) => `${base}/video?${q}&sid=${sid}${accept.length ? '&accept=' + accept.join(',') : ''}`,
        feedback: `${base}/video/feedback?${q}`,
      }, {
        reconnect: true,
        // Il gradino più piccolo che resta leggibile.
        quality: () => small,
        onLadder: (h) => { const ok = h.filter((x) => x >= 360); small = ok.length ? Math.min(...ok) : null; },
        onLive: () => tile.classList.add('live'),
        onInfo: (t) => { tile.querySelector('.tinfo').textContent = t.split(' · ').slice(0, 2).join(' · '); },
        onError: (m) => { tile.classList.remove('live'); tile.querySelector('.tinfo').textContent = m; },
      });
    });
  };
  const stop = () => { stops.forEach((f) => f()); stops = []; };
  start();
  S.viewer = { close: stop };
  box.querySelectorAll('.shot-tile').forEach((t) => {
    t.onclick = async () => {
      if (document.fullscreenElement) await document.exitFullscreen().catch(() => {});
      stop();
      await webcamDialog(cams[t.dataset.i]);
      if (alive()) { box.querySelectorAll('.shot-tile').forEach((x) => x.classList.remove('live')); start(); }
    };
  });
}
