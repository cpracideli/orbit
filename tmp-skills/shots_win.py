import base64, io, pathlib, sys
from PIL import Image
for f in sorted(pathlib.Path(sys.argv[1]).glob('*.png')):
    im = Image.open(f).convert('RGB').crop((0, 0, 1280, 800)); b = io.BytesIO(); im.save(b, 'JPEG', quality=70)
    print('@@BEGIN', f.stem + '.jpg'); s = base64.b64encode(b.getvalue()).decode(); [print(s[i:i + 3000]) for i in range(0, len(s), 3000)]; print('@@END')
