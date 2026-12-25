// LanUSB: galleria di schede e dischi condivisi. Miniature leggere (prima
// quelle già dentro le foto, poi quelle nitide solo per ciò che si guarda),
// visore a tutta finestra, stampa delle foto scelte.
'use strict';

const RAW_EXT = ['cr2', 'nef', 'nrw', 'arw', 'sr2', 'dng', 'pef', 'srw', 'orf', 'rw2', 'raf', 'gpr', '3fr', 'iiq', 'rwl'];
const isRaw = (n) => RAW_EXT.includes(extOf(n));
const isPhoto = (n) => isRaw(n) || (previewKind(n) === 'image' && extOf(n) !== 'svg');
const thumbable = (n) => isRaw(n) || ['jpg', 'jpeg', 'jpe', 'png'].includes(extOf(n));

/** Cartella fatta soprattutto di foto: si apre già come galleria. */
const looksLikePhotos = (entries) => { const f = entries.filter((x) => !x.dir); const p = f.filter((x) => isPhoto(x.name)).length; return p >= 4 && p >= f.length * 0.6; };

/**
 * Disegna la galleria in `box`. `o`: { entries, sel, url(name, extra), thumb(entry, level), full(entry), open(dir), changed(), pick }.
 */
function gallery(box, o) {
  const files = o.entries.filter((f) => !f.dir), shots = files.filter((f) => isPhoto(f.name) || previewKind(f.name) === 'video');
  const cell = (f, i) => {
    const on = o.sel.has(f.name);
    if (f.dir) return `<div class="ph dir"><button type="button" class="ph-b" data-dir="${esc(f.name)}" title="${esc(f.name)}"><span class="ph-i">📁</span></button><div class="ph-n" title="${esc(f.name)}">${esc(f.name)}</div></div>`;
    const ext = extOf(f.name).toUpperCase();
    return `<div class="ph ${on ? 'on' : ''}" style="--i:${Math.min(i, 24)}"><button type="button" class="ph-b" data-f="${esc(f.name)}" title="${esc(f.name)} · ${size(f.size)}"><span class="ph-i">${isRaw(f.name) ? '📷' : fileIcon(f.name)}</span>${isPhoto(f.name) ? '<img alt="" decoding="async" hidden>' : ''}${isRaw(f.name) || !isPhoto(f.name) ? `<i class="ph-x">${esc(ext)}</i>` : ''}</button>
      <label class="ph-c" title="${L('Scegli (con Maiusc: tutte quelle in mezzo)', 'Select (with Shift: everything in between)')}"><input type="checkbox" data-sel="${esc(f.name)}" ${on ? 'checked' : ''} aria-label="${esc(f.name)}"></label><div class="ph-n" title="${esc(f.name)}">${esc(f.name)}</div></div>`;
  };
  box.innerHTML = `<div class="gal">${o.entries.map(cell).join('')}</div>`;
  const by = new Map(files.map((f) => [f.name, f]));

  // Miniature: solo di ciò che si vede. Prima il giro veloce, poi il nitido.
  const quick = [], sharp = []; let busy = 0, dead = false;
  const next = () => {
    if (dead || !box.isConnected) return;
    while (busy < 6) {
      const j = quick.shift() || (busy < 2 ? sharp.shift() : null);
      if (!j) return;
      if (!j.img.isConnected || (j.level && !j.img.dataset.seen)) continue;
      busy++;
      const im = new Image();
      const end = () => { busy--; next(); };
      im.onload = () => {
        if (j.img.isConnected) { j.img.src = im.src; j.img.hidden = false; j.img.classList.toggle('cam', !j.level && im.naturalWidth <= 200); }
        if (!j.level && im.naturalWidth <= 200) sharp.push({ ...j, level: 1 });
        end();
      };
      im.onerror = end;
      im.src = o.thumb(j.f, j.level);
    }
  };
  const io = new IntersectionObserver((list) => {
    for (const e of list) {
      const img = e.target.querySelector('img');
      if (!img) continue;
      if (e.isIntersecting) { img.dataset.seen = 1; if (!img.dataset.asked) { img.dataset.asked = 1; const f = by.get(e.target.dataset.f); if (thumbable(f.name)) quick.push({ img, f, level: 0 }); else { img.onload = () => { img.hidden = false; }; img.src = o.url(f.name, '&inline=true'); } } } else delete img.dataset.seen;
    }
    next();
  }, { rootMargin: '300px' });
  box.querySelectorAll('.ph-b[data-f]').forEach((b) => io.observe(b));

  // Scelta, anche a intervalli con Maiusc.
  let last = null;
  const checks = [...box.querySelectorAll('[data-sel]')];
  const mark = (c, on) => { c.checked = on; on ? o.sel.add(c.dataset.sel) : o.sel.delete(c.dataset.sel); c.closest('.ph').classList.toggle('on', on); };
  checks.forEach((c, i) => (c.onclick = (e) => {
    const on = c.checked;
    if (e.shiftKey && last !== null) for (let k = Math.min(i, last); k <= Math.max(i, last); k++) mark(checks[k], on); else mark(c, on);
    last = i; o.changed();
  }));
  const pick = (name) => { const c = checks.find((x) => x.dataset.sel === name); if (c) { mark(c, !c.checked); o.changed(); } };
  box.querySelectorAll('[data-dir]').forEach((b) => (b.onclick = () => o.open(b.dataset.dir)));
  box.querySelectorAll('.ph-b[data-f]').forEach((b) => (b.onclick = (e) => {
    const f = by.get(b.dataset.f);
    if (e.ctrlKey || e.metaKey) { pick(f.name); return; }
    if (shots.includes(f)) lightbox(shots, shots.indexOf(f), { ...o, pick }); else if (previewKind(f.name)) preview(f.name, o.url(f.name, '&inline=true'), o.url(f.name));
  }));
  return () => { dead = true; io.disconnect(); };
}

/** Visore: frecce per scorrere, spazio per scegliere, rotellina per ingrandire. */
function lightbox(list, at, o) {
  let i = at, zoom = 1, x = 0, y = 0;
  const src = (f) => (isRaw(f.name) ? o.thumb(f, 2) : o.url(f.name, '&inline=true'));
  return dialog(`<div class="lb" tabindex="-1"><div class="lb-top"><span class="lb-n"></span><span class="grow"></span><button type="button" class="btn" data-pick></button><a class="btn" data-dl>${L('Scarica', 'Download')}</a><button class="btn" value="" aria-label="${L('Chiudi', 'Close')}">✕</button></div>
    <div class="lb-v"><button type="button" class="lb-a" data-go="-1" aria-label="${L('Precedente', 'Previous')}">‹</button><div class="lb-m"></div><button type="button" class="lb-a" data-go="1" aria-label="${L('Successiva', 'Next')}">›</button></div></div>`, { cls: 'lbx', onOpen: () => {
    const root = $('#dlg .lb'), m = root.querySelector('.lb-m');
    const lay = () => { const im = m.querySelector('img.big, img.low'); m.querySelectorAll('img').forEach((k) => (k.style.transform = `translate(${x}px, ${y}px) scale(${zoom})`)); m.classList.toggle('z', zoom > 1); return im; };
    const show = () => {
      const f = list[i]; zoom = 1; x = y = 0;
      root.querySelector('.lb-n').innerHTML = `<b>${esc(f.name)}</b> <span class="meta">${num(i + 1)} ${L('di', 'of')} ${num(list.length)} · ${size(f.size)} · ${new Date(f.modified * 1000).toLocaleString(LOC)}</span>`;
      const p = root.querySelector('[data-pick]'), on = o.sel.has(f.name); p.textContent = on ? L('✓ Scelta', '✓ Selected') : L('Scegli', 'Select'); p.classList.toggle('p', on);
      const dl = root.querySelector('[data-dl]'); dl.href = o.url(f.name); dl.download = f.name;
      root.querySelector('[data-go="-1"]').disabled = i === 0; root.querySelector('[data-go="1"]').disabled = i === list.length - 1;
      if (previewKind(f.name) === 'video' && !isRaw(f.name)) { m.innerHTML = `<video src="${o.url(f.name, '&inline=true')}" controls autoplay></video>`; return; }
      // Subito la miniatura, poi la foto intera quando è arrivata.
      m.innerHTML = thumbable(f.name) ? `<img class="low" alt="" src="${o.thumb(f, 0)}">` : '';
      const big = new Image(); big.className = 'big'; big.alt = f.name; big.src = src(f);
      const mine = i;
      big.onload = () => { if (i === mine && m.isConnected) { m.append(big); const low = m.querySelector('.low'); if (low) low.remove(); lay(); } };
      big.onerror = () => { if (i === mine && m.isConnected && !m.querySelector('.low')) m.innerHTML = `<p class="meta">${L('Anteprima non disponibile per questo formato', 'No preview available for this format')}</p>`; };
      const n = list[i + 1]; if (n && isPhoto(n.name)) new Image().src = src(n);
    };
    const go = (d) => { const n = i + d; if (n >= 0 && n < list.length) { i = n; show(); } };
    const pick = () => { o.pick(list[i].name); const p = root.querySelector('[data-pick]'), on = o.sel.has(list[i].name); p.textContent = on ? L('✓ Scelta', '✓ Selected') : L('Scegli', 'Select'); p.classList.toggle('p', on); };
    root.querySelectorAll('[data-go]').forEach((b) => (b.onclick = () => go(+b.dataset.go)));
    root.querySelector('[data-pick]').onclick = pick;
    root.onkeydown = (e) => {
      if (e.target.tagName === 'VIDEO') return;
      if (e.key === 'ArrowLeft') go(-1); else if (e.key === 'ArrowRight') go(1); else if (e.key === ' ') pick(); else return;
      e.preventDefault();
    };
    m.addEventListener('wheel', (e) => { e.preventDefault(); const n = Math.max(1, Math.min(8, zoom * Math.exp(-e.deltaY * 0.002))), r = m.getBoundingClientRect(), cx = e.clientX - r.left - r.width / 2, cy = e.clientY - r.top - r.height / 2; x = cx - (cx - x) * n / zoom; y = cy - (cy - y) * n / zoom; zoom = n; if (n === 1) x = y = 0; lay(); }, { passive: false });
    m.ondblclick = () => { zoom = zoom > 1 ? 1 : 2.5; x = y = 0; lay(); };
    m.onpointerdown = (e) => { if (zoom === 1 || e.target.tagName === 'VIDEO') return; e.preventDefault(); m.setPointerCapture(e.pointerId); m.onpointermove = (k) => { x += k.movementX; y += k.movementY; lay(); }; };
    m.onpointerup = m.onpointercancel = () => { m.onpointermove = null; };
    show(); root.focus();
  } });
}

/** Foto scelte su un disco del server → stampante del server. */
async function printFromDisk(photos, o) {
  const list = (S.devices.length ? S.devices : (S.devices = await srv('/devices'))).filter((d) => servicesOf(d).includes('print'));
  if (!list.length) { toast(L('Nessuna stampante in AutoShare su questo server', 'No AutoShare printer on this server'), true); return; }
  let d = list[0];
  if (list.length > 1) {
    const k = await dialog(`<h3>${L('Con quale stampante?', 'With which printer?')}</h3><div class="pickp">${list.map((x, i) => `<button class="btn" value="${i + 1}">🖨️ <b>${esc(x.name)}</b><small>${esc(x.printer_queue || '')}</small></button>`).join('')}</div>`);
    if (!k) return;
    d = list[+k - 1];
  }
  const out = [], bar = o.bar;
  try {
    for (const [i, f] of photos.entries()) {
      bar(L(`Preparo ${i + 1} di ${photos.length}…`, `Preparing ${i + 1} of ${photos.length}…`));
      if (f.file) { out.push(f.file); continue; }
      const r = await fetch(isRaw(f.name) ? o.thumb(f, 2) : o.url(f.name), { credentials: 'same-origin' });
      if (!r.ok) throw new Error(`${f.name}: ${L('non leggibile', 'not readable')}`);
      out.push(new File([await r.blob()], (isRaw(f.name) ? f.name.replace(/\.\w+$/, '.jpg') : f.name).replace(/\//g, ' - '), { type: isRaw(f.name) ? 'image/jpeg' : mimeOf(f.name) }));
      if (f.copies) out[i].copies = f.copies;
    }
  } finally { bar(''); }
  await printStudio(d, out, { preset: o.preset });
}
