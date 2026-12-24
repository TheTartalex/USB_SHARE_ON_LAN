// LanUSB · modellini 3D dei dispositivi. Senza una foto del produttore la
// scheda mostra un modello nostro (packaging/grafica/modelli.py): /m3/<nome>.webp
// da fermo e /m3/<nome>-giro.webp con il giro completo in una striscia. Girano
// al passaggio del mouse; nelle impostazioni si ruotano trascinando.
'use strict';

const M3 = (() => {
  const TURN = 30;                                        // fotogrammi del giro
  const NAMES = 'dnp surelab photo_printer lab_printer printer scanner webcam medical_camera still_camera storage disk license_key audio microphone keyboard mouse controller sim_rig vr printer3d laser cnc bluetooth network serial phone other'.split(' ');

  // Il modellino giusto: dal nome, poi dalla categoria, poi dal tipo.
  function which(d) {
    const n = (d.name || '').toLowerCase();
    if (String(d.key || '').startsWith('tel-')) return 'phone';
    if (NAMES.includes(d.special)) return d.special;
    const near = { midi: 'audio', radio: 'network', tablet: 'other', deck: 'keyboard', barcode: 'other', ups: 'other' }[d.special]; if (near) return near;
    if (d.kind === 'printer') return /\bds-?[68]20/.test(n) ? 'dnp' : /sure\s?lab|\b(sl-?)?d[78]00\b/.test(n) ? 'surelab' : /\b(dnp|ds-?\d{2,3}|qw-?410|rx-?1|cp-?d\d|citizen c[xyw]|hiti|selphy|sinfonia|mitsubishi)/.test(n) ? 'photo_printer' : /sl-?d\d|frontier|minilab/.test(n) ? 'lab_printer' : 'printer';
    if (d.kind === 'webcam') return /futudent|procam|intraoral|dental|endoscop|microscop/.test(n) ? 'medical_camera' : 'webcam';
    if (d.kind === 'storage') return /ultra|cruzer|stick|flash|datatraveler|pen|usb 3/.test(n) && !/ssd|hdd|portable/.test(n) ? 'storage' : 'disk';
    if (d.kind === 'audio') return /mic|yeti|mv7|mv88|nt-?usb|shure/.test(n) ? 'microphone' : 'audio';
    if (d.kind === 'input') return /mouse|trackball/.test(n) ? 'mouse' : 'keyboard';
    return NAMES.includes(d.kind) ? d.kind : 'other';
  }

  const html = (d, cls = '') => { const n = which(d); return `<span class="m3 ${cls}" data-m3="${n}"><img src="/m3/${n}.webp" alt="" draggable="false"></span>`; };

  // Striscia del giro: si scarica la prima volta che serve.
  const strips = {};
  const strip = (n) => (strips[n] = strips[n] || new Promise((ok, no) => { const i = new Image(); i.onload = () => ok(i); i.onerror = () => { delete strips[n]; no(); }; i.src = `/m3/${n}-giro.webp`; }));
  // Fotogramma k del giro, disegnato al posto dell'immagine ferma.
  function show(el, img, k) {
    let c = el.querySelector('canvas');
    if (!c) { c = document.createElement('canvas'); c.width = c.height = img.height; el.append(c); el.classList.add('live'); }
    const x = c.getContext('2d'), s = img.height;
    x.clearRect(0, 0, s, s);
    x.drawImage(img, (((Math.round(k) % TURN) + TURN) % TURN) * s, 0, s, s, 0, 0, s, s);
  }
  const still = (el) => { const c = el.querySelector('canvas'); if (c) c.remove(); el.classList.remove('live'); };

  // Un giro al passaggio sulla scheda.
  const turning = new WeakSet();
  async function spin(el, ms = 1400) {
    if (turning.has(el) || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    turning.add(el);
    const img = await strip(el.dataset.m3).catch(() => null);
    if (!img) { turning.delete(el); return; }
    const t0 = performance.now(), ease = (t) => (t < 0.5 ? 2 * t * t : 1 - (-2 * t + 2) ** 2 / 2);
    const step = (now) => {
      const t = Math.min(1, Math.max(0, (now - t0) / ms));
      if (t < 1 && el.isConnected) { show(el, img, ease(t) * TURN); requestAnimationFrame(step); } else { still(el); turning.delete(el); }
    };
    requestAnimationFrame(step);
  }
  // La pagina si ridisegna da sola: la stessa scheda sotto il mouse non rigira.
  let last = null;
  document.addEventListener('mouseover', (e) => {
    const c = e.target.closest && e.target.closest('[data-card]'), k = c ? c.dataset.card : null;
    if (k === last) return;
    last = k;
    const s = c && c.querySelector('.ico .m3');
    if (s) spin(s);
  });
  document.documentElement.addEventListener('mouseleave', () => { last = null; });
  // Grande, nelle impostazioni: si gira trascinando.
  document.addEventListener('pointerdown', async (e) => {
    const el = e.target.closest && e.target.closest('.m3.big');
    if (!el || turning.has(el)) return;
    e.preventDefault();
    let x = e.clientX, k = Number(el.dataset.at || 0), img = null;
    const move = (m) => { k += (m.clientX - x) / 7; x = m.clientX; el.dataset.at = k; if (img) show(el, img, k); };
    const end = () => { removeEventListener('pointermove', move); removeEventListener('pointerup', end); };
    addEventListener('pointermove', move); addEventListener('pointerup', end);
    img = await strip(el.dataset.m3).catch(() => null);
    if (img) show(el, img, k);
  });
  return { html, which, spin, names: NAMES };
})();
