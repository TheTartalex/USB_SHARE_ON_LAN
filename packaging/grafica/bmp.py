"""PNG di crea.js → BMP a 24 bit per NSIS e sfondo del pacchetto Mac."""
from pathlib import Path
from PIL import Image

root = Path(__file__).resolve().parents[2]
src = root / "target" / "grafica"
for name in ("lato", "fine", "testata", "client", "server", "entrambi"):
    im = Image.open(src / f"{name}.png").convert("RGBA")
    flat = Image.new("RGB", im.size, "white")
    flat.paste(im, mask=im.getchannel("A"))
    # 256 colori: un quarto del peso, l'occhio non se ne accorge.
    flat.quantize(256, dither=Image.Dither.FLOYDSTEINBERG).save(root / "packaging/windows/img" / f"{name}.bmp")
(root / "packaging/macos/img").mkdir(exist_ok=True)
Image.open(src / "mac.png").save(root / "packaging/macos/img/sfondo.png", optimize=True)
Image.open(src / "icona.png").save(root / "packaging/macos/img/icona.png", optimize=True)
