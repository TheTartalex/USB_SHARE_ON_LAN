'use strict';
const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => [...r.querySelectorAll(s)];
const calm = matchMedia('(prefers-reduced-motion: reduce)');
document.documentElement.classList.add('js');

// Il pulsante grande segue il sistema di chi guarda.
const get = $('#get'), names = JSON.parse(get.dataset.labels);
function mine(os, file) {
  get.textContent = names[os];
  if (file) get.dataset.file = file; else delete get.dataset.file;
  const row = { win: 'win', arm: 'win', linux: 'deb', mac: 'mac' }[os];
  for (const d of $$('.dl > div')) d.classList.toggle('mine', d.dataset.os === row);
}
const ua = navigator.userAgent, touchMac = /Mac/.test(ua) && navigator.maxTouchPoints > 1;
if (/Android|iPhone|iPad/.test(ua) || touchMac) {
  mine('phone');
  get.href = '#scarica';
  get.addEventListener('click', async (e) => {
    e.preventDefault();
    const url = $('link[rel=canonical]').href;
    try {
      if (navigator.share) await navigator.share({ title: 'LanUSB', text: get.dataset.share, url });
      else { await navigator.clipboard.writeText(url); get.textContent = get.dataset.shared; }
    } catch (x) {
      if (x.name !== 'AbortError') location.hash = '#scarica';
    }
  });
} else if (/Mac/.test(ua)) mine('mac', '-macos.pkg');
else if (/Linux|X11/.test(ua)) { mine('linux'); get.href = '#scarica'; }
else {
  mine('win', '-x64.exe');
  navigator.userAgentData?.getHighEntropyValues(['architecture']).then((v) => { if (v.architecture === 'arm') { mine('arm', '-arm64.exe'); links(); } }).catch(() => {});
}

// Collegamenti diretti ai file dell'ultima versione. Senza risposta da
// GitHub restano quelli alla pagina della release, che funzionano sempre.
let rel = null;
function links() {
  if (!rel) return;
  for (const a of $$('a[data-file]')) {
    const f = rel.assets.find((x) => x.name.endsWith(a.dataset.file) && !x.name.includes('offline'));
    if (f && f.browser_download_url.startsWith('https://github.com/')) a.href = f.browser_download_url;
  }
}
fetch('https://api.github.com/repos/TheTartalex/USB_SHARE_ON_LAN/releases/latest')
  .then((r) => (r.ok ? r.json() : Promise.reject(r.status)))
  .then((r) => {
    rel = r; links();
    const v = r.tag_name.replace(/^v/, ''), n = v.split('.').map(Number), out = n[0] > 0 || n[1] > 4 || (n[1] === 4 && n[2] > 2);
    $('.ver').textContent = $('.ver').dataset.text.replace('%', v);
    document.documentElement.classList.toggle('out', out);       // uscita la versione dopo la 0.4.2: via i segni «Presto»
  })
  .catch(() => {});

// La scena: un dispositivo alla volta, da solo finché nessuno sceglie.
{
  const box = $('.scene'), picks = $$('.pick button'), say = $('#say');
  let at = 0, timer = 0, seen = true, chosen = false;
  const show = (k) => {
    at = picks.findIndex((b) => b.dataset.d === k);
    box.classList.add('live');
    for (const b of picks) b.setAttribute('aria-pressed', b.dataset.d === k);
    for (const g of $$('.s', box)) g.classList.toggle('is', g.dataset.s === k);
    for (const g of $$('.dv', box)) g.classList.toggle('is', g.dataset.d === k);
    for (const p of $$('.pu', box)) p.classList.toggle('go', !calm.matches && (p.dataset.d === k || p.dataset.d === '*'));
    say.textContent = picks[at].dataset.say;
  };
  const next = () => { clearTimeout(timer); if (!chosen && seen && !calm.matches && !document.hidden) timer = setTimeout(() => { show(picks[(at + 1) % picks.length].dataset.d); next(); }, 5200); };
  const choose = (k) => { chosen = true; clearTimeout(timer); say.setAttribute('aria-live', 'polite'); show(k); };
  for (const b of picks) b.addEventListener('click', () => choose(b.dataset.d));
  for (const g of $$('.dv', box)) g.addEventListener('click', () => choose(g.dataset.d));
  new IntersectionObserver(([e]) => { seen = e.isIntersecting; next(); }).observe(box);
  document.addEventListener('visibilitychange', next);
  show('print');
}
const sleeper = new IntersectionObserver((es) => es.forEach((e) => e.target.classList.toggle('still', !e.isIntersecting)));
$$('.scene, .way').forEach((x) => sleeper.observe(x));

// Modellini: la striscia col giro si scarica solo quando serve.
{
  const base = $('link[rel=icon]').href.replace(/[^/]+$/, 'm3/'), TURN = 30;
  for (const el of $$('.m3')) {
    const img = $('img', el);
    let strip = null, ctx = null, k = 0, raf = 0, drag = null, over = false, t0 = 0;
    const load = () => (strip = strip || new Promise((ok, no) => { const i = new Image(); i.onload = () => ok(i); i.onerror = () => { strip = null; no(); }; i.src = `${base}${el.dataset.m}-giro.webp`; }));
    const draw = (i) => {
      if (!ctx) { const c = document.createElement('canvas'); c.width = c.height = i.height; el.append(c); ctx = c.getContext('2d'); el.classList.add('live'); }
      const h = i.height, f = ((Math.round(k) % TURN) + TURN) % TURN;
      ctx.clearRect(0, 0, h, h); ctx.drawImage(i, f * h, 0, h, h, 0, 0, h, h);
    };
    const spin = (i) => {
      cancelAnimationFrame(raf); t0 = 0;
      raf = requestAnimationFrame(function step(t) {
        if (drag) return;
        const dt = t0 ? Math.min(t - t0, 60) : 0; t0 = t;
        k += dt * 0.014;
        const f = ((k % TURN) + TURN) % TURN;
        if (!over && (f < 0.6 || f > TURN - 0.6)) { k = 0; draw(i); return; }      // finisce il giro e si ferma davanti
        draw(i); raf = requestAnimationFrame(step);
      });
    };
    const start = () => load().then(spin).catch(() => {});
    el.addEventListener('pointerenter', (e) => { if (e.pointerType === 'mouse' && !calm.matches) { over = true; start(); } });
    el.addEventListener('pointerleave', () => { over = false; });
    el.addEventListener('pointerdown', (e) => { drag = { x: e.clientX, k, moved: false }; el.setPointerCapture(e.pointerId); load().catch(() => {}); });
    el.addEventListener('pointermove', (e) => { if (!drag) return; const d = e.clientX - drag.x; if (Math.abs(d) > 3) drag.moved = true; const g = drag; load().then((i) => { if (drag === g) { k = g.k - d / 6; draw(i); } }).catch(() => {}); });
    const end = (e) => { if (!drag) return; const tap = !drag.moved && e.type === 'pointerup'; drag = null; if (calm.matches) return; if (tap) k += 1; start(); };
    el.addEventListener('pointerup', end); el.addEventListener('pointercancel', end);
    el.addEventListener('dragstart', (e) => e.preventDefault());
    img.draggable = false;
  }
}

// Schede delle funzioni.
{
  const tabs = $$('.tabs button'), pans = $$('.panel');
  let cur = -1;
  const pick = (i, focus) => {
    if (i === cur) return;
    pans.forEach((p, n) => { p.style.setProperty('--d', n < i ? '-24px' : '24px'); p.classList.toggle('is', n === i); });
    tabs.forEach((b, n) => { b.setAttribute('aria-selected', n === i); b.tabIndex = n === i ? 0 : -1; });
    const b = tabs[i], row = b.parentElement;
    if (cur >= 0) row.scrollTo({ left: b.offsetLeft - (row.clientWidth - b.offsetWidth) / 2, behavior: calm.matches ? 'auto' : 'smooth' });
    if (focus) b.focus({ preventScroll: true });
    for (const n of [i, i + 1]) $('img', pans[n % pans.length]).loading = cur < 0 ? 'lazy' : 'eager';
    cur = i;
  };
  tabs.forEach((b, i) => {
    b.addEventListener('click', () => pick(i));
    b.addEventListener('keydown', (e) => { const d = { ArrowRight: 1, ArrowLeft: -1 }[e.key]; if (d) { e.preventDefault(); pick((i + d + tabs.length) % tabs.length, true); } });
  });
  pick(0);
  let x0 = null;
  const area = $('.panels');
  area.addEventListener('touchstart', (e) => { x0 = e.touches.length === 1 ? [e.touches[0].clientX, e.touches[0].clientY] : null; }, { passive: true });
  area.addEventListener('touchend', (e) => { if (!x0) return; const dx = e.changedTouches[0].clientX - x0[0], dy = e.changedTouches[0].clientY - x0[1]; x0 = null; if (Math.abs(dx) > 50 && Math.abs(dx) > 2 * Math.abs(dy)) pick(Math.min(tabs.length - 1, Math.max(0, cur - Math.sign(dx)))); }, { passive: true });
}

// Menu del telefono e voce della parte che si sta leggendo.
{
  const m = $('.menu');
  m.addEventListener('click', (e) => { if (e.target.closest('a')) m.open = false; });
  document.addEventListener('click', (e) => { if (!m.contains(e.target)) m.open = false; });
  document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && m.open) { m.open = false; $('summary', m).focus(); } });
  const look = new IntersectionObserver((es) => es.forEach((e) => { const a = $(`header nav a[href="#${e.target.id}"]`); if (a) a.classList.toggle('at', e.isIntersecting); }), { rootMargin: '-45% 0px -50%' });
  $$('main section[id]').forEach((s) => look.observe(s));
}

const b = $('.cmd button');
b.addEventListener('click', async () => {
  const code = $('.cmd code');
  try {
    await navigator.clipboard.writeText(code.textContent);
    b.textContent = b.dataset.done;
    setTimeout(() => { b.textContent = b.dataset.copy; }, 2000);
  } catch (_) {
    getSelection().selectAllChildren(code);
  }
});

// «Il tuo dispositivo funziona?»: tutte le parole scritte, senza badare ad accenti e trattini.
{
  const box = $('#find'), q = $('#q'), all = $('.all', box), none = $('.none', box), flat = (t) => t.toLowerCase().normalize('NFD').replace(/[^a-z0-9 ]/g, '');
  const rows = [...box.querySelectorAll('li')].map((li) => [li, flat(li.textContent + ' ' + li.dataset.k)]);
  let open = false;
  const run = () => {
    const words = flat(q.value).split(' ').filter(Boolean); let n = 0;
    for (const [li, t] of rows) { const v = words.every((w) => t.includes(w)) && (words.length || open || n < 6); li.hidden = !v; if (v) n++; }
    none.hidden = n > 0; all.hidden = open || words.length > 0;
  };
  q.oninput = run; all.onclick = () => { open = true; run(); }; run();
}
