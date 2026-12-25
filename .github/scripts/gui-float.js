// Prova delle finestre flottanti dei programmi remoti (GUI del client):
// server finto con una finestra principale, una finestra di dialogo e un
// menu; controlla immagini, finestre a sé, clic e chiusure.
// Uso: node .github/scripts/gui-float.js (serve playwright).
const http = require('http'), fs = require('fs'), path = require('path');
const { chromium } = require('playwright');
const GUI = path.join(__dirname, '../../crates/lanusb/gui');
const IMG = {};
const jpg = (n) => IMG[n];
const floats = [];
const srv = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  let body = '';
  req.on('data', (d) => (body += d));
  req.on('end', () => {
    const json = (o) => { res.setHeader('content-type', 'application/json'); res.end(JSON.stringify(o)); };
    if (u.pathname === '/api/state') return json({ me: { name: 'BANCO-1' }, local_server: false, current: { name: 'PC-SERVER', addr: '10.0.0.1' }, known: [], version: '0.3.5', os: 'windows' });
    if (u.pathname === '/api/connect') return json({ name: 'PC-SERVER', addr: '10.0.0.1' });
    if (u.pathname === '/api/float') { floats.push(JSON.parse(body)); return json({ ok: true }); }
    if (u.pathname.startsWith('/api/')) return json({});
    if (u.pathname === '/lang.js') { res.setHeader('content-type', 'text/javascript'); return res.end(fs.readFileSync(path.join(GUI, '../../lanusb-core/lingue/lingue.js'), 'utf8').replace("'LINGUA'", "'it'")); }
    const f = path.join(GUI, u.pathname === '/' ? 'index.html' : u.pathname);
    if (fs.existsSync(f) && fs.statSync(f).isFile()) {
      res.setHeader('content-type', f.endsWith('.js') ? 'text/javascript' : f.endsWith('.css') ? 'text/css' : 'text/html');
      return res.end(fs.readFileSync(f));
    }
    res.statusCode = 404; res.end();
  });
});
// Zona cambiata (0.3.9): numero con il bit alto, x e y, JPEG della zona.
const patch = (id, x, y, b) => { const h = Buffer.alloc(12); h.writeBigUInt64BE(BigInt(id) | (1n << 63n)); h.writeUInt16BE(x, 8); h.writeUInt16BE(y, 10); return Buffer.concat([h, b]); };
const tag = (id, b) => { const h = Buffer.alloc(8); h.writeBigUInt64BE(BigInt(id)); return Buffer.concat([h, b]); };
const MAIN = 100, DLG = 200, MENU = 300;
const W = (extra) => [
  { id: MAIN, x: 0, y: 0, w: 400, h: 300, title: 'Blocco note' },
  ...extra,
];
const dlg = { id: DLG, x: 50, y: 40, w: 200, h: 150, title: 'Salva' };
const menu = { id: MENU, x: 10, y: 20, w: 80, h: 60, overlay: true, parent: MAIN };
const state = (windows) => JSON.stringify({ t: 'state', windows, you: true, controller: 'BANCO-1', viewers: ['BANCO-1'], host: { state: 'running' }, title: 'Blocco note', w: 400, h: 300 });

(async () => {
  await new Promise((r) => srv.listen(0, r));
  const base = `http://127.0.0.1:${srv.address().port}`;
  const browser = await chromium.launch();
  // Immagini JPEG a tinta unita, fatte dal browser.
  const pg = await browser.newPage();
  for (const [n, c, z] of [['main', '#f00', 64], ['dlg', '#0f0', 64], ['menu', '#00f', 64], ['zone', '#0f0', 16]]) {
    const url = await pg.evaluate(([c, z]) => { const k = document.createElement('canvas'); k.width = k.height = z; const g = k.getContext('2d'); g.fillStyle = c; g.fillRect(0, 0, z, z); return k.toDataURL('image/jpeg', 0.95); }, [c, z]);
    IMG[n] = Buffer.from(url.split(',')[1], 'base64');
  }
  await pg.close();
  const ctx = await browser.newContext({ viewport: { width: 900, height: 700 } });
  const inputs = [];
  let sock;
  await ctx.routeWebSocket(/\/ws\/s\/apps\//, (ws) => {
    if (!ws.url().includes('multi=1')) throw new Error('manca multi=1');
    if (!ws.url().includes('patches=1')) throw new Error('manca patches=1');
    sock = ws;
    ws.onMessage((m) => inputs.push(JSON.parse(m)));
    ws.send(state(W([dlg, menu])));
    ws.send(tag(MAIN, jpg('main'))); ws.send(tag(MENU, jpg('menu'))); ws.send(tag(DLG, jpg('dlg')));
  });
  const fail = [];
  const ok = (c, m) => { console.log((c ? 'ok   ' : 'NO   ') + m); if (!c) fail.push(m); };
  const pix = (p, x, y) => p.evaluate(([x, y]) => Array.from(document.querySelector('#v-canvas').getContext('2d').getImageData(x, y, 1, 1).data.slice(0, 3)), [x, y]);
  const is = (c, want) => { const t = { red: [255, 0, 0], lime: [0, 255, 0], blue: [0, 0, 255] }[want]; return c.every((v, i) => Math.abs(v - t[i]) < 40); };
  const errs = [];
  ctx.on('weberror', (e) => errs.push(e.error().message));

  const main = await ctx.newPage();
  await main.goto(`${base}/#/float/notepad/main`);
  await main.waitForFunction(() => document.body.classList.contains('float'));
  await main.waitForTimeout(800);
  ok(await main.evaluate(() => document.querySelector('#v-canvas').width === 400 && document.querySelector('#v-canvas').height === 300), 'tela grande quanto la finestra principale (400×300)');
  ok(is(await pix(main, 300, 250), 'red'), 'principale disegnata');
  ok(is(await pix(main, 40, 40), 'blue'), 'menu disegnato sopra la principale');
  const f = floats.find((x) => x.page === `float/notepad/${DLG}`);
  ok(!!f, 'chiesta una finestra a sé per la finestra di dialogo');
  ok(f && f.w === 216 && f.h === 190, `dimensioni della finestra di dialogo (${f && f.w}×${f && f.h})`);
  ok(!floats.some((x) => x.page.endsWith('/' + MENU)), 'nessuna finestra a sé per il menu');
  ok(await main.evaluate(() => document.querySelector('.top') && getComputedStyle(document.querySelector('.top')).display === 'none'), 'barra di LanUSB nascosta');

  // Finestra di dialogo: la apre il test come farebbe Edge.
  const child = await ctx.newPage();
  await child.goto(`${base}/#/${f.page}`);
  await child.waitForTimeout(500);
  sock.send(tag(DLG, jpg('dlg')));
  await child.waitForTimeout(600);
  ok(await child.evaluate(() => document.querySelector('#v-canvas').width === 200), 'tela della finestra di dialogo 200 px');
  ok(is(await pix(child, 100, 75), 'lime'), 'finestra di dialogo disegnata nella sua finestra');
  ok(await child.evaluate(() => !document.querySelector('#v-take')), 'nessuna barra comandi nelle finestre secondarie');

  // Clic: dalla finestra di dialogo, e sul menu nella principale.
  inputs.length = 0;
  const box = await child.locator('#v-canvas').boundingBox();
  await child.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  await child.waitForTimeout(400);
  const d = inputs.find((m) => m.t === 'down');
  ok(d && d.win === DLG && Math.abs(d.x - 0.5) < 0.05, `clic nella finestra di dialogo arriva come win ${d && d.win}`);
  inputs.length = 0;
  const mb = await main.locator('#v-canvas').boundingBox();
  const sx = mb.width / 400;
  await main.mouse.click(mb.x + 50 * sx, mb.y + 50 * sx);
  await main.waitForTimeout(300);
  const d2 = inputs.find((m) => m.t === 'down');
  ok(d2 && d2.win === MENU && Math.abs(d2.x - 0.5) < 0.05 && Math.abs(d2.y - 0.5) < 0.05, `clic sul menu arriva al menu (win ${d2 && d2.win}, ${d2 && d2.x.toFixed(2)},${d2 && d2.y.toFixed(2)})`);
  inputs.length = 0;
  await main.mouse.click(mb.x + 300 * sx, mb.y + 250 * sx);
  await main.waitForTimeout(300);
  const d3 = inputs.find((m) => m.t === 'down');
  ok(d3 && d3.win === MAIN, `clic fuori dal menu arriva alla principale (win ${d3 && d3.win})`);
  await main.keyboard.type('a');
  await main.waitForTimeout(200);
  ok(inputs.some((m) => m.t === 'text' && m.text === 'a' && m.win === MAIN), 'tastiera alla principale');

  // Zona cambiata: disegnata sopra l'immagine che c'è, il resto resta.
  // Immagine 64×64 mostrata a 400×300: la zona 32..48 va a 200..300 × 150..225.
  sock.send(patch(MAIN, 32, 32, jpg('zone')));
  await main.waitForTimeout(400);
  ok(is(await pix(main, 250, 187), 'lime'), 'zona cambiata disegnata al suo posto');
  ok(is(await pix(main, 300, 270), 'red') && is(await pix(main, 150, 187), 'red'), 'fuori dalla zona l\'immagine resta');
  // Zona di una finestra senza immagine: si chiede un'immagine intera.
  inputs.length = 0;
  sock.send(patch(MENU + 1, 0, 0, jpg('zone')));
  sock.send(state(W([dlg, menu, { id: MENU + 1, x: 0, y: 0, w: 30, h: 30, overlay: true, parent: MAIN }])));
  await main.waitForTimeout(100);
  sock.send(patch(MENU + 1, 0, 0, jpg('zone')));
  await main.waitForTimeout(400);
  ok(inputs.some((m) => m.t === 'refresh'), 'zona senza immagine sotto: chiesta un\'immagine intera');
  sock.send(state(W([dlg, menu])));
  sock.send(tag(MAIN, jpg('main')));
  await main.waitForTimeout(300);

  // Chiusura della finestra secondaria dall'utente → close al server.
  // La finestra di dialogo sparisce sul server → la sua finestra si chiude.
  const closed = new Promise((r) => child.once('close', r));
  sock.send(state(W([])));
  await Promise.race([closed, main.waitForTimeout(1500)]);
  const gone = child.isClosed() || (await child.evaluate(() => S.viewer && S.viewer.closing));
  ok(gone, 'finestra di dialogo chiusa quando sparisce sul server');
  ok(is(await (async () => { sock.send(tag(MAIN, jpg('main'))); await main.waitForTimeout(400); return pix(main, 40, 40); })(), 'red'), 'menu tolto dalla principale quando sparisce');

  // Finestra secondaria chiusa dall'utente → close al server.
  sock.send(state(W([dlg])));
  await main.waitForTimeout(400);
  const c2 = await ctx.newPage();
  await c2.goto(`${base}/#/float/notepad/${DLG}`);
  await c2.waitForTimeout(500);
  inputs.length = 0;
  await c2.close({ runBeforeUnload: true });
  await main.waitForTimeout(500);
  ok(inputs.some((m) => m.t === 'close' && m.win === DLG), 'chiusa dall\'utente: il server riceve close per quella finestra');

  // Server vecchio (0.3.4): JPEG senza numero, nessun elenco di finestre.
  const ctx2 = await browser.newContext({ viewport: { width: 900, height: 700 } });
  ctx2.on('weberror', (e) => errs.push(e.error().message));
  const in2 = [];
  await ctx2.routeWebSocket(/\/ws\/s\/apps\//, (ws) => {
    ws.onMessage((m) => in2.push(JSON.parse(m)));
    // Come un server vero: stato e immagini dopo che la pagina è pronta, e
    // l'immagine ripetuta (il server la rimanda a ogni cambiamento).
    const st = JSON.stringify({ t: 'state', you: true, controller: 'BANCO-1', viewers: ['BANCO-1'], host: { state: 'running' }, title: 'Vecchio', w: 320, h: 200 });
    let n = 0;
    const tick = setInterval(() => { try { if (n === 0) ws.send(st); ws.send(jpg('dlg')); } catch (_) { clearInterval(tick); } if (++n > 15) clearInterval(tick); }, 300);
  });
  const o = await ctx2.newPage();
  await o.goto(`${base}/#/float/notepad/main`);
  let drawn = false;
  for (let i = 0; i < 30 && !drawn; i++) { await o.waitForTimeout(200); drawn = is(await pix(o, 10, 10), 'lime'); }
  ok(drawn, 'server vecchio: immagine disegnata');
  const ob = await o.locator('#v-canvas').boundingBox();
  await o.mouse.click(ob.x + 5, ob.y + 5);
  await o.waitForTimeout(300);
  const od = in2.find((m) => m.t === 'down');
  ok(od && od.win === undefined, 'server vecchio: clic senza numero di finestra');

  // Principale irraggiungibile (0.4.1): LanUSB di questo PC manda il motivo
  // e chiude; la finestra lo mostra invece di restare su «Collegamento…».
  const ctx3 = await browser.newContext({ viewport: { width: 900, height: 700 } });
  ctx3.on('weberror', (e) => errs.push(e.error().message));
  await ctx3.routeWebSocket(/\/ws\/s\/apps\//, (ws) => {
    ws.send(JSON.stringify({ t: 'error', msg: 'DELL:7340 non risponde: prova' }));
    ws.close();
  });
  const e3 = await ctx3.newPage();
  await e3.goto(`${base}/#/float/notepad/main`);
  await e3.waitForTimeout(800);
  const m3 = await e3.textContent('#v-msg');
  ok(m3.includes('non risponde: prova'), `principale irraggiungibile: motivo mostrato («${m3}»)`);
  ok(errs.length === 0, 'nessun errore JavaScript' + (errs.length ? ': ' + errs.join(' | ') : ''));
  await browser.close();
  srv.close();
  console.log(fail.length ? `\n${fail.length} PROVE FALLITE` : '\nTUTTO OK');
  process.exit(fail.length ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
