// Immagini degli installer (Windows: BMP; Mac: PNG), fatte con l'icona e i
// modellini 3D di LanUSB.
//   python packaging/grafica/modelli.py grande laptop dnp scanner webcam
//   node packaging/grafica/crea.js && python3 packaging/grafica/bmp.py
// Serve Playwright. I file ottenuti sono già nel repository.
const { chromium } = require('playwright');
const fs = require('fs'), path = require('path');
const root = path.join(__dirname, '..', '..'), out = path.join(root, 'target', 'grafica');
const icon = fs.readFileSync(path.join(root, 'assets/icon/lanusb-master.svg'), 'utf8');
// Modellino (reso in grande da modelli.py) con il centro in x, y e lato s.
const m = (n, x, y, s) => `<image x="${x - s / 2}" y="${y - s / 2}" width="${s}" height="${s}" href="data:image/png;base64,${fs.readFileSync(path.join(out, 'm3', n + '-grande.png')).toString('base64')}"/>`;
const ok = (x, y, r) => `<circle cx="${x}" cy="${y}" r="${r}" fill="#22b866" stroke="#fff" stroke-width="4"/><path d="M${x - r * 0.45} ${y}l${r * 0.33} ${r * 0.36} ${r * 0.6}-${r * 0.7}" fill="none" stroke="#fff" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/>`;
const bg = 'background:radial-gradient(120% 70% at 80% 8%,#2f8fe0 0,#0067C0 45%,#003f7d 100%)';
const waves = '<g fill="none" stroke="#fff" stroke-opacity=".10" stroke-width="2">' + [60, 105, 150, 195, 240, 285].map((r) => `<circle cx="250" cy="90" r="${r}"/>`).join('') + '</g>';
const alone = '<defs><radialGradient id="al"><stop offset="0" stop-color="#fff" stop-opacity=".42"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></radialGradient></defs>';
const font = "font-family:'Segoe UI','Noto Sans','DejaVu Sans',sans-serif";
// Colonna della prima e dell'ultima pagina (164×314, doppia).
const side = (fatto) => `<div style="width:328px;height:628px;position:relative;overflow:hidden;${bg}"><svg width="328" height="628" style="position:absolute;inset:0">${waves}${alone}<circle cx="176" cy="330" r="165" fill="url(#al)"/>${m('laptop', 176, 330, 330)}${fatto ? ok(258, 250, 30) : ''}</svg>
  <div style="position:absolute;left:34px;top:44px;width:104px;height:104px;border-radius:24px;box-shadow:0 14px 34px rgba(0,0,0,.35)">${icon.replace('width="64" height="64"', 'width="104" height="104"')}</div>
  <div style="position:absolute;left:34px;bottom:34px;color:#fff;${font}"><div style="font-size:40px;font-weight:700">LanUSB</div><div style="font-size:16px;opacity:.85;margin-top:4px">USB · LAN</div></div></div>`;
// Testata delle altre pagine (150×57, doppia).
const head = `<div style="width:300px;height:114px;position:relative;overflow:hidden;background:#fff"><svg width="300" height="114" style="position:absolute"><path d="M0 57H176" stroke="#0067C0" stroke-width="5"/><rect x="110" y="41" width="40" height="32" rx="6" fill="#0067C0"/><path d="M150 48h18v18h-18z" fill="none" stroke="#0067C0" stroke-width="5"/></svg><div style="position:absolute;right:12px;top:9px">${icon.replace('width="64" height="64"', 'width="96" height="96"')}</div></div>`;
// Schede della scelta «Come userai questo PC?».
const line = (d) => `<path d="${d}" fill="none" stroke="#1677ff" stroke-width="6" stroke-linecap="round"/>`;
const onde = (x, y, k) => `<g fill="none" stroke="#1677ff" stroke-width="6" stroke-linecap="round">${[1, 2, 3].slice(0, k || 3).map((i) => `<path d="M${x - 12 * i} ${y - 9 * i}q${12 * i} ${-11 * i} ${24 * i} 0" stroke-opacity="${1.15 - i * 0.25}"/>`).join('')}<circle cx="${x}" cy="${y + 2}" r="4" fill="#1677ff" stroke="none"/></g>`;
const card = (body) => `<div style="width:282px;height:214px;background:#fff"><svg width="282" height="214"><rect x="2" y="2" width="278" height="210" rx="16" fill="#F4F8FC" stroke="#9FC4E8" stroke-width="3"/>${body}</svg></div>`;
const pages = {
  lato: [328, 628, side(false)], fine: [328, 628, side(true)], testata: [300, 114, head],
  client: [282, 214, card(onde(66, 84) + m('laptop', 168, 116, 206))],
  server: [282, 214, card(line('M104 118C122 118 122 128 140 128') + m('dnp', 70, 106, 140) + m('laptop', 196, 112, 170))],
  entrambi: [282, 214, card(onde(222, 48, 2) + line('M92 74C116 74 112 122 138 126') + line('M92 158C116 158 116 134 138 130') + m('webcam', 56, 62, 104) + m('scanner', 56, 152, 112) + m('laptop', 200, 134, 164))],
  icona: [1024, 1024, `<div style="padding:60px;width:904px;height:904px">${icon.replace('width="64" height="64"', 'width="904" height="904"')}</div>`],
  mac: [1240, 840, `<div style="width:1240px;height:840px;position:relative"><svg width="1240" height="840" style="position:absolute;inset:0">${m('laptop', 210, 640, 380)}</svg></div>`],
};
(async () => {
  fs.mkdirSync(out, { recursive: true });
  const b = await chromium.launch(), p = await b.newPage();
  await p.setContent('<body style="margin:0"></body>');
  for (const [n, [w, h, html]] of Object.entries(pages)) {
    await p.setViewportSize({ width: w, height: h });
    await p.evaluate((t) => { document.body.innerHTML = t; document.body.style.background = 'transparent'; }, html);
    await p.screenshot({ path: path.join(out, n + '.png'), omitBackground: true });
  }
  await b.close();
})();
