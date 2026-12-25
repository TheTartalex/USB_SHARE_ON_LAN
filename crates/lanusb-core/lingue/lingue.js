// LanUSB: testi nelle altre lingue. Nel codice ogni testo è scritto in
// italiano e in inglese; le altre lingue partono dall'inglese (cataloghi in
// crates/lanusb-core/lingue) e un testo che manca resta in inglese.
'use strict';
const LINGUA = 'LINGUA', LOC = { it: 'it-IT', en: 'en-GB', de: 'de-DE', fr: 'fr-FR', es: 'es-ES', pt: 'pt-PT', nl: 'nl-NL', pl: 'pl-PL' }[LINGUA] || 'en-GB';
/** Le lingue, ognuna con il suo nome. */
const LINGUE = [['it', 'Italiano'], ['en', 'English'], ['de', 'Deutsch'], ['fr', 'Français'], ['es', 'Español'], ['pt', 'Português'], ['nl', 'Nederlands'], ['pl', 'Polski']];
/** I giorni da lunedì: 'short' (lun) o 'narrow' (L). */
const WEEK = (w) => [1, 2, 3, 4, 5, 6, 7].map((d) => new Date(2024, 0, d).toLocaleDateString(LOC, { weekday: w }));
/** Virgola o punto dei decimali. */
const DOT = LINGUA === 'en' ? '.' : ',';
/** Le grandezze in byte, come si scrivono qui: 17 GB, in francese 17 Go. */
const UNIT = (t) => (LINGUA === 'fr' ? t.replace(/B$/, 'o') : t);
const LX = (() => {
  const T = { /* TESTI */ }, has = (k) => Object.prototype.hasOwnProperty.call(T, k), found = new Map(), from = new Map();
  if (!Object.keys(T).length) return Object.assign((en) => en, { source: (t) => t });
  // I testi con parti variabili, dai più precisi.
  const shapes = Object.keys(T).filter((k) => k.includes('{}')).map((k) => { const p = k.split('{}'); return { p, w: p.join('').length, to: T[k] }; }).sort((a, b) => b.w - a.w);
  const fits = (p, t) => {
    const last = p[p.length - 1]; if (!t.startsWith(p[0]) || !t.endsWith(last) || t.length < p[0].length + last.length) return null;
    let at = p[0].length; const end = t.length - last.length, out = [];
    for (let i = 1; i < p.length - 1; i++) { const j = p[i] ? t.indexOf(p[i], at) : at; if (j < 0 || j + p[i].length > end) return null; out.push(t.slice(at, j)); at = j + p[i].length; }
    out.push(t.slice(at, end)); return out;
  };
  const fill = (to, v) => { let n = 0; return to.replace(/\{(\d*)(?:\|([^|}]*)\|([^}]*))?\}/g, (all, i, one, many) => { const x = v[(i ? +i : ++n) - 1]; return x === undefined ? all : one === undefined ? x : x === '' ? one : many; }); };
  function one(en, it) {
    const k = en + '\u0001' + it; if (has(k)) return T[k]; if (has(en)) return T[en];
    if (found.has(en)) return found.get(en);
    let r = en; for (const s of shapes) { const v = fits(s.p, en); if (v) { r = fill(s.to, v.map((x) => (has(x) ? T[x] : x))); break; } }
    if (found.size > 4000) found.clear(); found.set(en, r); return r;
  }
  const all = (en, it) => {
    if (typeof en === 'string') { const r = one(en, it); if (r !== en) { if (from.size > 4000) from.clear(); from.set(r, en); } return r; }
    if (Array.isArray(en)) return en.map((x, i) => all(x, it && it[i]));
    if (en && Object.getPrototypeOf(en) === Object.prototype) return Object.fromEntries(Object.entries(en).map(([k, x]) => [k, all(x, it && it[k])]));
    return en;
  };
  /** L'inglese da cui viene un testo tradotto. */
  return Object.assign(all, { source: (t) => from.get(t) || t });
})();
