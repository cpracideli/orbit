"""Real Orbit, Linux or Windows: goes through the new screens with a stand-in Claude Code. screens.py <exe> <out> [old exe]"""
import json, os, pathlib, shutil, subprocess, sys, time, urllib.request, urllib.error
WIN = os.name == 'nt'; HERE = pathlib.Path(__file__).resolve().parent
exe, out = os.path.abspath(sys.argv[1]), pathlib.Path(sys.argv[2]).resolve(); shutil.rmtree(out, ignore_errors=True); out.mkdir(parents=True)
old = os.path.abspath(sys.argv[3]) if len(sys.argv) > 3 else None
cfg = out / 'cfg'; cfg.mkdir(); fails = []
def ok(name, cond, extra=''):
    print(('ok   ' if cond else 'FAIL ') + name, '' if cond else ascii(extra)[:900], flush=True); cond or fails.append(name); return cond
(cfg / 'config.toml').write_text('api_access = "full"\nlanguage = "pt"\nglobal_hotkey = false\n' + os.environ.get('EXTRA_CONFIG', '').replace('REPO', str(out / 'Loja do João').replace('\\', '\\\\')), encoding='utf8')
# npm layout: claude(.cmd) beside node_modules, like a real install
bins = out / 'npm'; pkg = bins / 'node_modules/@anthropic-ai/claude-code'; pkg.mkdir(parents=True); shutil.copy(HERE / 'cli.js', pkg / 'cli.js'); (pkg / 'package.json').write_text('{"name":"@anthropic-ai/claude-code","version":"2.1.356"}')
if WIN:
    (bins / 'claude.cmd').write_text('@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\r\nIF EXIST "%dp0%\\node.exe" (\r\n  SET "_prog=%dp0%\\node.exe"\r\n) ELSE (\r\n  SET "_prog=node"\r\n  SET PATHEXT=%PATHEXT:;.JS;=;%\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & "%_prog%"  "%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js" %*\r\n', newline='')
else:
    os.chmod(pkg / 'cli.js', 0o755); os.symlink('node_modules/@anthropic-ai/claude-code/cli.js', bins / 'claude')
repo = out / 'Loja do João'; repo.mkdir(); lines = ['linha %d' % i for i in range(1, 13)]
(repo / 'Relatório.txt').write_text('\n'.join(lines) + '\n', encoding='utf8'); (repo / '.gitignore').write_text('.env\n'); (repo / '.env').write_text('CHAVE=1\n')
g = lambda *a, cwd=repo: subprocess.run(['git', '-c', 'user.name=Ana', '-c', 'user.email=ana@example.com', *a], cwd=cwd, capture_output=True, text=True, encoding='utf8').stdout
g('init', '-q', '-b', 'main'); g('config', 'core.autocrlf', 'false'); g('add', '.'); g('commit', '-qm', 'um')
stub = out / 'stub.jsonl'; stub.touch()
env = dict(os.environ, ORBIT_CONFIG_DIR=str(cfg), ORBIT_NO_UPDATE_CHECK='1', CLAUDE_CONFIG_DIR=str(out / 'claude-home'), STUB_LOG=str(stub), HOME=str(out / 'home'), PATH=str(bins) + os.pathsep + os.environ['PATH'])
(out / 'home').mkdir()
log = lambda: [json.loads(l) for l in stub.read_text(encoding='utf8').splitlines()]
prompts = lambda: [e['prompt'] for e in log() if 'prompt' in e]
def call(tool, **a):
    i = json.loads((cfg / 'api.json').read_text()); r = urllib.request.Request(i['url'] + '/v1/call', json.dumps({'tool': tool, 'arguments': a}).encode(), {'Authorization': 'Bearer ' + i['token'], 'Content-Type': 'application/json'})
    try: d = json.load(urllib.request.urlopen(r, timeout=60))
    except urllib.error.HTTPError as e: d = json.load(e)
    return d.get('result') if d.get('ok') else {'error': d.get('error')}
def until(f, s=20):
    e = time.time() + s
    while time.time() < e:
        try:
            if f(): return True
        except Exception: pass
        time.sleep(.3)
    return False
if WIN:
    import ctypes
    u = ctypes.windll.user32; u.SetProcessDPIAware(); u.GetForegroundWindow.restype = ctypes.c_void_p
    CB = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
class App:
    def __init__(self, exe):
        (cfg / 'api.json').unlink(missing_ok=True); e = dict(env, **({} if WIN else {'ICED_BACKEND': 'tiny-skia', 'WINIT_UNIX_BACKEND': 'x11'}))
        self.p = subprocess.Popen([exe], env=e, stderr=open(out / 'stderr.txt', 'a'), stdout=subprocess.DEVNULL); until((cfg / 'api.json').exists, 60); time.sleep(4)
        if WIN:
            self.wins = []
            def each(h, _):
                pid = ctypes.c_ulong(); u.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(pid)); b = ctypes.create_unicode_buffer(99); u.GetWindowTextW(ctypes.c_void_p(h), b, 99)
                if pid.value == self.p.pid and b.value.startswith('Orbit'): self.wins.append(h)
                return True
            u.EnumWindows(CB(each), 0); self.h = ctypes.c_void_p(self.wins[0]); u.MoveWindow(self.h, 0, 0, 1280, 800, True)
        else: self.h = subprocess.run(['xdotool', 'search', '--pid', str(self.p.pid)], capture_output=True, text=True).stdout.split()[-1]
        self.front()
    def front(self):
        if not WIN: return subprocess.run(['xdotool', 'windowfocus', self.h])
        for _ in range(8):
            fg = u.GetForegroundWindow()
            if fg in self.wins: return
            if fg: u.ShowWindow(ctypes.c_void_p(fg), 6)
            u.keybd_event(0x12, 0, 0, 0); u.keybd_event(0x12, 0, 2, 0); u.SetForegroundWindow(self.h); time.sleep(.7)
    def click(self, x, y, wait=1.5, times=1, gap=.1):
        if WIN:
            r = (ctypes.c_long * 4)(); u.GetWindowRect(self.h, r); u.SetCursorPos(r[0] + x, r[1] + y); time.sleep(.2)
            for _ in range(times): u.mouse_event(2, 0, 0, 0, 0); u.mouse_event(4, 0, 0, 0, 0); time.sleep(gap)
        else:
            subprocess.run(['xdotool', 'mousemove', str(x), str(y)]); time.sleep(.2)
            for _ in range(times): subprocess.run(['xdotool', 'click', '1']); time.sleep(gap)
        time.sleep(wait)
    def typed(self, text):
        if WIN:
            for c in text: v = 0x20 if c == ' ' else ord(c.upper()); u.keybd_event(v, 0, 0, 0); u.keybd_event(v, 0, 2, 0); time.sleep(.03)
        else: subprocess.run(['xdotool', 'type', '--delay', '12', text])
        time.sleep(.6)
    def key(self, name, wait=.6):
        if WIN: v = {'Return': 0x0d, 'Escape': 0x1b, 'Down': 0x28, 'Up': 0x26}[name]; u.keybd_event(v, 0, 0, 0); u.keybd_event(v, 0, 2, 0)
        else: subprocess.run(['xdotool', 'key', name])
        time.sleep(wait)
    def shot(self, name):
        f = out / (name + '.png')
        if WIN: subprocess.run(['powershell', '-NoProfile', '-Command', "Add-Type -A System.Windows.Forms,System.Drawing;$b=[Windows.Forms.Screen]::PrimaryScreen.Bounds;$i=New-Object Drawing.Bitmap $b.Width,$b.Height;$g=[Drawing.Graphics]::FromImage($i);$g.CopyFromScreen(0,0,0,0,$i.Size);$i.Save('%s')" % f])
        else: subprocess.run(['import', '-window', 'root', str(f)])
    def kill(self): self.p.kill(); self.p.wait(); time.sleep(1)
    def cmd(self, id, wait=1.5): r = call('run_app_command', id=id); time.sleep(wait); return r
agents = lambda: call('list_agents').get('open', [])
start = lambda prompt: call('start_agent', group='Loja', agent='claude', prompt=prompt, focus=False).get('terminal')
decided = lambda: {e['n']: e['decision'] for e in log() if 'n' in e}
# 0. files written by the version before these PRs
if old:
    o = App(old); print('versao antiga', ascii(call('create_group', path=str(repo), name='Loja'))); call('focus', group='Loja')
    a = start('ola antigo'); ok('antiga: agente recebeu', until(lambda: 'ola antigo' in prompts()), log()); call('create_terminal', group='Loja', focus=True); time.sleep(12); o.shot('0-antiga'); o.kill()
    before = json.dumps(sorted(f.name for f in cfg.iterdir())); print(before); n = len(log())
    o = App(exe); time.sleep(5); o.shot('0-nova'); new = log()[n:]
    ok('projeto e abas da versao antiga voltam', [x.get('group') for x in agents()] == ['Loja'], agents()); ok('conversa da versao antiga e retomada', any(e.get('resumed') for e in new), new)
    ok('config antiga valeu (portugues, API)', 'language = "pt"' in (cfg / 'config.toml').read_text(encoding='utf8'))
else:
    (exec((HERE / os.environ['PRE']).read_text(encoding='utf8')) if os.environ.get('PRE') else None); o = App(exe); call('create_group', path=str(repo), name='Loja')
call('focus', group='Loja'); shell = call('create_terminal', group='Loja', focus=True).get('terminal')
def section(name): print('--', name, flush=True)
C = json.loads(os.environ.get('COORDS') or '{}') or json.loads((HERE / 'coords.json').read_text()) if (HERE / 'coords.json').exists() else {}
exec((HERE / os.environ['STEPS']).read_text(encoding='utf8'))
o.kill(); print('stderr', ascii((out / 'stderr.txt').read_text(errors='replace')[-900:])); print('falhas', fails); sys.exit(bool(fails))
