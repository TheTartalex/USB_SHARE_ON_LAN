// LanUSB · primo script della pagina, prima di disegnare qualunque cosa:
// decide se mostrare l'apertura animata (solo nella finestra principale e una
// volta sola, non nelle finestre dei programmi remoti e della stampa).
'use strict';
(() => {
  const plain = /^#\/?(float|app|stampa)\b/.test(location.hash);
  let seen = false;
  try { seen = !!sessionStorage.getItem('lanusb-boot'); sessionStorage.setItem('lanusb-boot', '1'); } catch (_) { /* memoria del browser spenta */ }
  if (!plain && !seen && !matchMedia('(prefers-reduced-motion: reduce)').matches) document.documentElement.classList.add('boot');
})();
