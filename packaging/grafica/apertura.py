"""Apertura di LanUSB: mette in index.html la stessa illustrazione del sito
(docs/index.html), con cavi, Wi-Fi e schermi pronti da animare (style.css e
splashEnd in app.js). Le scritte sono tracciati: niente carattere da caricare.

Uso: python3 packaging/grafica/apertura.py   (servono fonttools, brotli e uharfbuzz)
"""
import io, pathlib, re
import uharfbuzz as hb
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

R = pathlib.Path(__file__).resolve().parents[2]


def text(s, x, y, size, weight):
    # Con le spaziature tra coppie di lettere, come le scrive il browser.
    f = instantiateVariableFont(TTFont(R / 'docs/sito/red-hat-display.woff2'), {'wght': weight})
    f.flavor = None
    raw = io.BytesIO()
    f.save(raw)
    hf, buf = hb.Font(hb.Face(raw.getvalue())), hb.Buffer()
    buf.add_str(s)
    buf.guess_segment_properties()
    hb.shape(hf, buf)
    g, order, k = f.getGlyphSet(), f.getGlyphOrder(), size / f['head'].unitsPerEm
    out = SVGPathPen(g, ntos=lambda v: f'{v:.1f}'.rstrip('0').rstrip('.'))
    for i, q in zip(buf.glyph_infos, buf.glyph_positions):
        g[order[i.codepoint]].draw(TransformPen(out, (k, 0, 0, -k, x + q.x_offset * k, y)))
        x += q.x_advance * k
    return out.getCommands()


def lines(rows, cls):
    return f'<path class="{cls}" d="' + ''.join(text(t, 60, 314 + 43.2 * i, 36, 500) for i, t in enumerate(rows)) + '"/>'


site = (R / 'docs/index.html').read_text(encoding='utf-8')
scene = re.search(r'<svg class="scene"[\s\S]*?</svg>', site).group(0)
grp = re.findall(r'<g transform="translate\([^)]*\)(?: scale\(0\.9\))?">.*?</g>', scene)
printer, scanner, webcam, stick, pc1, pc2, pc3 = grp
off = '<path class="sp-off {}" d="M7 7h134v88H7z"/></g>'
pc1 = pc1[:-4] + off.format('o1')
pc2 = pc2[:-4] + off.format('o2')
pc3 = pc3[:pc3.index('<path d="M46 16')] + '<rect id="sp-view" x="7" y="7" width="134" height="88"/>' + off.format('o3')

cable = lambda n, d: f'<path class="c{n}" pathLength="100" d="{d}"/>'
usb = [cable(1, 'M118 142c0 60 90 8 122 60 26 44 8 84 44 84h6'), cable(2, 'M190 262c50 0 40 48 94 48h6'),
       cable(3, 'M196 396c40 0 34-62 88-62h6'), cable(4, 'M262 442c-10-42 0-84 22-84h6')]
lan = [cable(5, 'M388 322c60 0 80-28 166-78'), cable(6, 'M388 344c60 0 50 84 106 44')]
wifi = lambda x, y, c: f'<g class="sp-wifi {c}" transform="translate({x} {y})"><circle r="5"/><path d="M-11-11a16 16 0 0 1 22 0"/><path d="M-20-20a28 28 0 0 1 40 0"/><path d="M-29-29a41 41 0 0 1 58 0"/></g>'

icon = (R / 'docs/sito/icona.svg').read_text(encoding='utf-8')
icon = re.sub(r'<svg[^>]*>', '<svg x="60" y="70" width="80" height="80" viewBox="' + re.search(r'viewBox="([^"]+)"', icon).group(1) + '">', re.sub(r'<\?xml.*?\?>|<!--[\s\S]*?-->|<title>.*?</title>', '', icon), count=1).strip()

svg = f'''<svg viewBox="0 0 1200 630">
  <defs><linearGradient id="sp-g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#2a75c2"/><stop offset="1" stop-color="#175ba6"/></linearGradient></defs>
  {icon}
  <g fill="#fff"><path d="{text('LanUSB', 60, 246, 84, 700)}"/>{lines(['Dispositivi USB', 'condivisi in rete', 'Windows, Debian, Mac'], 'it')}{lines(['USB devices shared', 'over your LAN', 'Windows, Debian, Mac'], 'en')}</g>
  <g transform="translate(490 154) scale(.908)">
    <path d="M60 540V150C60 74 122 40 214 52c88 12 122-34 226-34 176 0 320 92 320 268v254z" fill="url(#sp-g)"/>
    <path d="M0 452h4000v2000H0z" fill="#07305f"/><path d="M0 452h4000v7H0z" fill="#3d86cf"/>
    <g class="sp-usb">{''.join(usb)}</g><g class="sp-usb plug">{''.join(usb)}</g>
    <g class="sp-lan">{''.join(lan)}</g><g class="sp-lan data">{''.join(lan)}</g>
    <path d="M284 232h104v220H284z" fill="#e8f1fb"/><path d="M284 232h30v220h-30z" fill="#c2d6ec"/><path d="M326 250h50v10h-50zM326 268h50v10h-50z" fill="#8fb0d4"/><circle cx="351" cy="424" r="8" fill="#0b4f9e"/>
<g fill="#0a2547"><path d="M284 280h16v12h-16zM284 304h16v12h-16zM284 328h16v12h-16zM284 352h16v12h-16z"/><path d="M374 294h14v12h-14zM374 316h14v12h-14zM374 338h14v12h-14z"/></g>
    <g class="sp-led"><path class="l1" d="M284 280h16v12h-16z"/><path class="l2" d="M284 304h16v12h-16z"/><path class="l3" d="M284 328h16v12h-16z"/><path class="l4" d="M284 352h16v12h-16z"/></g>
    {printer}{scanner}{webcam}{stick}
    {pc1}{pc2}{pc3}
    {wifi(351, 214, 'w1')}{wifi(452, 128, 'w2')}
  </g>
</svg>'''

p = R / 'crates/lanusb/gui/index.html'
h = p.read_text(encoding='utf-8')
h, n = re.subn(r'(<div class="splash" id="splash" aria-hidden="true">)[\s\S]*?</svg>\s*</div>', lambda m: m.group(1) + svg + '</div>', h, count=1) if '<svg viewBox="0 0 1200 630">' not in h else re.subn(r'(<div class="splash" id="splash" aria-hidden="true">)[\s\S]*?</svg></div>(?=\s*<div class="app">)', lambda m: m.group(1) + svg + '</div>', h, count=1)
assert n == 1
p.write_text(h, encoding='utf-8')
print(len(svg), 'caratteri')
