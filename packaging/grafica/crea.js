// Immagini degli installer (Windows: BMP; Mac: PNG), disegnate dall'icona.
//   node packaging/grafica/crea.js && python3 packaging/grafica/bmp.py
// Serve Playwright. I file ottenuti sono già nel repository.
const { chromium } = require('playwright');
const fs = require('fs'), path = require('path');
const root = path.join(__dirname, '..', '..'), out = path.join(root, 'target', 'grafica');
const icon = fs.readFileSync(path.join(root, 'assets/icon/lanusb-master.svg'), 'utf8');
const models = fs.readFileSync(path.join(root, 'crates/lanusb/gui/models.js'), 'utf8');
const pc = (x, y, s, on) => `<g transform="translate(${x} ${y}) scale(${s})" fill="none" stroke="#fff" stroke-width="3" stroke-linejoin="round"><rect x="0" y="0" width="88" height="58" rx="6" fill="#0B4F92"/><rect x="6" y="6" width="76" height="46" rx="3" fill="${on ? '#4CC2FF' : '#12395f'}" stroke="none"/><path d="M-10 66h108l-8 8h-92z" fill="#fff" fill-opacity=".25"/></g>`;
const bg = 'background:radial-gradient(120% 70% at 80% 8%,#2f8fe0 0,#0067C0 45%,#003f7d 100%)';
const waves = '<g fill="none" stroke="#fff" stroke-opacity=".10" stroke-width="2">' + [60, 105, 150, 195, 240, 285].map((r) => `<circle cx="250" cy="90" r="${r}"/>`).join('') + '</g>';
const cable = '<path d="M-10 470C60 470 40 380 110 380S150 330 164 318" fill="none" stroke="#9FD0FF" stroke-width="5" stroke-linecap="round"/>';
const font = "font-family:'Segoe UI','Noto Sans','DejaVu Sans',sans-serif";
// Colonna della prima e dell'ultima pagina (164×314, doppia).
const side = (ok) => `<div style="width:328px;height:628px;position:relative;overflow:hidden;${bg}"><svg width="328" height="628" style="position:absolute;inset:0">${waves}${cable}${pc(150, 268, 1.45, true)}${ok ? '<circle cx="214" cy="310" r="26" fill="#1E8E3E" stroke="#fff" stroke-width="4"/><path d="M202 311l9 9 16-18" fill="none" stroke="#fff" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/>' : ''}</svg>
  <div style="position:absolute;left:34px;top:44px;width:104px;height:104px;border-radius:24px;box-shadow:0 14px 34px rgba(0,0,0,.35)">${icon.replace('width="64" height="64"', 'width="104" height="104"')}</div>
  <div style="position:absolute;left:34px;bottom:34px;color:#fff;${font}"><div style="font-size:40px;font-weight:700">LanUSB</div><div style="font-size:16px;opacity:.85;margin-top:4px">USB · LAN</div></div></div>`;
// Testata delle altre pagine (150×57, doppia).
const head = `<div style="width:300px;height:114px;position:relative;overflow:hidden;background:#fff"><svg width="300" height="114" style="position:absolute"><path d="M0 57H176" stroke="#0067C0" stroke-width="5"/><rect x="110" y="41" width="40" height="32" rx="6" fill="#0067C0"/><path d="M150 48h18v18h-18z" fill="none" stroke="#0067C0" stroke-width="5"/></svg><div style="position:absolute;right:12px;top:9px">${icon.replace('width="64" height="64"', 'width="96" height="96"')}</div></div>`;
// Schede della scelta «Come userai questo PC?».
const m = (n, x, y, s, yaw) => `<svg x="${x}" y="${y}" width="${s}" height="${s}" viewBox="0 0 100 100">${'${M3.draw("' + n + '",' + yaw + ')}'}</svg>`;
const lap = (x, y, s) => `<g transform="translate(${x} ${y}) scale(${s})" fill="none" stroke="#1B1B1B" stroke-width="3" stroke-linejoin="round"><rect x="0" y="0" width="88" height="58" rx="6" fill="#fff"/><rect x="6" y="6" width="76" height="46" rx="3" fill="#0067C0" stroke="none"/><path d="M-10 66h108l-8 8h-92z" fill="#e9edf2"/></g>`;
const line = (d) => `<path d="${d}" fill="none" stroke="#0067C0" stroke-width="5" stroke-linecap="round"/>`;
const net = (d) => `<path d="${d}" fill="none" stroke="#1E8E3E" stroke-width="4" stroke-linecap="round" stroke-dasharray="2 10"/>`;
const card = (body) => `<div style="width:282px;height:214px;background:#fff"><svg width="282" height="214"><rect x="2" y="2" width="278" height="210" rx="16" fill="#F4F8FC" stroke="#9FC4E8" stroke-width="3"/>${body}</svg></div>`;
const pages = {
  lato: [328, 628, side(false)], fine: [328, 628, side(true)], testata: [300, 114, head],
  client: [282, 214, card(net('M20 60q30-34 60 0M32 72q18-20 36 0') + lap(98, 66, 1.35))],
  server: [282, 214, card(line('M104 150C120 150 112 110 138 110') + line('M96 60C124 60 112 100 138 100') + m('photo_printer', 14, 14, 92, -0.62) + m('scanner', 10, 108, 96, -0.62) + lap(150, 62, 1.2))],
  entrambi: [282, 214, card(line('M96 104H132') + net('M206 40q26-30 52 0M217 52q15-17 30 0') + m('photo_printer', 6, 52, 98, -0.62) + lap(146, 72, 1.2))],
  avvio: [560, 280, `<div style="width:560px;height:280px;position:relative;overflow:hidden;${bg}"><svg width="560" height="280" style="position:absolute;inset:0"><g fill="none" stroke="#fff" stroke-opacity=".12" stroke-width="2">${[70, 120, 170, 220, 270].map((r) => `<circle cx="430" cy="90" r="${r}"/>`).join('')}</g><path d="M-5 190H318" stroke="#9FD0FF" stroke-width="6"/><rect x="286" y="172" width="44" height="36" rx="7" fill="#fff"/><path d="M330 180h20v20h-20z" fill="none" stroke="#fff" stroke-width="6"/>${pc(362, 118, 1.6, true)}</svg><div style="position:absolute;left:44px;top:40px">${icon.replace('width="64" height="64"', 'width="92" height="92"')}</div><div style="position:absolute;left:156px;top:54px;color:#fff;font-size:44px;font-weight:700;${font}">LanUSB</div></div>`],
  mac: [1240, 840, `<div style="width:1240px;height:840px;position:relative"><svg width="1240" height="840" style="position:absolute;inset:0"><path d="M-10 740H250" stroke="#0067C0" stroke-width="10"/><rect x="200" y="708" width="78" height="64" rx="12" fill="#0067C0"/><path d="M278 722h34v36h-34z" fill="none" stroke="#0067C0" stroke-width="10"/></svg><div style="position:absolute;left:60px;bottom:170px">${icon.replace('width="64" height="64"', 'width="150" height="150"')}</div></div>`],
};
(async () => {
  fs.mkdirSync(out, { recursive: true });
  const b = await chromium.launch(), p = await b.newPage();
  await p.setContent('<body style="margin:0"></body>'); await p.addScriptTag({ content: models });
  for (const [n, [w, h, html]] of Object.entries(pages)) {
    await p.setViewportSize({ width: w, height: h });
    await p.evaluate((t) => { document.body.innerHTML = t.replace(/\$\{M3\.draw\("(\w+)",(-?[\d.]+)\)\}/g, (_, a, y) => M3.draw(a, +y)); document.body.style.background = 'transparent'; }, html);
    await p.screenshot({ path: path.join(out, n + '.png'), omitBackground: true });
  }
  await b.close();
})();
