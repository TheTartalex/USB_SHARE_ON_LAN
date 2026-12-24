// LanUSB · primo script della pagina, prima di disegnare qualunque cosa:
// decide se mostrare l'apertura animata: solo nella finestra principale, e solo
// se lanusb dice che il programma si apre da zero (data-first: primo avvio
// dopo l'accensione o dopo «Esci»), non quando si richiama la finestra.
'use strict';
(() => {
  const plain = /^#\/?(float|app|stampa)\b/.test(location.hash);
  let seen = false;
  try { seen = !!sessionStorage.getItem('lanusb-boot'); sessionStorage.setItem('lanusb-boot', '1'); } catch (_) { /* memoria del browser spenta */ }
  if (document.documentElement.dataset.first && !plain && !seen && !matchMedia('(prefers-reduced-motion: reduce)').matches) document.documentElement.classList.add('boot');
})();

// Quello che la finestra si ricorda (formati di stampa, logo, profili…): la
// porta cambia a ogni avvio e con lei la memoria del browser. La copia buona la
// tiene lanusb; qui si rimette a posto prima di tutto il resto e si tiene pari.
(() => {
  let ls; try { ls = window.localStorage; } catch (_) { return; }
  const get = new XMLHttpRequest();
  try { get.open('GET', '/api/memory', false); get.send(); } catch (_) { return; }
  if (get.status !== 200) return;
  const set = Storage.prototype.setItem, del = Storage.prototype.removeItem, all = JSON.parse(get.responseText);
  try {
    for (const k of Object.keys(ls)) if (!(k in all)) del.call(ls, k);
    for (const k of Object.keys(all)) if (ls.getItem(k) !== all[k]) set.call(ls, k, all[k]);
  } catch (_) { /* piena o spenta */ }
  let wait = {}, timer = 0, busy = false;
  const send = (last) => {
    clearTimeout(timer); timer = 0;
    if ((busy && !last) || !Object.keys(wait).length) return;
    const body = JSON.stringify(wait); wait = {}; busy = true;
    fetch('/api/memory', { method: 'PUT', body, headers: { 'content-type': 'application/json' }, credentials: 'same-origin', keepalive: last && body.length < 60000 }).catch(() => {}).finally(() => { busy = false; if (Object.keys(wait).length) send(); });
  };
  const later = (k, v) => { wait[k] = v; if (!timer) timer = setTimeout(send, 250); };
  Storage.prototype.setItem = function (k, v) { set.call(this, k, v); if (this === ls) later(String(k), String(v)); };
  Storage.prototype.removeItem = function (k) { del.call(this, k); if (this === ls) later(String(k), null); };
  addEventListener('pagehide', () => send(true));
})();
