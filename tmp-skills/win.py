"""Orbit on a real Windows desktop: skills screen, create, edit, delete. win.py <exe> <out>"""
import ctypes, json, os, pathlib, shutil, subprocess, sys, time, urllib.request, urllib.error
exe, out = os.path.abspath(sys.argv[1]), pathlib.Path(sys.argv[2]).resolve(); shutil.rmtree(out, ignore_errors=True); out.mkdir(parents=True)
base = pathlib.Path(os.environ['USERPROFILE']) / 'lab'; shutil.rmtree(base, ignore_errors=True); repo = base / 'Loja do João'; repo.mkdir(parents=True)
cfg = out / 'cfg'; cfg.mkdir(); fails = []
def ok(name, cond, extra=''): print(('ok   ' if cond else 'FAIL ') + name, '' if cond else ascii(extra)[:900], flush=True); cond or fails.append(name); return cond
(cfg / 'config.toml').write_text('api_access = "full"\nlanguage = "pt"\nglobal_hotkey = false\n', encoding='utf8')
def w(p, t): p.parent.mkdir(parents=True, exist_ok=True); p.write_bytes(t.encode('utf8')); return p
head = lambda n, d: f'---\r\nname: {n}\r\ndescription: {d}\r\ncampo-novo: {{a: 1}}  # nota\r\n---\r\n\r\nCorpo.\r\n'
claude = base / 'claude'
apagar = w(repo / '.claude/skills/apagar/SKILL.md', head('apagar', 'Pasta com outros arquivos')); w(apagar.parent / 'scripts/a.py', 'print()\r\n')
editar = w(claude / 'skills/editar/SKILL.md', head('editar', 'Do usuário, com CRLF'))
real = w(base / 'guardadas/juncao/SKILL.md', head('juncao', 'Junção do Windows')); print(subprocess.run(['cmd', '/c', 'mklink', '/J', str(claude / 'skills/juncao'), str(real.parent)], capture_output=True, text=True).stdout)
try: os.symlink(r'\\servidor-que-nao-existe\pasta', repo / '.claude/skills/rede', target_is_directory=True)
except OSError as e: print('sem symlink', e)
w(repo / '.mcp.json', json.dumps({'mcpServers': {'banco': {'command': 'cmd', 'args': ['/c', 'npx', 'x', '--token', 'SEGREDO123'], 'env': {'CHAVE': 'SEGREDO123'}}}}))
w(claude / '.claude.json', json.dumps({'projects': {str(repo).replace('\\', '/'): {'mcpServers': {'so-deste-projeto': {'command': 'node', 'args': ['x.js']}}}}}))
subprocess.run(['git', 'init', '-q', str(repo)])
env = dict(os.environ, ORBIT_CONFIG_DIR=str(cfg), ORBIT_NO_UPDATE_CHECK='1', CLAUDE_CONFIG_DIR=str(claude), CODEX_HOME=str(base / 'codex'), GEMINI_CLI_HOME=str(base / 'gem'))
def call(tool, **a):
    i = json.loads((cfg / 'api.json').read_text()); r = urllib.request.Request(i['url'] + '/v1/call', json.dumps({'tool': tool, 'arguments': a}).encode(), {'Authorization': 'Bearer ' + i['token'], 'Content-Type': 'application/json'})
    try: d = json.load(urllib.request.urlopen(r, timeout=60))
    except urllib.error.HTTPError as e: d = json.load(e)
    return d.get('result') if d.get('ok') else {'error': d.get('error')}
def until(f, s=20):
    e = time.time() + s
    while time.time() < e:
        if f(): return True
        time.sleep(.3)
    return False
u = ctypes.windll.user32; u.SetProcessDPIAware(); u.GetForegroundWindow.restype = ctypes.c_void_p
CB = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
p = subprocess.Popen([exe], env=env, stderr=open(out / 'stderr.txt', 'a')); until((cfg / 'api.json').exists, 60); time.sleep(4); wins = []
def each(h, _):
    pid = ctypes.c_ulong(); u.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(pid)); b = ctypes.create_unicode_buffer(99); u.GetWindowTextW(ctypes.c_void_p(h), b, 99)
    if pid.value == p.pid and b.value.startswith('Orbit'): wins.append(h)
    return True
u.EnumWindows(CB(each), 0); H = ctypes.c_void_p(wins[0]); u.MoveWindow(H, 0, 0, 1280, 800, True)
def front():
    for _ in range(8):
        fg = u.GetForegroundWindow()
        if fg in wins: return
        if fg: u.ShowWindow(ctypes.c_void_p(fg), 6)
        u.keybd_event(0x12, 0, 0, 0); u.keybd_event(0x12, 0, 2, 0); u.SetForegroundWindow(H); time.sleep(.7)
def click(x, y, wait=1):
    r = (ctypes.c_long * 4)(); u.GetWindowRect(H, r); u.SetCursorPos(r[0] + int(x), r[1] + int(y)); time.sleep(.2); u.mouse_event(2, 0, 0, 0, 0); u.mouse_event(4, 0, 0, 0, 0); time.sleep(wait)
VK = {'ctrl': 0x11, 'end': 0x23, 'esc': 0x1b, 'enter': 0x0d}
def combo(keys, wait=.6):
    vs = [VK.get(k) or ord(k.upper()) for k in keys.split('+')]
    for v in vs: u.keybd_event(v, 0, 1 if v == 0x23 else 0, 0); time.sleep(.02)
    for v in reversed(vs): u.keybd_event(v, 0, 2 | (1 if v == 0x23 else 0), 0); time.sleep(.02)
    time.sleep(wait)
def typed(t):
    for c in t: v = 0x20 if c == ' ' else ord(c.upper()); u.keybd_event(v, 0, 0, 0); u.keybd_event(v, 0, 2, 0); time.sleep(.03)
    time.sleep(.7)
def shot(name): subprocess.run(['powershell', '-NoProfile', '-Command', "Add-Type -A System.Windows.Forms,System.Drawing;$b=[Windows.Forms.Screen]::PrimaryScreen.Bounds;$i=New-Object Drawing.Bitmap $b.Width,$b.Height;$g=[Drawing.Graphics]::FromImage($i);$g.CopyFromScreen(0,0,0,0,$i.Size);$i.Save('%s')" % (out / (name + '.png'))])
front(); print(ascii(call('create_group', path=str(repo), name='Loja'))); call('focus', group='Loja'); time.sleep(1.5); combo('esc')
def panel(query=''):
    for _ in range(3): combo('esc', .2)
    call('run_app_command', id='OpenLibrary'); time.sleep(1.5); front(); typed(query)
ENTER, END, SAVE, MCP = 'enter', 'ctrl+end', 'ctrl+s', 587
def in_trash(name):
    found = subprocess.run(['powershell', '-NoProfile', '-Command', "(New-Object -ComObject Shell.Application).NameSpace(10).Items() | % { $_.Name + '|' + $_.Path }"], capture_output=True, text=True).stdout; print(found)
    return any(l.startswith(name + '|') and (pathlib.Path(l.split('|')[1].strip()) / 'scripts/a.py').exists() for l in found.splitlines())
exec((pathlib.Path(__file__).parent / 'passos.py').read_text(encoding='utf8'))
p.kill(); print('falhas', fails); sys.exit(bool(fails))
