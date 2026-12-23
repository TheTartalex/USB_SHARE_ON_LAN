// LanUSB · modellini 3D dei dispositivi. Senza una foto del produttore la
// scheda mostra un solido vero, disegnato qui: scatole e cilindri messi in
// prospettiva e ordinati per profondità, in SVG. Girano al passaggio del
// mouse; nelle impostazioni si ruotano trascinando.
'use strict';

// b(x, y, z, larghezza, altezza, profondità, colore): scatola con la base in y,
// centrata in x e z. c(x, y, z, raggio, lunghezza, asse, colore): cilindro.
// Asse x a destra, y in alto, z verso chi guarda. Misure attorno a 10.
const M3 = (() => {
  const b = (x, y, z, w, h, d, c) => ({ min: [x - w / 2, y, z - d / 2], max: [x + w / 2, y + h, z + d / 2], c });
  const c = (x, y, z, r, len, axis, col, n = 18) => {
    const a = 'xyz'.indexOf(axis), o = { c: col, r, a, n };
    o.min = [x - r, y - r, z - r]; o.max = [x + r, y + r, z + r];
    o.min[a] = [x, y, z][a]; o.max[a] = o.min[a] + len;
    return o;
  };
  const K = { dark: '#3b4046', mid: '#6b727a', lite: '#d9dde2', white: '#f1f3f5', blue: '#1f7ad1', glass: '#16324a', green: '#2fb36a', red: '#e0483e', paper: '#ffffff', gold: '#c9a24a', silver: '#b8bec6', orange: '#f08c2e' };
  const MODELS = {
    // Sublimazione da banco (DNP DS e simili): cubo scuro, foto che esce.
    photo_printer: [b(0, 0, 0, 9, 9, 9, K.dark), b(0, 9, 0, 9, .5, 9, K.mid), b(0, 2.2, 4.7, 6.4, 1, .4, '#1d2023'), b(0, 2.3, 6.3, 5.4, .25, 3, K.paper), b(0, 2.56, 6.3, 4.4, .1, 2.2, '#7db7e8'), b(2.7, 7, 4.65, 2, .7, .3, K.green)],
    // Minilab a getto (Epson D): largo e basso, vassoio davanti.
    lab_printer: [b(0, 0, 0, 14, 8, 8, K.white), b(0, 8, -.6, 14, .6, 6.8, K.lite), b(-1.4, 1, 4.2, 8.6, 2.6, .5, K.dark), b(-1.4, 1, 6.2, 7.4, .3, 3.6, K.mid), b(-1.4, 1.3, 6.2, 5.6, .2, 2.8, K.paper), b(4.9, 5.2, 4.15, 2.8, 1.6, .3, K.glass), b(4.9, 1, 4.1, 2.6, 3, .2, K.lite)],
    printer: [b(0, 0, 0, 11, 5.6, 8, K.white), b(0, 5.6, -1, 11, .8, 6, K.dark), b(0, 6.4, -3.4, 7, 4.6, .4, K.paper), b(0, 1.2, 4.2, 7.6, 1, .4, K.dark), b(0, 1.2, 6, 6.4, .25, 3.2, K.paper), b(4.2, 5.6, 3, 2, .5, 1.4, K.blue)],
    // Piano grande con coperchio alto (V700 e simili).
    scanner: [b(0, 0, 0, 11, 3, 14, K.mid), b(0, 3, 0, 10.4, .3, 13.4, K.glass), b(0, 3.3, -.3, 11, 2.2, 13.4, K.dark), b(0, 5.5, -.3, 7, .3, 10, '#4b5158'), b(-3.6, 1, 7.1, 1.2, .7, .2, K.green), b(-1.8, 1, 7.1, 1.2, .7, .2, K.lite)],
    webcam: [b(0, 0, 0, 5.6, .7, 4.4, K.dark), b(0, .7, 0, 1.2, 2.6, 1.2, K.mid), b(0, 3.3, 0, 11, 4, 3.2, K.dark), c(0, 5.3, 1.6, 1.7, .9, 'z', K.mid), c(0, 5.3, 2.5, 1.1, .3, 'z', '#1c5f96'), b(3.6, 5, 1.7, .8, .6, .2, K.green), b(-3.6, 5, 1.7, .8, .6, .2, '#1d2023')],
    // Telecamera a manipolo (Futudent e simili).
    medical_camera: [c(0, 4.6, -5, 1.9, 9, 'z', K.white), c(0, 4.6, 4, 2.5, 1.8, 'z', K.silver), c(0, 4.6, 5.8, 1.7, .5, 'z', '#1c5f96'), b(0, 0, -1.6, 1, 2.7, 1.4, K.mid), b(0, -.6, -1.6, 6, .6, 5, K.dark), b(0, 6.4, -1, 1.2, .5, 2, K.blue)],
    still_camera: [b(0, 0, 0, 11, 7, 4, K.dark), b(0, 7, 0, 3.8, 1.8, 3.4, K.dark), c(0, 3.5, 2, 2.8, 3.4, 'z', K.mid), c(0, 3.5, 5.4, 2.3, .3, 'z', '#1c5f96'), b(4, 7, .2, 1.6, .5, 1.6, K.silver), b(-4.2, 1, 2.2, 1.8, 5.2, .7, '#26292d')],
    storage: [b(0, 0, 1.6, 4.4, 1.7, 9, K.blue), b(0, .25, -4.7, 3.2, 1.2, 3.6, K.silver), b(-.75, 1.46, -5.2, .7, .1, .9, K.dark), b(.75, 1.46, -5.2, .7, .1, .9, K.dark), b(0, 1.7, 3.6, 2.6, .12, 3, '#66aef0')],
    disk: [b(0, 0, 0, 8, 1.7, 12, K.dark), b(0, 1.7, 0, 7.2, .2, 11.2, K.mid), b(2.6, .6, 6.05, .9, .45, .15, K.blue)],
    license_key: [b(0, 0, 1.4, 3.8, 1.6, 6.4, '#7b3fb5'), b(0, .25, -3.4, 3, 1.1, 3.2, K.silver), b(0, 1.6, 2.4, 1.8, .15, 1.8, K.gold), c(0, .4, 5.2, .9, .8, 'y', K.gold)],
    audio: [b(0, 0, 0, 12, 4.2, 7, K.red), b(0, .4, 3.6, 11.2, 3.4, .25, '#26292d'), c(-3.8, 2.1, 3.72, .95, .5, 'z', K.silver), c(-1.2, 2.1, 3.72, .95, .5, 'z', K.silver), c(1.5, 2.1, 3.72, .7, .7, 'z', K.lite), c(4, 2.1, 3.72, 1.1, .8, 'z', K.lite)],
    microphone: [c(0, 0, 0, 3.4, .7, 'y', K.dark), c(0, .7, 0, .5, 4, 'y', K.silver), c(0, 4.7, 0, 1.5, 2.2, 'y', K.dark), c(0, 6.9, 0, 1.8, 3.8, 'y', K.silver)],
    keyboard: [b(0, 0, 0, 16, .9, 6, K.dark), ...[-1.7, 0, 1.7].flatMap((z, r) => Array.from({ length: r === 2 ? 3 : 7 }, (_, i) => (r === 2 ? b([-6, 0, 6][i], .9, z, [2.4, 8, 2.4][i], .5, 1.2, K.lite) : b(-6.3 + i * 2.1, .9, z, 1.6, .5, 1.2, K.lite))))],
    mouse: [b(0, 0, .6, 5, 1.7, 8, K.lite), b(0, 1.7, 1.2, 4.2, .8, 6, K.white), b(0, 1.7, -2.8, .7, .9, 1.4, K.dark), b(0, .5, -5.6, .4, .4, 4, K.mid)],
    controller: [b(0, 1.2, 0, 8, 2.2, 5.4, K.dark), b(-5, 0, 1.3, 2.8, 2.9, 6.6, '#2b2f33'), b(5, 0, 1.3, 2.8, 2.9, 6.6, '#2b2f33'), c(-2, 3.4, 1.2, 1, .8, 'y', K.mid), c(2, 3.4, 1.2, 1, .8, 'y', K.mid), c(-5, 2.9, -.6, .8, .4, 'y', K.blue), c(5, 2.9, -.6, .8, .4, 'y', K.red)],
    sim_rig: [b(0, 0, -2.6, 9, 4.6, 5, K.dark), c(0, 4.8, .1, .9, 1.6, 'z', K.mid), c(0, 4.8, 1.7, 5.2, 1, 'z', '#2b2f33', 26), c(0, 4.8, 2.7, 3.7, .12, 'z', '#8b939b', 26), b(0, 4.1, 2.95, 7.2, 1.4, .3, K.dark), c(0, 4.8, 3.1, 1.3, .3, 'z', K.red)],
    vr: [b(0, 2, 0, 10, 5.4, 4.6, K.white), b(0, 2.6, 2.4, 9, 4.2, .3, K.dark), b(0, 4, -4.6, 9.4, 1.4, 4.6, K.mid), b(-3, 4.4, 2.6, 1, 1, .15, K.blue), b(3, 4.4, 2.6, 1, 1, .15, K.blue)],
    printer3d: [b(0, 0, 0, 11, 1.6, 10, K.dark), b(-4.8, 1.6, -1, 1, 10, 1, K.silver), b(4.8, 1.6, -1, 1, 10, 1, K.silver), b(0, 11.6, -1, 11, 1, 1.4, K.dark), b(0, 1.6, 1, 7.4, .5, 7, K.mid), c(0, 2.1, 1, 1.9, 2.2, 'y', K.orange), b(0, 6.6, -1, 8.6, .8, .9, K.silver), b(0, 5.6, .2, 2, 2.4, 1.4, '#26292d')],
    laser: [b(0, 0, 0, 13, 4, 9, K.red), b(0, 4, 0, 11.8, .4, 7.8, K.glass), b(-2, 4.4, 0, .8, .5, 7.8, K.silver), b(-2, 4.9, .6, 1.6, 1, 1.6, K.dark), b(5, 1.6, 4.6, 1.6, .9, .2, K.green)],
    cnc: [b(0, 0, 0, 13, 1.4, 10, K.silver), b(-5.6, 1.4, 0, 1, 6.4, 2.2, K.dark), b(5.6, 1.4, 0, 1, 6.4, 2.2, K.dark), b(0, 6.6, 0, 10.2, 1.6, 1.4, K.mid), b(.8, 4.4, 1.6, 2, 4.4, 1.8, K.dark), c(.8, 3, 1.6, .4, 1.4, 'y', K.gold), b(0, 1.4, 2.2, 6, .7, 3.4, '#c79a62')],
    bluetooth: [b(0, 0, .8, 3.6, 1.4, 3.4, K.blue), b(0, .2, -2.4, 2.8, 1, 3, K.silver), b(0, 1.4, .9, 1.4, .12, 1.4, K.white)],
    network: [b(0, 0, 0, 5.4, 1.4, 8, K.dark), b(0, .2, -5.4, 3, 1, 2.8, K.silver), c(-1.6, 1.4, 2.6, .5, 7.6, 'y', K.mid), c(1.6, 1.4, 2.6, .5, 7.6, 'y', K.mid), b(0, 1.4, -1.6, .7, .15, .7, K.green)],
    serial: [b(0, 0, 0, 8, 1, 6, '#1d7f5c'), b(-2.8, 1, 0, 2.4, 1.3, 2, K.silver), b(1, 1, 0, 2.2, .6, 2.2, K.dark), b(3.2, 1, 1.4, .8, .5, .8, K.red), b(3.2, 1, -1.2, .8, .5, .8, K.gold)],
    phone: [b(0, 0, 0, 6, 11.6, .8, K.dark), b(0, .6, .45, 5.4, 10.4, .1, K.blue), c(1.4, 10, -.7, .6, .3, 'z', K.mid)],
    other: [b(0, 0, 0, 8, 3.4, 8, K.lite), b(0, 3.4, 0, 6.4, .3, 6.4, K.white), b(0, .9, 4.1, 3.4, 1.4, .2, K.dark), b(2.8, 2.4, 4.1, .7, .5, .2, K.green)],
  };

  // Il modellino giusto: dal nome, poi dalla categoria, poi dal tipo.
  function which(d) {
    const n = (d.name || '').toLowerCase();
    if (String(d.key || '').startsWith('tel-')) return 'phone';
    if (MODELS[d.special]) return d.special;
    if (d.kind === 'printer') return /\b(dnp|ds-?\d{2,3}|qw-?410|rx-?1|cp-?d\d|citizen c[xyw]|hiti|selphy|sinfonia|mitsubishi)/.test(n) ? 'photo_printer' : /sure\s?lab|sl-?d\d|frontier|minilab/.test(n) ? 'lab_printer' : 'printer';
    if (d.kind === 'webcam') return /futudent|procam|intraoral|dental|endoscop|microscop/.test(n) ? 'medical_camera' : 'webcam';
    if (d.kind === 'storage') return /ultra|cruzer|stick|flash|datatraveler|pen|usb 3/.test(n) && !/ssd|hdd|portable/.test(n) ? 'storage' : 'disk';
    if (d.kind === 'audio') return /mic|yeti|mv7|mv88|nt-?usb|shure/.test(n) ? 'microphone' : 'audio';
    if (d.kind === 'input') return /mouse|trackball/.test(n) ? 'mouse' : 'keyboard';
    return MODELS[d.kind] ? d.kind : 'other';
  }

  const LIGHT = (() => { const v = [-0.45, 0.8, 0.55], l = Math.hypot(...v); return v.map((x) => x / l); })();
  function shade(hex, k) {
    const v = [1, 3, 5].map((i) => parseInt((hex.length === 4 ? '#' + [...hex.slice(1)].map((x) => x + x).join('') : hex).slice(i, i + 2), 16));
    return `rgb(${v.map((x) => Math.round(k > 1 ? x + (255 - x) * (k - 1) : x * k)).join()})`;
  }
  // Facce di un solido con la normale.
  function faces(o) {
    const [x0, y0, z0] = o.min, [x1, y1, z1] = o.max;
    if (o.r) {
      const [u, v] = [[1, 2], [2, 0], [0, 1]][o.a], mid = [(x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2];
      const ring = (end) => Array.from({ length: o.n }, (_, i) => { const t = (i / o.n) * 2 * Math.PI, p = [...mid]; p[o.a] = end; p[u] += Math.cos(t) * o.r; p[v] += Math.sin(t) * o.r; return p; });
      const A = ring(o.min[o.a]), B = ring(o.max[o.a]), ax = [0, 0, 0]; ax[o.a] = 1;
      const out = [{ p: A, n: ax.map((q) => -q) }, { p: B, n: ax }];
      for (let i = 0; i < o.n; i++) { const j = (i + 1) % o.n, t = ((i + 0.5) / o.n) * 2 * Math.PI, n = [0, 0, 0]; n[u] = Math.cos(t); n[v] = Math.sin(t); out.push({ p: [A[i], A[j], B[j], B[i]], n, soft: true }); }
      return out;
    }
    return [
      { n: [0, 1, 0], p: [[x0, y1, z0], [x1, y1, z0], [x1, y1, z1], [x0, y1, z1]] }, { n: [0, -1, 0], p: [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]] },
      { n: [0, 0, 1], p: [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]] }, { n: [0, 0, -1], p: [[x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0]] },
      { n: [1, 0, 0], p: [[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]] }, { n: [-1, 0, 0], p: [[x0, y0, z0], [x0, y1, z0], [x0, y1, z1], [x0, y0, z1]] },
    ];
  }
  // Chi sta dietro si disegna prima: due solidi separati lungo un asse si
  // ordinano guardando da che parte sta l'osservatore.
  function order(list, eye) {
    const behind = (A, B) => { for (let a = 0; a < 3; a++) { if (A.max[a] <= B.min[a] + 1e-6) { if (eye[a] > 0) return true; } else if (B.max[a] <= A.min[a] + 1e-6 && eye[a] < 0) return true; } return false; };
    const left = [...list], out = [];
    while (left.length) {
      let i = left.findIndex((x) => !left.some((y) => y !== x && behind(y, x) && !behind(x, y)));
      if (i < 0) i = 0;
      out.push(...left.splice(i, 1));
    }
    return out;
  }
  const YAW = -0.62, PITCH = 0.42;
  const SIZE = {};
  function draw(name, yaw = YAW, pitch = PITCH) {
    const m = MODELS[name] || MODELS.other;
    const cy = Math.cos(yaw), sy = Math.sin(yaw), cp = Math.cos(pitch), sp = Math.sin(pitch);
    const eye = [-sy * cp, sp, cy * cp];
    // Misura fissa per ogni modello: girando non cambia grandezza.
    if (!SIZE[name]) {
      const lo = [0, 1, 2].map((a) => Math.min(...m.map((o) => o.min[a]))), hi = [0, 1, 2].map((a) => Math.max(...m.map((o) => o.max[a])));
      SIZE[name] = { mid: lo.map((v, a) => (v + hi[a]) / 2), k: 43 / (Math.hypot(...lo.map((v, a) => hi[a] - v)) / 2) };
    }
    const { mid, k } = SIZE[name];
    const at = ([x, y, z]) => { x -= mid[0]; y -= mid[1]; z -= mid[2]; const X = x * cy + z * sy, Z = -x * sy + z * cy; return `${(50 + X * k).toFixed(1)},${(50 - (y * cp - Z * sp) * k).toFixed(1)}`; };
    let s = '';
    for (const o of order(m, eye)) {
      for (const f of faces(o)) {
        if (f.n[0] * eye[0] + f.n[1] * eye[1] + f.n[2] * eye[2] <= 0.001) continue;
        const col = shade(o.c, 0.62 + 0.52 * Math.max(0, f.n[0] * LIGHT[0] + f.n[1] * LIGHT[1] + f.n[2] * LIGHT[2]));
        s += `<polygon points="${f.p.map(at).join(' ')}" fill="${col}" stroke="${f.soft ? col : shade(o.c, 0.5)}" stroke-width="${f.soft ? 0.5 : 0.7}"/>`;
      }
    }
    // Ombra a terra, sotto la base.
    const [gx, gy] = at([mid[0], Math.min(...m.map((o) => o.min[1])), mid[2]]).split(','), r = Math.max(...[0, 2].map((a) => mid[a] - Math.min(...m.map((o) => o.min[a])))) * 1.25 * k;
    return `<ellipse cx="${gx}" cy="${(+gy + 2).toFixed(1)}" rx="${r.toFixed(1)}" ry="${(r * Math.abs(sp)).toFixed(1)}" fill="#000" opacity=".12" stroke="none"/>${s}`;
  }
  const html = (d, cls = '') => { const n = which(d); return `<svg class="m3 ${cls}" viewBox="0 0 100 100" data-m3="${n}" aria-hidden="true">${draw(n)}</svg>`; };

  // Un giro al passaggio sulla scheda.
  const turning = new WeakSet();
  function spin(svg, ms = 1300) {
    if (turning.has(svg) || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    turning.add(svg);
    const t0 = performance.now(), ease = (t) => (t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2);
    const step = (now) => {
      const t = Math.min(1, (now - t0) / ms);
      svg.innerHTML = draw(svg.dataset.m3, YAW + ease(t) * 2 * Math.PI);
      if (t < 1 && svg.isConnected) requestAnimationFrame(step); else turning.delete(svg);
    };
    requestAnimationFrame(step);
  }
  document.addEventListener('mouseover', (e) => {
    const c = e.target.closest && e.target.closest('.card');
    if (!c || (e.relatedTarget && c.contains(e.relatedTarget))) return;
    const s = c.querySelector('.ico .m3');
    if (s) spin(s);
  });
  // Grande, nelle impostazioni: si gira trascinando.
  document.addEventListener('pointerdown', (e) => {
    const s = e.target.closest && e.target.closest('.m3.big');
    if (!s) return;
    e.preventDefault();
    let [yaw, pitch] = (s.dataset.at || `${YAW} ${PITCH}`).split(' ').map(Number), x = e.clientX, y = e.clientY;
    const move = (m) => { yaw += (m.clientX - x) * 0.012; pitch = Math.max(-0.2, Math.min(1.3, pitch + (m.clientY - y) * 0.01)); x = m.clientX; y = m.clientY; s.dataset.at = `${yaw} ${pitch}`; s.innerHTML = draw(s.dataset.m3, yaw, pitch); };
    const end = () => { removeEventListener('pointermove', move); removeEventListener('pointerup', end); };
    addEventListener('pointermove', move); addEventListener('pointerup', end);
  });
  return { html, draw, which, spin, names: Object.keys(MODELS) };
})();
