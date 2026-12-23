import re
def clip():
    c = ['powershell', '-NoProfile', '-Command', '[Console]::OutputEncoding=[Text.Encoding]::UTF8;Get-Clipboard -Raw'] if WIN else ['xclip', '-selection', 'clipboard', '-o']
    try: return subprocess.run(c, capture_output=True, text=True, encoding='utf8', timeout=20).stdout or ''
    except Exception as e: return str(e)
def mv(x, y):
    if WIN: r = (ctypes.c_long * 4)(); u.GetWindowRect(o.h, r); u.SetCursorPos(r[0] + x, r[1] + y)
    else: subprocess.run(['xdotool', 'mousemove', str(x), str(y)])
    time.sleep(.06)
def btn(down): u.mouse_event(2 if down else 4, 0, 0, 0, 0) if WIN else subprocess.run(['xdotool', 'mousedown' if down else 'mouseup', '1']); time.sleep(.1)
def wheel(n):
    for _ in range(abs(n)): u.mouse_event(0x800, 0, 0, ctypes.c_ulong(120 if n > 0 else 0xFFFFFF88), 0) if WIN else subprocess.run(['xdotool', 'click', '4' if n > 0 else '5']); time.sleep(.08)
def copy():
    if WIN:
        for v in (0x11, 0x10, 0x43): u.keybd_event(v, 0, 0, 0)
        for v in (0x43, 0x10, 0x11): u.keybd_event(v, 0, 2, 0)
    else: subprocess.run(['xdotool', 'key', 'ctrl+shift+c'])
    time.sleep(1); return [int(n) for n in re.findall(r'linha (\d+)', clip())]
def drag(y1, hold=0, notches=0, shot=None):
    mv(1000, 640); btn(1)
    for k in range(1, 9): mv(1000 - 25 * k, 640 + (y1 - 640) * k // 8)
    if notches: wheel(notches)
    time.sleep(hold); shot and o.shot(shot); btn(0); time.sleep(.5)
good = lambda n, least: len(n) >= least and n == list(range(n[0], n[0] + len(n)))
repo.joinpath('linhas.js').write_text("for(let i=1;i<=400;i++)console.log('linha '+i)")
repo.joinpath('rato.js').write_text("const fs=require('fs');process.stdin.setRawMode(true);process.stdout.write('\\x1b[?1049h\\x1b[?1002h\\x1b[?1006h\\x1b[Hprograma com mouse');process.stdin.on('data',d=>{fs.appendFileSync('rato.txt',JSON.stringify(d.toString())+'\\n');if(d.includes('q')){process.stdout.write('\\x1b[?1002l\\x1b[?1006l\\x1b[?1049l');process.exit()}})")
call('focus', terminal=shell); o.front(); o.click(700, 300)
section('terminal comum'); o.typed('node linhas'); o.key('Return', 4)
drag(20, hold=2.5, shot='1-borda'); n = copy(); ok(f'arrastar acima da borda: {len(n)} linhas', good(n, 60), n[:9])
wheel(-60); drag(300, notches=15, shot='2-roda'); n = copy(); ok(f'roda durante a selecao: {len(n)} linhas', good(n, 45), n[:9])
wheel(-60)
section('programa que pediu o mouse'); o.typed('node rato'); o.key('Return', 3); drag(300); wheel(1); o.shot('3-rato'); time.sleep(1)
seen = repo.joinpath('rato.txt').read_text() if repo.joinpath('rato.txt').exists() else ''; print(ascii(seen[:300]))
ok('programa recebe clique, arrasto e soltar', '[<0;' in seen and '[<32;' in seen and re.search(r'\[<0;\d+;\d+m', seen), ascii(seen[:300])); ok('e a roda', '[<64;' in seen)
o.typed('q')
