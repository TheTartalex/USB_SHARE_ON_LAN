#!/usr/bin/env node
// Testi da tradurre: li raccoglie dal codice e controlla i cataloghi.
//
//   node .github/scripts/lingue.js            controlla lingue/*.tsv
//   node .github/scripts/lingue.js elenco     stampa i testi (JSON)
//
// Un testo è l'inglese di `L('it', 'en')` (JS) o di `tr!("it", "en")` (Rust).
// Le parti variabili diventano {}: `Print the ${n} picks` → «Print the {} picks».
'use strict';
const fs = require('fs'), path = require('path');
const ROOT = path.join(__dirname, '..', '..');

// ---------------------------------------------------------------- JavaScript

const ESC = { n: '\n', t: '\t', r: '\r', b: '\b', f: '\f', v: '\v', 0: '\0' };
/** Legge un letterale che comincia in s[i]: testo con {} e parti variabili. */
function jsLit(s, i) {
  const q = s[i]; let t = '', j = i + 1; const inner = [];
  for (; s[j] !== q; j++) {
    if (j >= s.length) throw new Error('letterale non chiuso: ' + s.slice(i, i + 60));
    if (s[j] === '\\') { j++; if (s[j] === 'u') { if (s[j + 1] === '{') { const e = s.indexOf('}', j); t += String.fromCodePoint(parseInt(s.slice(j + 2, e), 16)); j = e; } else { t += String.fromCharCode(parseInt(s.slice(j + 1, j + 5), 16)); j += 4; } } else if (s[j] === 'x') { t += String.fromCharCode(parseInt(s.slice(j + 1, j + 3), 16)); j += 2; } else if (s[j] !== '\n') t += ESC[s[j]] ?? s[j]; } else if (q === '`' && s[j] === '$' && s[j + 1] === '{') { const e = jsSkip(s, j + 2, '}'); inner.push([j + 2, e]); t += '\u0001'; j = e; } else t += s[j];
  }
  return { t, end: j + 1, inner };
}
/** Fine dell'espressione: la prima posizione, fuori da ogni parentesi, con uno dei caratteri in `stop`. */
function jsSkip(s, i, stop, seen) {
  let depth = 0;
  for (let j = i; j < s.length; j++) {
    const c = s[j];
    if (!depth && stop.includes(c)) return j;
    if (c === '"' || c === "'" || c === '`') { const l = jsLit(s, j); if (seen) seen(l, j); j = l.end - 1; } else if (c === '/' && s[j + 1] === '/') { j = s.indexOf('\n', j); if (j < 0) return s.length; } else if (c === '/' && s[j + 1] === '*') j = s.indexOf('*/', j) + 1; else if (c === '/' && regexHere(s, j)) j = regexEnd(s, j); else if ('([{'.includes(c)) depth++; else if (')]}'.includes(c)) depth--;
  }
  return s.length;
}
function regexHere(s, j) { let k = j - 1; while (k >= 0 && /\s/.test(s[k])) k--; if (k < 0 || '(,=:[!&|?{};+-*%<>~^'.includes(s[k])) return true; if (s[k] === ')') return false; const w = /[A-Za-z_$]+$/.exec(s.slice(Math.max(0, k - 10), k + 1)); return !!w && /^(return|typeof|case|in|of|delete|void|do|else)$/.test(w[0]); }
function regexEnd(s, j) { let cls = false; for (let k = j + 1; k < s.length; k++) { const c = s[k]; if (c === '\\') k++; else if (c === '[') cls = true; else if (c === ']') cls = false; else if (c === '/' && !cls) return k; } return s.length; }

function fromJs(s, file, out, names) {
  const scan = (a, b) => {
    for (let j = a; j < b; j++) {
      const c = s[j];
      if (c === '"' || c === "'" || c === '`') { const l = jsLit(s, j); l.inner.forEach(([x, y]) => scan(x, y)); j = l.end - 1; continue; }
      if (c === '/' && s[j + 1] === '/') { j = s.indexOf('\n', j); if (j < 0) return; continue; }
      if (c === '/' && s[j + 1] === '*') { j = s.indexOf('*/', j) + 1; continue; }
      if (c === '/' && regexHere(s, j)) { j = regexEnd(s, j); continue; }
      const w = names.find((n) => s.startsWith(n + '(', j));
      if (w && !/[\w$.]/.test(s[j - 1] || '')) {
        const its = [], ens = [], m = jsSkip(s, j + w.length + 1, ',', (l) => its.push(l)), e = jsSkip(s, m + 1, '),', (l, p) => ens.push({ ...l, at: p }));
        const line = s.slice(0, j).split('\n').length;
        whole(s, m + 1, e, ens).forEach((l) => out.push({ en: l.t.replace(/\u0001/g, '{}'), it: its.map((x) => x.t.replace(/\u0001/g, '{}')).join(' ¦ '), at: `${file}:${line}`, ...(l.odd ? { odd: 1 } : {}) }));
        [...its, ...ens].forEach((l) => l.inner.forEach(([x, y]) => scan(x, y)));
        j = e; continue;
      }
    }
  };
  scan(0, s.length);
}

// ---------------------------------------------------------------------- Rust

function rsLit(s, i) {
  let j = i, t = '';
  if (s[j] === 'r') { let h = 0; j++; while (s[j] === '#') { h++; j++; } const e = s.indexOf('"' + '#'.repeat(h), j + 1); return { t: s.slice(j + 1, e), end: e + 1 + h }; }
  for (j++; s[j] !== '"'; j++) {
    if (s[j] === '\\') { j++; if (s[j] === '\n') { while (/\s/.test(s[j + 1])) j++; } else if (s[j] === 'u') { const e = s.indexOf('}', j); t += String.fromCodePoint(parseInt(s.slice(j + 2, e), 16)); j = e; } else if (s[j] === 'x') { t += String.fromCharCode(parseInt(s.slice(j + 1, j + 3), 16)); j += 2; } else t += ESC[s[j]] ?? s[j]; } else t += s[j];
  }
  return { t, end: j + 1 };
}
const rsStart = (s, j) => s[j] === '"' || (s[j] === 'r' && /^r#*"/.test(s.slice(j, j + 6)) && !/\w/.test(s[j - 1] || ''));
function rsSkip(s, i, stop, seen) {
  let depth = 0;
  for (let j = i; j < s.length; j++) {
    const c = s[j];
    if (!depth && stop.includes(c)) return j;
    if (rsStart(s, j)) { const l = rsLit(s, j); if (seen) seen(l, j); j = l.end - 1; } else if (c === "'" && /^'(\\.[^']*|[^\\'])'/.test(s.slice(j, j + 12))) j = s.indexOf("'", j + (s[j + 1] === '\\' ? 3 : 2)); else if (c === '/' && s[j + 1] === '/') { j = s.indexOf('\n', j); if (j < 0) return s.length; } else if ('([{'.includes(c)) depth++; else if (')]}'.includes(c)) depth--;
  }
  return s.length;
}
const fmt = (t) => t.replace(/\{\{/g, '\u0002').replace(/\}\}/g, '\u0003').replace(/\{[^{}]*\}/g, '{}').replace(/\u0002/g, '{').replace(/\u0003/g, '}');
function fromRs(s, file, out) {
  const scan = (a, b) => {
    for (let j = a; j < b; j++) {
      if (rsStart(s, j)) { j = rsLit(s, j).end - 1; continue; }
      if (s[j] === '/' && s[j + 1] === '/') { j = s.indexOf('\n', j); if (j < 0) return; continue; }
      if (s[j] === "'" && /^'(\\.[^']*|[^\\'])'/.test(s.slice(j, j + 12))) { j = s.indexOf("'", j + (s[j + 1] === '\\' ? 3 : 2)); continue; }
      if (s.startsWith('tr!(', j) && !/\w/.test(s[j - 1] || '')) {
        const its = [], ens = [], isF = (p) => /format!\(\s*$|format_args!\(\s*$|write!\([^"]*$|bail!\(\s*$|anyhow!\(\s*$|println!\(\s*$/.test(s.slice(Math.max(0, p - 60), p));
        const m = rsSkip(s, j + 4, ',', (l, p) => its.push([l.t, isF(p)])), e = rsSkip(s, m + 1, '),', (l, p) => ens.push([l.t, isF(p)]));
        const line = s.slice(0, j).split('\n').length, f = ([t, y]) => (y ? fmt(t) : t);
        ens.forEach((x) => out.push({ en: f(x), it: its.map(f).join(' ¦ '), at: `${file}:${line}` }));
        scan(j + 4, m); scan(m + 1, e); j = e;
      }
    }
  };
  scan(0, s.length);
}

/** `'a ' + x + ' b'` è un testo solo: «a {} b». */
function whole(s, a, e, ens) {
  let plus = false, choice = false, d = 0;
  for (let j = a; j < e; j++) { const l = ens.find((x) => x.at === j); if (l) { j = l.end - 1; continue; } const c = s[j]; if ('([{'.includes(c)) d++; else if (')]}'.includes(c)) d--; else if (!d && c === '+') plus = true; else if (!d && c === '?') choice = true; }
  if (!plus) return ens;
  if (choice) return ens.map((l) => ({ ...l, odd: true }));
  const out = { t: '', end: e, inner: [] }; let j = a, part = false; d = 0;
  for (; j < e; j++) { const l = !d && ens.find((x) => x.at === j); if (l) { out.t += l.t; out.inner.push(...l.inner); j = l.end - 1; part = false; continue; } const c = s[j]; if ('([{'.includes(c)) d++; else if (')]}'.includes(c)) d--; if (!d && c === '+') part = false; else if (!/\s/.test(c) && !part) { out.t += '\u0001'; part = true; } }
  return [out];
}

const walk = (d) => fs.readdirSync(d, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(path.join(d, e.name)) : [path.join(d, e.name)]));
function collect() {
  const js = [], tel = [], rs = [], G = path.join(ROOT, 'crates/lanusb');
  for (const d of ['gui', 'portal']) for (const f of fs.readdirSync(path.join(G, d)).sort()) {
    const p = path.join(G, d, f), r = `${d}/${f}`; if (f.endsWith('.js') && f !== 'guest.js') fromJs(fs.readFileSync(p, 'utf8'), r, d === 'gui' ? js : tel, d === 'gui' ? (f === 'player.js' ? ['VL'] : ['L']) : ['T']);
    if (f.endsWith('.html')) for (const m of fs.readFileSync(p, 'utf8').matchAll(/data-en(?:-[a-z]+)?="([^"]*)"/g)) (d === 'gui' ? js : tel).push({ en: m[1].replace(/&amp;/g, '&').replace(/&quot;/g, '"'), it: '', at: r });
  }
  for (const f of walk(path.join(ROOT, 'crates')).filter((f) => f.endsWith('.rs') && !f.includes('/target/')).sort()) fromRs(fs.readFileSync(f, 'utf8'), path.relative(path.join(ROOT, 'crates'), f), rs);
  return { js, tel, rs };
}
/** Controlla i cataloghi: niente testi mancanti, vecchi o con parti variabili diverse. */
function check() {
  const c = collect(), pages = { programma: c.rs, finestra: c.js, telefono: c.tel }, bad = [];
  const un = (t) => t.replace(/\\(.)/g, (_, x) => ({ n: '\n', t: '\t', '=': '\u0001' })[x] ?? x);
  // Aiuto e risposte del comando `lanusb` restano in inglese.
  const english = /\/src\/(main|format|mcp)\.rs:/, words = /\p{L}{2}/u;
  for (const lang of ['de', 'fr', 'es', 'pt', 'nl', 'pl']) {
    const have = {}; let page = '';
    fs.readFileSync(path.join(ROOT, `crates/lanusb-core/lingue/${lang}.tsv`), 'utf8').split('\n').forEach((l, i) => {
      if (l.startsWith('# ')) { page = l.slice(2); have[page] = new Map(); return; }
      if (!l) return;
      const [en, to, more] = l.split('\t').map(un), where = `${lang}.tsv:${i + 1}`;
      if (!to || more !== undefined) return bad.push(`${where}: riga non valida`);
      if (have[page].has(en)) bad.push(`${where}: due volte «${en}»`);
      have[page].set(en, where);
      const n = en.split('{}').length - 1, used = new Set(); let k = 0;
      to.replace(/\{(\d*)(?:\|[^}]*)?\}/g, (_, d) => used.add(d ? +d : ++k));
      if ([...used].some((x) => x > n) || used.size !== n) bad.push(`${where}: parti variabili diverse: ${en}`);
      const edge = (t) => /^\s*/.exec(t)[0].length + '/' + /\s*$/.exec(t)[0].length;
      if (edge(en) !== edge(to)) bad.push(`${where}: spazi diversi all'inizio o alla fine: ${en}`);
    });
    for (const [name, list] of Object.entries(pages)) {
      const now = new Set(list.map((x) => x.en));
      for (const x of list) if (!have[name].has(x.en) && words.test(x.en) && !english.test(x.at)) { x.miss = (x.miss || []).concat(lang); }
      for (const [en, where] of have[name]) if (!now.has(en.split('\u0001')[0])) bad.push(`${where}: testo che non c'è più: ${en}`);
    }
  }
  for (const d of ['gui', 'portal']) for (const f of fs.readdirSync(path.join(ROOT, 'crates/lanusb', d)).filter((f) => f.endsWith('.js'))) {
    try { new (require('vm').Script)(fs.readFileSync(path.join(ROOT, 'crates/lanusb', d, f), 'utf8')); } catch (e) { bad.push(`${d}/${f}: ${String(e.stack).split('\n').slice(0, 1).concat(e.message).join(' ')}`); }
  }
  // Una parola uguale all'inglese in qualche lingua non si scrive nel catalogo.
  for (const list of Object.values(pages)) for (const x of list) if (x.miss && x.miss.length === 6) bad.push(`${x.at}: da tradurre: ${JSON.stringify(x.en)}`);
  for (const x of [...c.js, ...c.tel]) if (x.odd) bad.push(`${x.at}: testo spezzato con + e ?: usare un testo per caso: ${x.en}`);
  bad.slice(0, 60).forEach((b) => console.error(b));
  if (bad.length > 60) console.error(`… e altri ${bad.length - 60}`);
  console.log(bad.length ? `Lingue: ${bad.length} problemi.` : 'Lingue: OK.');
  process.exit(bad.length ? 1 : 0);
}
module.exports = { collect, ROOT, rsSkip, rsLit, jsSkip, jsLit, regexHere, regexEnd };
if (require.main === module) { if (process.argv[2] === 'elenco') console.log(JSON.stringify(collect())); else check(); }
