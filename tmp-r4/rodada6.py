VK = {'ctrl': 0x11, 'shift': 0x10, 'Next': 0x22, 'Prior': 0x21, 'Home': 0x24, 'End': 0x23, 'BackSpace': 0x08, 'Return': 0x0d, 'Escape': 0x1b, 'Tab': 0x09}
EXT = ('Next', 'Prior', 'Home', 'End')
def combo(keys, wait=.6):
    if WIN:
        ks = keys.split('+'); vs = [(VK.get(k) or ord(k.upper()), 1 if k in EXT else 0) for k in ks]
        for v, f in vs: u.keybd_event(v, 0, f, 0); time.sleep(.02)
        for v, f in reversed(vs): u.keybd_event(v, 0, f | 2, 0); time.sleep(.02)
    else: subprocess.run(['xdotool', 'key', keys])
    time.sleep(wait)
def wheel(n):
    if WIN:
        r = (ctypes.c_long * 4)(); u.GetWindowRect(o.h, r); u.SetCursorPos(r[0] + 700, r[1] + 450); time.sleep(.2)
        for _ in range(n): u.mouse_event(0x800, 0, 0, ctypes.c_ulong(0xffffffff & -120), 0); time.sleep(.04)
    else: subprocess.run(['xdotool', 'mousemove', '700', '450'] + ['click', '5'] * n)
    time.sleep(1)
F = repo / 'grande.txt'; base = F.read_text(encoding='utf8')
def disk(): combo('ctrl+s', 1); return F.read_text(encoding='utf8')
def openf(name): combo('ctrl+p', 1); o.typed(name); time.sleep(.5); combo('Return', 2)
o.front()
section('desfazer'); openf('grande'); o.typed('abc def '); t = disk(); ok('escreveu', t.startswith('abc def linha 1\n'), t[:40]); o.shot('1-escrito')
combo('ctrl+z'); t = disk(); ok('desfaz uma palavra', t.startswith('abc linha 1\n'), t[:40])
combo('ctrl+z'); ok('desfaz tudo', disk() == base); combo('ctrl+shift+z'); combo('ctrl+y'); t = disk(); ok('refaz', t.startswith('abc def linha 1\n'), t[:40]); combo('ctrl+z'); combo('ctrl+z'); ok('de volta ao original', disk() == base)
section('paginas'); combo('Next'); combo('Next'); combo('BackSpace'); t = disk(); n = next((i for i, (a, b) in enumerate(zip(t.split('\n'), base.split('\n'))) if a != b), None); ok('duas paginas, e nao o fim', n and 30 < n < 120, n); o.shot('2-duas-paginas'); combo('ctrl+z'); ok('apagar a quebra volta', disk() == base)
section('rolagem'); wheel(30); o.shot('3-rolado'); combo('ctrl+k', 1); o.typed('orq'); o.shot('4-paleta'); combo('Escape'); combo('Escape', 1); o.shot('5-depois-da-paleta')
o.cmd('OpenSettings'); combo('Escape', 1); o.shot('6-depois-das-configuracoes'); openf('nota'); combo('ctrl+Tab', 1.5); o.shot('7-volta-da-aba')
section('terminal'); call('focus', terminal=shell); time.sleep(1); o.front(); o.typed('git checkout outra'); combo('Return', 4); o.shot('8-ramo'); ok('ramo mudou', g('branch', '--show-current').strip() == 'outra', g('branch'))
o.typed('git log'); combo('Return', 2)
for _ in range(5): o.typed('echo oi'); combo('Return', 1)
o.typed('ping localhost' if WIN else 'seq 60'); combo('Return', 6)
for _ in range(4): o.typed('echo oi'); combo('Return', 1)
o.shot('9-comando-fixo')
section('git'); o.cmd('OpenGitArea'); time.sleep(1); o.shot('10-git')
section('compositor'); call('focus', terminal=shell); time.sleep(1); o.front(); combo('ctrl+shift+i', 1); o.typed('um dois tres'); combo('ctrl+z'); o.shot('11-compositor')
