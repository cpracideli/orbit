"""Prints small JPEG screenshots as base64: Actions artifacts cannot be downloaded from where this is read."""
import base64, io, pathlib, sys, textwrap
from PIL import Image
for f in sorted(pathlib.Path(sys.argv[1]).glob('*.png')):
    im = Image.open(f).convert('RGB').crop((0, 0, 1280, 800)); b = io.BytesIO(); im.save(b, 'JPEG', quality=55)
    print('SHOT', f.stem); print('\n'.join(textwrap.wrap(base64.b64encode(b.getvalue()).decode(), 4000))); print('ENDSHOT')
