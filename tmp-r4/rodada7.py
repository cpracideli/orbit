VK = {'ctrl': 0x11, 'shift': 0x10, 'Next': 0x22, 'Prior': 0x21, 'Home': 0x24, 'End': 0x23, 'BackSpace': 0x08, 'Return': 0x0d, 'Escape': 0x1b, 'Tab': 0x09}
EXT = ('Next', 'Prior', 'Home', 'End')
def combo(keys, wait=.6):
    if WIN:
        ks = keys.split('+'); vs = [(VK.get(k) or ord(k.upper()), 1 if k in EXT else 0) for k in ks]
        for v, f in vs: u.keybd_event(v, 0, f, 0); time.sleep(.02)
        for v, f in reversed(vs): u.keybd_event(v, 0, f | 2, 0); time.sleep(.02)
    else: subprocess.run(['xdotool', 'key', keys])
    time.sleep(wait)
def right(x, y):
    if WIN:
        r = (ctypes.c_long * 4)(); u.GetWindowRect(o.h, r); u.SetCursorPos(r[0] + x, r[1] + y); time.sleep(.2); u.mouse_event(8, 0, 0, 0, 0); u.mouse_event(16, 0, 0, 0, 0)
    else: subprocess.run(['xdotool', 'mousemove', str(x), str(y), 'click', '3'])
    time.sleep(.8)
def openf(name): combo('ctrl+p', 1); o.typed(name); time.sleep(.5); combo('Return', 2)
def clip():
    if WIN: return subprocess.run(['powershell', '-NoProfile', '-Command', '[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Clipboard -Raw'], capture_output=True, text=True, encoding='utf8').stdout.strip()
    return subprocess.run(['xclip', '-o', '-selection', 'clipboard'], capture_output=True, text=True).stdout
S, N = repo / 'src', repo / 'fonte'
o.front(); section('menu'); o.cmd('ToggleExplorer'); o.click(90, 104); openf('codigo'); o.typed('abc '); right(90, 104); o.shot('1-menu')
o.click(150, 104 + 148); ok('caminho copiado', clip() == str(S), clip())
right(90, 104); o.click(150, 104 + 211); o.shot('2-renomear'); combo('ctrl+a'); o.typed('fonte'); combo('Return', 1.5); o.shot('3-renomeada'); ok('pasta renomeada', N.exists() and not S.exists())
combo('ctrl+s', 1); ok('nao salvo acompanha a pasta', (N / 'codigo.txt').read_text().startswith('abc um') if (N / 'codigo.txt').exists() else False)
o.click(900, 500); o.typed(' fim'); right(90, 104); o.click(150, 104 + 239); o.shot('4-confirma'); combo('Return'); ok('Enter nao apaga', N.exists()); o.click(782, 281, 3); o.shot('5-apagada'); ok('foi para a lixeira', not N.exists())
if WIN: print('lixeira', ascii(subprocess.run(['powershell', '-NoProfile', '-Command', "(New-Object -ComObject Shell.Application).Namespace(10).Items() | % { $_.Name }"], capture_output=True, text=True).stdout))
o.click(900, 500); combo('ctrl+s', 1.5); ok('salvar cria de novo', (N / 'codigo.txt').exists() and 'fim' in (N / 'codigo.txt').read_text()); o.shot('6-de-volta')
section('conflito'); o.cmd('ToggleExplorer'); openf('texto'); T = repo / 'texto.txt'; o.typed('eu '); T.write_text(base.replace('linha 20\n', 'linha 20 do agente\n'), encoding='utf8', newline=''); time.sleep(3); o.shot('7-aviso')
o.click(1207, 102); combo('ctrl+s', 1); t = T.read_text(encoding='utf8'); ok('juntou', t.startswith('eu linha 1\n') and 'linha 20 do agente' in t, t[:60]); o.shot('8-juntas')
o.typed('ja '); T.write_text(t.replace('eu linha 1', 'agente linha 1'), encoding='utf8', newline=''); time.sleep(3); o.click(1207, 102); o.shot('9-mesma-linha'); o.click(978, 102); o.shot('10-do-disco'); combo('ctrl+z'); o.shot('11-desfeito')
section('abas'); call('focus', terminal=shell); time.sleep(1); o.front(); o.typed('whoami'); combo('Return', 3); o.shot('12-comando'); o.typed('cd fonte'); combo('Return', 3); o.shot('13-pasta'); o.typed('git status'); combo('Return', 3); o.cmd('ToggleSidebar'); o.shot('14-comando-e-pasta')
