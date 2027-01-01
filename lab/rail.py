"""Does the Plugins button show on the rail? Real release binary, one fresh config per case."""
import base64, ctypes, hashlib, json, os, pathlib, shutil, struct, subprocess, sys, tempfile, time, urllib.request, urllib.error
WIN = sys.platform == 'win32'
EXE = str(pathlib.Path(sys.argv[1]).resolve())
ROOT = pathlib.Path(tempfile.mkdtemp()); OUT = ROOT / 'out'; OUT.mkdir()
ID = 'dev.example.desk'
MANIFEST = json.dumps({"schemaVersion": 1, "id": ID, "name": "Desk", "version": "1.0.0", "engines": {"orbit": "*", "pluginApi": "1"},
  "capabilities": ["ui:sidebar"], "contributes": {"sidebar": {"title": "Desk", "nodes": [{"type": "badge", "text": "idle", "tone": "success"}, {"type": "list", "items": [{"label": "Inbox", "badge": "3"}]}]}}}).encode()
def approve(cfg):
    d = cfg / 'plugins' / ID / '1.0.0'; d.mkdir(parents=True); (d / 'plugin.json').write_bytes(MANIFEST)
    h = hashlib.sha256()
    for part in (b'plugin.json', MANIFEST): h.update(struct.pack('<Q', len(part))); h.update(part)
    (cfg / 'plugin-grants.json').write_text(json.dumps({"grants": [{"id": ID, "version": "1.0.0", "sha256": h.hexdigest(), "capabilities": ["ui:sidebar"]}]}))
def sh(c): return subprocess.run(c, shell=True, text=True, capture_output=True).stdout
if WIN:
    u = ctypes.windll.user32; u.SetProcessDPIAware()
    from ctypes import wintypes
    def window(pid):
        found = []
        def each(h, _):
            p = wintypes.DWORD(); u.GetWindowThreadProcessId(h, ctypes.byref(p))
            if p.value == pid and u.IsWindowVisible(h):
                r = wintypes.RECT(); u.GetWindowRect(h, ctypes.byref(r))
                if r.right - r.left > 300: found.append(h)
            return True
        u.EnumWindows(ctypes.WINFUNCTYPE(ctypes.c_bool, wintypes.HWND, wintypes.LPARAM)(each), 0)
        return found[0] if found else None
    def place(h): u.MoveWindow(h, 0, 0, min(1280, u.GetSystemMetrics(0)), min(800, u.GetSystemMetrics(1)), True); u.SetForegroundWindow(h)
    def move(x, y): u.SetCursorPos(x, y)
    def click(x, y): move(x, y); time.sleep(.2); u.mouse_event(2, 0, 0, 0, 0); time.sleep(.05); u.mouse_event(4, 0, 0, 0, 0)
    def grab(f):
        w, h = min(1280, u.GetSystemMetrics(0)), min(800, u.GetSystemMetrics(1))
        ps = f"Add-Type -AssemblyName System.Drawing; $b=New-Object Drawing.Bitmap {w},{h}; [Drawing.Graphics]::FromImage($b).CopyFromScreen(0,0,0,0,$b.Size); $b.Save('{f}')"
        subprocess.run(['powershell', '-NoProfile', '-Command', ps])
else:
    def window(pid): ids = sh(f'xdotool search --onlyvisible --pid {pid}').split(); return ids[-1] if ids else None
    def place(h): sh(f'xdotool windowmove {h} 0 0 windowfocus {h}')
    def move(x, y): sh(f'xdotool mousemove {x} {y}')
    def click(x, y): sh(f'xdotool mousemove {x} {y} sleep 0.2 click 1')
    def grab(f): sh(f'import -window root -crop 1280x800+0+0 +repage {f}')
class App:
    def __init__(self, name, cfg): self.name, self.cfg, self.n = name, cfg, 0
    def start(self):
        (self.cfg / 'api.json').unlink(missing_ok=True)
        env = {**os.environ, 'ORBIT_CONFIG_DIR': str(self.cfg), 'ORBIT_NO_UPDATE_CHECK': '1', 'WINIT_UNIX_BACKEND': 'x11'}
        self.log = open(OUT / f'{self.name}.log', 'a'); self.p = subprocess.Popen([EXE], env=env, stdout=self.log, stderr=self.log)
        for _ in range(150):
            self.h = window(self.p.pid)
            if self.h: break
            time.sleep(.2)
        time.sleep(1); place(self.h); return self
    def shot(self, what): self.n += 1; grab(OUT / f'{self.name}-{self.n}-{what}.png')
    def call(self, tool, **a):
        try:
            i = json.loads((self.cfg / 'api.json').read_text())
            r = urllib.request.Request(i['url'] + '/v1/call', json.dumps({'tool': tool, 'arguments': a}).encode(), {'Authorization': 'Bearer ' + i['token'], 'Content-Type': 'application/json'})
            return json.load(urllib.request.urlopen(r, timeout=20))
        except Exception as e: return repr(e)
    def stop(self):
        self.p.terminate()
        try: self.p.wait(10)
        except Exception: self.p.kill()
def config(name, **k):
    c = ROOT / name; c.mkdir(); (c / 'config.toml').write_text('api_access = "full"\nlanguage = "en"\nglobal_hotkey = false\n'); return c
def case(name, run):
    print('==', name, flush=True)
    try: run(name)
    except Exception as e: print('ERROR', repr(e))
def ready(name):
    "Approved before the app starts; nobody touches anything."
    c = config(name); approve(c); a = App(name, c).start(); time.sleep(7); a.shot('untouched'); print(str(a.call('app_status'))[:400])
    p = ROOT / 'shop'; p.mkdir(exist_ok=True); (p / 'README.md').write_text('# Shop\n')
    print(str(a.call('create_group', path=str(p), name='Shop'))[:200]); time.sleep(2); a.shot('project')
    click(24, 262); time.sleep(1.5); move(700, 400); time.sleep(.5); a.shot('click-sixth'); a.stop(); time.sleep(1)
    a.start(); time.sleep(7); a.shot('reopened'); a.stop()
def first(name):
    "No config at all but the plugin: a first run."
    c = ROOT / name; c.mkdir(); approve(c); a = App(name, c).start(); time.sleep(7); a.shot('untouched'); a.stop()
def late(name):
    "Approved from a terminal (orbit plugin install) while the app is open."
    c = config(name); a = App(name, c).start(); time.sleep(5); a.shot('before'); approve(c); time.sleep(12); a.shot('approved-12s')
    print(str(a.call('run_app_command', id='OpenPalette'))[:200]); time.sleep(2); a.shot('palette'); a.stop()
case('ready', ready); case('first', first); case('late', late)
tag = os.environ.get('VERSION', 'x') + '-' + ('win' if WIN else 'linux')
for f in sorted(OUT.glob('*.log')): print('--', f.name); print(f.read_text(errors='replace')[-1500:])
for f in sorted(OUT.glob('*.png')):
    print(f'@@BEGIN {tag}-{f.name}'); s = base64.b64encode(f.read_bytes()).decode()
    for i in range(0, len(s), 3000): print(s[i:i + 3000])
    print('@@END')
