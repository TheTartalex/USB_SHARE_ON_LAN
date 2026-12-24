"""Sito di LanUSB (GitHub Pages, cartella docs): python3 packaging/sito/crea.py"""
import json, pathlib, re
from testi import BASE, DEV, FIND, REL, T

DOCS = pathlib.Path(__file__).resolve().parents[2] / 'docs'
RAW = 'https://raw.githubusercontent.com/TheTartalex/USB_SHARE_ON_LAN/main/scripts/install.sh'

# Cosa mostrano gli schermi degli altri PC, per ogni dispositivo.
SHOW = {
 'print': '<path d="M22 20h104v62H22z" fill="#9fd0ff"/><circle cx="104" cy="35" r="8" fill="#ffc83d"/><path d="M22 82V66l28-22 26 24 16-12 34 26z" fill="#2f6fb5"/><path d="M22 82V72l28-28 14 38z" fill="#1c5597"/>',
 'cam': '<path d="M22 20h104v62H22z" fill="#12386b"/><circle cx="74" cy="44" r="13" fill="#ffd9b0"/><path d="M48 82c0-32 52-32 52 0z" fill="#ffc83d"/><circle class="rec" cx="115" cy="29" r="4" fill="#ff5a4e"/>',
 'scan': '<path d="M46 16h56v70H46z" fill="#fff" stroke="#9db9d8" stroke-width="2"/><path d="M54 28h40M54 38h40M54 48h28M54 58h40M54 68h22" stroke="#2f6fb5" stroke-width="4"/>',
 'disk': '<path d="M22 28h32l6 7h26v32H22z" fill="#ffc83d"/><path d="M22 42h64v25H22z" fill="#ffd97a"/><path d="M96 28h26v32H96z" fill="#9fd0ff"/><path d="m96 60 10-14 7 8 5-5 4 11z" fill="#2f6fb5"/><path d="M22 76h64M96 68h26M96 76h18" stroke="#9db9d8" stroke-width="4"/>',
}


def laptop(x, y, first):
    screens = ''.join(f'<g class="s{" is" if k == first else ""}" data-s="{k}">{v}</g>' for k, v in SHOW.items())
    return (f'<g transform="translate({x} {y}) scale(.9)"><path d="M-14 104h176l14 14H-28z" fill="#cfe0f3"/><path d="M-28 118h204v5H-28z" fill="#8fb0d4"/>'
            f'<rect width="148" height="104" rx="7" fill="#0a2547"/><rect x="7" y="7" width="134" height="88" rx="3" fill="#eef5fd"/>{screens}</g>')


CABLE = {'print': 'M196 396c40 0 34-62 88-62', 'scan': 'M190 262c50 0 40 48 94 48', 'cam': 'M118 142c0 60 90 8 122 60 26 44 8 84 44 84', 'disk': 'M262 442c-10-42 0-84 22-84'}
OUT = ['M388 300c56 0 44-150 106-192', 'M388 322c60 0 80-28 166-78', 'M388 344c60 0 50 84 106 44']
THING = {
 'cam': (118, 92, '<path d="M-26 62h52l8 10h-68z" fill="#cbdcef"/><path d="M-6 38H6v26H-6z" fill="#8fb0d4"/><circle r="44" fill="#f4f8fd"/><path d="M-44 0a44 44 0 0 0 58 41.500A50 50 0 0 1-22-38 44 44 0 0 0-44 0z" fill="#cbdcef"/><circle r="26" fill="#0a2547"/><circle r="14" fill="#2f6fb5"/><circle cx="-6" cy="-6" r="5" fill="#d7ebff"/><circle class="rec" cx="30" cy="-24" r="4" fill="#ff5a4e"/>'),
 'scan': (14, 222, '<path d="M8 34h170l8 24H0z" fill="#cbdcef"/><path d="M0 58h186v22H0z" fill="#f4f8fd"/><path d="M12 34 28-8h150v42z" fill="#0a2547"/><path d="M26 27 36 0h134v27z" fill="#2f6fb5"/><path class="lamp" d="M10 46h14" stroke="#ffc83d" stroke-width="7" stroke-linecap="round" opacity="0"/><path d="M126 66h34v6h-34z" fill="#38b36a"/>'),
 'print': (24, 330, '<path d="M0 30Q0 18 12 18h148q12 0 12 12v92H0z" fill="#f4f8fd"/><path d="M0 30Q0 18 12 18h22v104H0z" fill="#cbdcef"/><g class="sheet"><path d="M50 46h102l10 40H40z" fill="#fff"/><path d="M56 50h90l7 31H49z" fill="#9fd0ff"/><path d="m50 81 32-22 22 13 16-10 33 19z" fill="#2f6fb5"/><circle cx="136" cy="57" r="4" fill="#ffc83d"/></g><path d="M42 40h118v12H42z" fill="#0a2547"/><circle cx="148" cy="30" r="4" fill="#38b36a"/>'),
 'disk': (228, 440, '<path d="M0 0h66v24H0z" fill="#ffc83d"/><path d="M66 4h20v16H66z" fill="#e8f1fb"/><path d="M72 8h8v3h-8zM72 14h8v3h-8z" fill="#0a2547"/><path d="M0 16h66v8H0z" fill="#dda21f"/><path d="M-10-14h110v50H-10z" fill="none" pointer-events="all"/>'),
}


def scene(t):
    p = lambda d, c='': f'<path d="{d}"{c}/>'
    things = ''.join(f'<g transform="translate({x} {y})"><g class="dv" data-d="{k}">{g}</g></g>' for k, (x, y, g) in THING.items())
    pulse = lambda d, k: f'<path class="pu" data-d="{k}" pathLength="100" d="{d}"/>'
    return f'''<svg class="scene" viewBox="0 0 760 468" role="img" aria-label="{t['sc']}">
<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#2a75c2"/><stop offset="1" stop-color="#175ba6"/></linearGradient></defs>
<path d="M60 460V150C60 74 122 40 214 52c88 12 122-34 226-34 176 0 320 92 320 268v174z" fill="url(#g)"/>
<path d="M-900 452h3400v60H-900z" fill="#07305f"/><path d="M-900 452h3400v7H-900z" fill="#3d86cf"/>
<g class="wire"><g stroke="#ffc83d">{''.join(map(p, CABLE.values()))}</g><g stroke="#fff">{''.join(map(p, OUT))}</g>
<g class="in-p">{''.join(pulse(d, k) for k, d in CABLE.items())}</g><g class="out-p">{''.join(pulse(d, '*') for d in OUT)}</g></g>
<path d="M284 232h104v220H284z" fill="#e8f1fb"/><path d="M284 232h30v220h-30z" fill="#c2d6ec"/><path d="M326 250h50v10h-50zM326 268h50v10h-50z" fill="#8fb0d4"/><circle class="led" cx="351" cy="424" r="8" fill="#0b4f9e"/>
<path d="M284 280h16v12h-16zM284 304h16v12h-16zM284 328h16v12h-16zM284 352h16v12h-16zM374 294h14v12h-14zM374 316h14v12h-14zM374 338h14v12h-14z" fill="#0a2547"/>
{things}{laptop(506, 54, 'print')}{laptop(560, 196, 'cam')}{laptop(500, 341, 'scan')}</svg>'''


PC = '<path d="M-32-24h64v42h-64z" fill="#0a2547"/><path class="on" d="M-27-19h54v32h-54z"/><path d="M-42 22h84l5 7h-94z" fill="{c}"/>'


def way(kind):
    """Un dispositivo che passa di mano, oppure lo stesso per tutti."""
    c = '#8a6500' if kind == 'fis' else '#8fbdec'
    pcs = ''.join(f'<g transform="translate({70 + i * 140} 128)"><g class="pc p{i}">{PC.format(c=c)}</g></g>' for i in range(3))
    wires = ''.join(f'<path pathLength="100" class="w w{i}" d="M210 44C210 82 {70 + i * 140} 58 {70 + i * 140} 100"/>' for i in range(3))
    return f'''<svg class="way {kind}" viewBox="0 0 420 166" aria-hidden="true">{wires}<g class="src"><rect x="178" y="8" width="64" height="38" rx="8" fill="#fff"/><path d="M192 20h36M192 32h22" stroke="#0b4f9e" stroke-width="5" stroke-linecap="round"/></g>{pcs}</svg>'''


CHECK = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m5 12.500 4.500 4.500L19 7.500"/></svg>'


def cell(t, v, h):
    s = v if isinstance(v, str) else (f'<span class="yes">{CHECK}{t["yes"]}</span>' if v else f'<span class="no">{t["no"]}</span>')
    return f'<td data-l="{h}">{s}</td>'


def page(t):
    r, e, l = t['root'], t['desc'], t['lang']
    i = 0 if l == 'it' else 1
    ld = json.dumps({'@context': 'https://schema.org', '@graph': [
        {'@type': 'SoftwareApplication', 'name': 'LanUSB', 'alternateName': 'USB_SHARE_ON_LAN', 'applicationCategory': 'UtilitiesApplication', 'operatingSystem': 'Windows 10, Windows 11, Debian 13, macOS', 'description': e, 'url': t['url'], 'downloadUrl': REL, 'image': BASE + 'sito/anteprima.png', 'inLanguage': l},
        {'@type': 'FAQPage', 'inLanguage': l, 'mainEntity': [{'@type': 'Question', 'name': a, 'acceptedAnswer': {'@type': 'Answer', 'text': re.sub('<[^>]+>', '', b)}} for a, b in t['faq']]}]}, ensure_ascii=False)
    tag = lambda n: ' ' + t['new'] if n else ''
    ul = lambda items: '<ul class="ok">' + ''.join(f'<li>{CHECK}<span>{x}{tag(n)}</span></li>' for x, n in items) + '</ul>'
    alt = ''.join(f'<link rel="alternate" hreflang="{h}" href="{u}">\n' for h, u in (('it', BASE), ('en', BASE + 'en/'), ('x-default', BASE + 'en/')))
    lang = f'<a href="{t["other"][0]}" hreflang="{t["other"][2]}" lang="{t["other"][2]}">{t["other"][1]}</a>'
    nav = ''.join(f'<a href="#{a}">{b}</a>' for a, b in t['nav'])
    dl = lambda k, extra='': (f'<div data-os="{k}"><h3>{t[k][0]}<span class="yours">{t["yours"]}</span></h3><div class="files"><p>' + ''.join(f'<a href="{REL}" data-file="{x}">{n}</a>' for n, x in t[k][1]) + f'</p><p class="note">{t[k][2]}</p>{extra}</div></div>')
    cmd = f'<div class="cmd"><code tabindex="0">curl -fsSL {RAW} | sudo sh</code><button type="button" data-copy="{t["copy"][0]}" data-done="{t["copy"][1]}">{t["copy"][0]}</button></div>'
    labels = json.dumps(t['b'], ensure_ascii=False).replace('"', '&quot;')
    way_ = lambda k, m: f'<section class="band {k}"><div><h3>{m[0]}</h3>{way(k)}<h4>{m[1]}</h4><p>{m[2]}</p><p class="os">{m[3]}</p></div></section>'
    return f'''<!DOCTYPE html>
<html lang="{l}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<title>{t['title']}</title>
<meta name="description" content="{e}">
<link rel="canonical" href="{t['url']}">
{alt}<meta property="og:type" content="website">
<meta property="og:site_name" content="LanUSB">
<meta property="og:title" content="{t['title']}">
<meta property="og:description" content="{e}">
<meta property="og:url" content="{t['url']}">
<meta property="og:image" content="{BASE}sito/anteprima.png">
<meta name="twitter:card" content="summary_large_image">
<meta name="theme-color" content="#0b4f9e">
<link rel="icon" href="{r}sito/icona.svg" type="image/svg+xml">
<link rel="preload" href="{r}sito/red-hat-display.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="{r}sito/sito.css">
<script type="application/ld+json">{ld}</script>
</head>
<body>
<a class="skip" href="#contenuto">{t['skip']}</a>
<header class="blue"><div class="in">
<a class="logo" href="./"><img src="{r}sito/icona.svg" width="34" height="34" alt="">LanUSB</a>
<nav>{nav}{lang}</nav>
<details class="menu"><summary>{t['menu']}</summary><div>{nav}{lang}</div></details>
</div></header>
<main id="contenuto">
<section class="band hero blue"><div class="in">
<div class="txt"><h1>{t['h1']}</h1><p>{t['sub']}</p>
<div class="go"><a class="btn" id="get" href="{REL}" data-file="-x64.exe" data-labels="{labels}" data-share="{t['share']}" data-shared="{t['shared']}">{t['b']['win']}</a><a class="btn line" href="#scarica">{t['b2']}</a></div>
<p class="ver" data-text="{t['vert']}">{t['ver']}</p></div>
{scene(t)}
</div></section>
<div class="floor"><div class="in"><p id="try">{t['try_']}</p><div class="pick" role="group" aria-labelledby="try">{''.join(f'<button type="button" data-d="{k}" data-say="{s}">{n}</button>' for k, n, s in t['demo'])}</div><p class="say" id="say">{t['demo'][0][2]}</p></div></div>

<h2 class="hid">{t['m']}</h2>
<div class="ways">{way_('fis', t['m1'])}{way_('aut', t['m2'])}</div>

<section class="band" id="dispositivi"><div class="in">
<h2>{t['d']}</h2><p class="lead">{t['dl_']}</p>
<ul class="dev">
{chr(10).join(f'<li><span class="m3" data-m="{d[0]}"><img src="{r}sito/m3/{d[0]}.webp" width="200" height="200" loading="lazy" alt="" draggable="false"></span><h3>{d[1 + i][0]}</h3><p>{d[1 + i][1]}</p></li>' for d in DEV)}
</ul>
<div class="find" id="find"><h3>{t['fd']['h']}</h3>
<label><span>{t['fd']['p']}</span><input type="search" id="q" aria-label="{t['fd']['l']}" placeholder="{t['fd']['e']}" autocomplete="off" spellcheck="false" enterkeyhint="search"></label>
<ul>
{chr(10).join(f'<li data-k="{d[1 + i][2]}"><b class="{d[0]}">{t["fd"][d[0]]}</b><div><strong>{d[1 + i][0]}</strong><p>{d[1 + i][1]}</p></div></li>' for d in FIND)}
</ul>
<p class="none" role="status" hidden>{t['fd']['none']}</p><button type="button" class="btn line all" hidden>{t['fd']['all']}</button></div>
</div></section>

<section class="band blue" id="funzioni"><div class="in">
<h2>{t['f']}</h2><p class="lead later">{t['fl']}</p>
<div class="tabs" role="tablist" aria-label="{t['f']}">{''.join(f'<button type="button" role="tab" id="t-{k}" aria-controls="p-{k}">{n}</button>' for k, n, *_ in t['tabs'])}</div>
<div class="panels">
{chr(10).join(f'<div class="panel" id="p-{k}" role="tabpanel" aria-labelledby="t-{k}"><div><h3>{h}</h3>{ul(items)}</div><img class="shot" src="{r}sito/{img}-{l}.webp" width="1440" height="968" loading="lazy" alt="{a}"></div>' for k, n, img, a, h, items in t['tabs'])}
</div>
</div></section>

<section class="band" id="telefono"><div class="in side">
<div><h2>{t['p']}</h2><p>{t['pp']}</p>{ul(t['pl'])}</div>
<div class="phones">{''.join(f'<img src="{r}sito/tel-{n}-{l}.webp" width="480" height="{h}" loading="lazy" alt="{a}">' for n, h, a in zip((1, 2, 3), PH[l], t['pa']))}</div>
</div></section>

<section class="band tint" id="compatibile"><div class="in">
<h2>{t['c']}</h2>
<table><thead><tr>{''.join(f'<th scope="col">{x}</th>' if x else '<td></td>' for x in t['ch'])}</tr></thead><tbody>
{chr(10).join(f'<tr><th scope="row">{row[0]}</th>' + ''.join(cell(t, v, h) for v, h in zip(row[1:], t['ch'][1:])) + '</tr>' for row in t['cr'])}
</tbody></table>
<h2 class="again">{t['s']}</h2>
<div class="three">{''.join(f'<div><h3>{a}</h3><p>{b}</p></div>' for a, b in t['sl'])}</div>
</div></section>

<section class="band" id="domande"><div class="in side q">
<h2>{t['q']}</h2>
<div class="faq">
{chr(10).join(f'<details{" open" if n == 0 else ""}><summary>{a}</summary><p>{b}</p></details>' for n, (a, b) in enumerate(t['faq']))}
</div>
</div></section>

<section class="band blue" id="scarica"><div class="in">
<h2>{t['dl']}</h2><p class="lead">{t['dll']}</p>
<div class="dl">{dl('win')}{dl('deb', cmd)}{dl('mac')}</div>
</div></section>
</main>
<footer><div class="in">{''.join(f'<a href="{u}">{n}</a>' for n, u in t['ft'])}{lang}<p>{t['fn']}</p></div></footer>
<script src="{r}sito/sito.js" defer></script>
</body>
</html>
'''


PH = {'it': (817, 976, 817), 'en': (817, 817, 817)}           # altezze delle schermate dei telefoni
if __name__ == '__main__':
    (DOCS / 'index.html').write_text(page(T['it']), encoding='utf-8')
    (DOCS / 'en/index.html').write_text(page(T['en']), encoding='utf-8')
    for l, t in T.items():
        print(l, 'titolo', len(t['title']), 'descrizione', len(t['desc']))
