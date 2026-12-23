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
