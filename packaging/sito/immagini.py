"""Schermate e modellini del sito: python3 packaging/sito/immagini.py [cartella con le schermate inglesi]"""
import pathlib, shutil, sys
from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parents[2]
IMG, OUT, M3 = ROOT / 'docs/img', ROOT / 'docs/sito', ROOT / 'crates/lanusb/gui/m3'
PC = {'stampa': 'pc-stampa-foto', 'scatto': 'pc-scatto', 'live': 'pc-live', 'appunti': 'pc-appunti', 'galleria': 'pc-galleria'}
# (schermata, colonne del telefono, righe) nelle immagini delle guide
TEL = {1: ('telefono-documento', (30, 771), (30, 1291)), 2: ('telefoni', (1330, 1950), (30, 1291)), 3: ('telefono-cliente', (726, 1372), (40, 1139))}


def pc(src, name):
    im = Image.open(src).convert('RGB')
    im.resize((1440, round(im.height * 1440 / im.width)), Image.LANCZOS).save(OUT / f'{name}.webp', quality=82, method=6)


def tel(im, name):
    im = im.resize((480, round(im.height * 480 / im.width)), Image.LANCZOS)
    im.save(OUT / f'{name}.webp', quality=82, method=6)
    print(name, im.size)


for k, f in PC.items():
    pc(IMG / f'{f}.png', f'{k}-it')
for n, (f, x, y) in TEL.items():
    tel(Image.open(IMG / f'{f}.png').convert('RGB').crop((x[0], y[0], x[1], y[1])), f'tel-{n}-it')
if len(sys.argv) > 1:
    d = pathlib.Path(sys.argv[1])
    for k in PC:
        if (d / f'{k}.png').exists(): pc(d / f'{k}.png', f'{k}-en')
    for n in TEL:
        if (d / f'tel-{n}.png').exists(): tel(Image.open(d / f'tel-{n}.png').convert('RGB'), f'tel-{n}-en')
(OUT / 'm3').mkdir(exist_ok=True)
sys.path.insert(0, str(ROOT / 'packaging/sito'))
from testi import DEV
for m, *_ in DEV:
    for s in ('', '-giro'): shutil.copy(M3 / f'{m}{s}.webp', OUT / 'm3')
