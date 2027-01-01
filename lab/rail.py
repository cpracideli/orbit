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
        subprocess.run(['powershell', '-NoProfile', '-Command', ps], creationflags=0x08000000)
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
def key(*ks):
    if not WIN: return sh('xdotool key ' + '+'.join({17: 'ctrl', 27: 'Escape', 13: 'Return'}.get(k, chr(k).lower()) for k in ks))
    for k in ks: u.keybd_event(k, 0, 0, 0); time.sleep(.05)
    for k in reversed(ks): u.keybd_event(k, 0, 2, 0); time.sleep(.05)
def source():
    d = ROOT / 'desk'; d.mkdir(exist_ok=True); (d / 'plugin.json').write_bytes(MANIFEST); return d
def install(cfg, shot):
    "The documented command, in a console of its own, with the typed yes."
    env = {**os.environ, 'ORBIT_CONFIG_DIR': str(cfg)}
    if WIN:
        p = subprocess.Popen([EXE, 'plugin', 'install', str(source())], env=env, creationflags=0x10, stdin=None)
        time.sleep(4); shot('console')
        k = ctypes.windll.kernel32; k.FreeConsole(); print('attach', k.AttachConsole(p.pid), k.GetLastError())
        h = k.CreateFileW('CONIN$', 0xC0000000, 3, None, 3, 0, None)
        class KEY(ctypes.Structure): _fields_ = [('type', ctypes.c_ushort), ('pad', ctypes.c_ushort), ('down', ctypes.c_int), ('rep', ctypes.c_ushort), ('vk', ctypes.c_ushort), ('scan', ctypes.c_ushort), ('ch', ctypes.c_wchar), ('ctl', ctypes.c_uint)]
        n = ctypes.c_uint()
        for c in 'yes\r':
            for down in (1, 0): r = KEY(1, 0, down, 1, 13 if c == '\r' else ord(c.upper()), 0, c, 0); k.WriteConsoleInputW(ctypes.c_void_p(h), ctypes.byref(r), 1, ctypes.byref(n))
        k.CloseHandle(ctypes.c_void_p(h)); k.FreeConsole()
        try: print('install exit', p.wait(15))
        except Exception as e: print('install', repr(e)); p.kill()
    else:
        r = subprocess.run(['script', '-qec', f'{EXE} plugin install {source()}', '/dev/null'], env=env, input='yes\n', text=True, capture_output=True, timeout=20); print(r.stdout[-300:])
    print('grants', (cfg / 'plugin-grants.json').exists(), flush=True)
def ready(name):
    c = config(name); approve(c); a = App(name, c).start(); time.sleep(5); click(700, 600); key(27); time.sleep(1); a.shot('start')
    move(26, 262); time.sleep(1.5); a.shot('hover'); click(26, 262); time.sleep(1.5); a.shot('click'); a.stop()
def late(name):
    c = config(name); a = App(name, c).start(); time.sleep(5); click(700, 600); key(27); time.sleep(1)
    install(c, a.shot); place(a.h); time.sleep(12); a.shot('12s-after-install')
    print(str(a.call('list_app_commands', query='plugins'))[:700])
    print(str(a.call('run_app_command', id=CMD))[:200]); time.sleep(2); a.shot('settings'); key(27); time.sleep(1); a.shot('after-settings')
    key(17, 75); time.sleep(2); a.shot('palette'); key(27); time.sleep(2); a.shot('after-palette'); a.stop()
CMD = 'OpenPluginSettings'
def paste(text):
    if WIN: subprocess.run('clip', input=text, text=True, creationflags=0x08000000); time.sleep(.5); key(17, 86)
    else: sh(f'xdotool type --delay 12 "{text}"')
    time.sleep(1)
def ui(name):
    "Settings > Plugins > Install from Folder, by mouse and keyboard."
    c = config(name); a = App(name, c).start(); time.sleep(5); click(700, 600); key(27); time.sleep(1)
    print(str(a.call('run_app_command', id=CMD))[:200]); time.sleep(2); click(*(870, 155) if WIN else (1060, 155)); time.sleep(1.5); a.shot('path')
    paste(str(source())); key(13); time.sleep(2); a.shot('review')
    if ALLOW: click(*ALLOW); time.sleep(3); a.shot('allowed'); key(27); time.sleep(1); a.shot('rail')
    a.stop()
ALLOW = (670, 271) if WIN else (799, 271)
def late2(name):
    "orbit plugin install, disable and install again, all in a terminal, with Orbit open and untouched."
    c = config(name); a = App(name, c).start(); time.sleep(5); click(700, 600); key(27); time.sleep(1); a.shot('before')
    install(c, lambda _: None); place(a.h); time.sleep(8); a.shot('8s-after-install')
    r = subprocess.run([EXE, 'plugin', 'disable', ID], env={**os.environ, 'ORBIT_CONFIG_DIR': str(c)}, text=True, capture_output=True); print('disable', r.returncode, r.stdout)
    time.sleep(8); a.shot('8s-after-disable')
    install(c, lambda _: None); place(a.h); time.sleep(8); a.shot('8s-after-second-install')
    move(26, 262); time.sleep(1); click(26, 262); time.sleep(1.5); a.shot('click'); a.stop()
if not WIN: os.environ['ICED_BACKEND'] = 'tiny-skia'
case('late', late2); case('ready', ready); case('ui', ui)
tag = os.environ.get('VERSION', 'x') + '-' + ('win' if WIN else 'linux')
for f in sorted(OUT.glob('*.log')): print('--', f.name); print(f.read_text(errors='replace')[-1500:])
for f in sorted(OUT.glob('*.png')):
    print(f'@@BEGIN {tag}-{f.name}'); s = base64.b64encode(f.read_bytes()).decode()
    for i in range(0, len(s), 3000): print(s[i:i + 3000])
    print('@@END')
