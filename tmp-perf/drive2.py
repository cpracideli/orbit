"""Compara o que aparece na tela: python drive2.py <orbit.exe|conhost> <outdir>"""
import ctypes, json, os, subprocess, sys, time
from ctypes import wintypes as w
target, out = sys.argv[1], os.path.abspath(sys.argv[2])
os.makedirs(out, exist_ok=True)
u, g = ctypes.windll.user32, ctypes.windll.gdi32
for f, r, a in [(u.GetDC, w.HDC, [w.HWND]), (g.CreateCompatibleDC, w.HDC, [w.HDC]), (g.SelectObject, w.HGDIOBJ, [w.HDC, w.HGDIOBJ]),
                (g.BitBlt, w.BOOL, [w.HDC] + [ctypes.c_int]*4 + [w.HDC, ctypes.c_int, ctypes.c_int, w.DWORD])]:
    f.restype, f.argtypes = r, a
g.CreateDIBSection.restype = w.HBITMAP
g.CreateDIBSection.argtypes = [w.HDC, ctypes.c_void_p, w.UINT, ctypes.POINTER(ctypes.c_void_p), w.HANDLE, w.DWORD]
u.SetCaretBlinkTime(0xFFFFFFFF)
big = "big" in sys.argv
if big: subprocess.run(["powershell", "-NoProfile", "-Command", "Set-DisplayResolution -Width 1920 -Height 1080 -Force"]); time.sleep(3)
log = os.path.join(out, "perf.log"); open(log, "w").close()
cfg = os.path.join(out, "cfg"); os.makedirs(cfg)
open(os.path.join(cfg, "config.toml"), "w").write("cursor_blink = false\n")
import uuid
ws = str(uuid.uuid4())
json.dump(dict(version=1, active_workspace_id=ws, workspaces=[dict(id=ws, name="Local", root_path="C:\\", active_tab_index=0, tabs=[
    dict(kind="terminal", title="Shell 1", active_session_index=0, layout=None, sessions=[dict(id=str(uuid.uuid4()), title="Shell 1", kind="Shell", cwd="C:\\", blocks=[])])])]),
    open(os.path.join(cfg, "state.json"), "w"))
env = dict(os.environ, ORBIT_CONFIG_DIR=cfg, ORBIT_PERF=log)
orbit = target != "conhost"
old = set()
def title0(h, _): old.add(h); return True
CB0 = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
u.EnumWindows(CB0(title0), 0)
if orbit: p = subprocess.Popen([os.path.abspath(target)], env=env)
else: p = subprocess.Popen(["conhost.exe", "powershell.exe", "-NoLogo"])
found = []; seen = []
CB = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
def title(h):
    b = ctypes.create_unicode_buffer(200); u.GetWindowTextW(ctypes.c_void_p(h), b, 200); return b.value
def cls(h):
    b = ctypes.create_unicode_buffer(200); u.GetClassNameW(ctypes.c_void_p(h), b, 200); return b.value
def each(h, _):
    if h in old: return True
    pid = ctypes.c_ulong(); u.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(pid))
    if not u.IsWindowVisible(ctypes.c_void_p(h)): return True
    if orbit and pid.value == p.pid and title(h).startswith("Orbit"): found.append(h)
    if not orbit and cls(h) == "ConsoleWindowClass": found.append(h)
    seen.append((title(h), cls(h)))
    return True
for _ in range(60):
    time.sleep(1); found.clear(); u.EnumWindows(CB(each), 0)
    if found: break
print("todas", seen[-12:]); print("windows", found, [title(h) for h in found])
hwnd = ctypes.c_void_p(found[0])
def key(vk, shift=False):
    if shift: u.keybd_event(0x10, 0, 0, 0)
    u.keybd_event(vk, u.MapVirtualKeyW(vk, 0), 0, 0); u.keybd_event(vk, u.MapVirtualKeyW(vk, 0), 2, 0)
    if shift: u.keybd_event(0x10, 0, 2, 0)
def typ(text, gap=0.015):
    for c in text:
        v = u.VkKeyScanW(ord(c)); key(v & 0xff, bool(v & 0x100)); time.sleep(gap)
time.sleep(14)
u.SetWindowPos(hwnd, None, 0, 0, *((1900, 1030) if big else (1000, 700)), 0x40)
time.sleep(1)
r = (ctypes.c_long * 4)()
u.GetForegroundWindow.restype = ctypes.c_void_p
for _ in range(10):
    fg = u.GetForegroundWindow()
    if fg in found: break
    if fg: u.ShowWindow(ctypes.c_void_p(fg), 6)
    key(0x12); u.SetForegroundWindow(hwnd); time.sleep(1)
u.GetWindowRect(hwnd, r); print("rect", list(r), "fg", u.GetForegroundWindow())
u.SetCursorPos((r[0]+r[2])//2, r[3]-60); time.sleep(.1); u.mouse_event(2,0,0,0,0); u.mouse_event(4,0,0,0,0)
u.SetCursorPos(1, r[3] + 40)
W, H = r[2]-r[0], r[3]-r[1]
X, Y = (r[0] + 104, r[1] + int(H*.12)) if orbit else (r[0]+12, r[1]+40)
W, H = r[2]-20-X, r[3]-(34 if orbit else 10)-Y
sdc = u.GetDC(None); mdc = g.CreateCompatibleDC(sdc)
class BI(ctypes.Structure):
    _fields_ = [("s", w.DWORD), ("w", w.LONG), ("h", w.LONG), ("p", w.WORD), ("b", w.WORD), ("c", w.DWORD), ("i", w.DWORD), ("x", w.LONG), ("y", w.LONG), ("u", w.DWORD), ("m", w.DWORD), ("pal", w.DWORD*3)]
bi = BI(40, W, -H, 1, 32); bits = ctypes.c_void_p()
bmp = g.CreateDIBSection(sdc, ctypes.byref(bi), 0, ctypes.byref(bits), None, 0); g.SelectObject(mdc, bmp)
def grab():
    g.BitBlt(mdc, 0, 0, W, H, sdc, X, Y, 0x00CC0020); return ctypes.string_at(bits, W*H*4)
t = time.perf_counter(); [grab() for _ in range(20)]; print("captura ms %.2f" % ((time.perf_counter()-t)*50))
def stats(name, v):
    v = sorted(x*1000 for x in v)
    if not v: print(f"{name:<34} sem mudanca"); return
    q = lambda f: v[min(len(v)-1, int(len(v)*f))]
    print(f"{name:<34} n={len(v):<4} p50={q(.5):7.1f}  p95={q(.95):7.1f}  max={v[-1]:7.1f}  >100ms={sum(x>100 for x in v)}")
def mark(s):
    open(log, "a").write(f"== {s}\n")
def shot(name):
    import base64
    f = os.path.join(out, name)
    subprocess.run(["powershell", "-NoProfile", "-Command", "Add-Type -A System.Windows.Forms,System.Drawing;$b=[Windows.Forms.Screen]::PrimaryScreen.Bounds;$i=New-Object Drawing.Bitmap $b.Width,$b.Height;$g=[Drawing.Graphics]::FromImage($i);$g.CopyFromScreen(0,0,0,0,$i.Size);$i.Save('%s',[Drawing.Imaging.ImageFormat]::Jpeg)" % f])
    d = base64.b64encode(open(f, "rb").read()).decode()
    for i in range(0, len(d), 4000): print("IMG", name, d[i:i+4000])
def latency(n):
    v = []
    for i in range(n):
        a = grab(); t = time.perf_counter(); key(0x41 + i % 26)
        while grab() == a and time.perf_counter() - t < 1: pass
        v.append(time.perf_counter() - t); time.sleep(.12)
    [key(8) or time.sleep(.02) for _ in range(n)]; time.sleep(.3)
    return v
def run(cmd, secs):
    typ(cmd); time.sleep(.3); key(0x0D)
    a = grab(); t0 = last = time.perf_counter(); v = []
    while time.perf_counter() - t0 < secs:
        b = grab()
        if b != a:
            n = time.perf_counter(); v.append(n - last); last = n; a = b
    return v[1:]

if "uso" in sys.argv:
    VKC, VKT, VKTAB = 0x11, 0x54, 9
    def combo(vk):
        u.keybd_event(VKC, 0, 0, 0); key(vk); time.sleep(.05); u.keybd_event(VKC, 0, 2, 0)
    typ('1..3000|%{"linha $_ com algum texto aqui"}'); key(0x0D); time.sleep(4)
    mark("abrir abas")
    for _ in range(3): combo(VKT); time.sleep(1.6)
    shot("abas.jpg")
    mark("trocar de aba")
    for _ in range(10): combo(VKTAB); time.sleep(.4)
    mark("rolar"); combo(VKTAB); time.sleep(.5)
    u.SetCursorPos((r[0]+r[2])//2, (r[1]+r[3])//2)
    for i in range(80): u.mouse_event(0x800, 0, 0, 120 if i < 50 else -120, 0); time.sleep(.03)
    time.sleep(1); u.SetCursorPos(1, r[3] + 40)
    mark("redimensionar")
    for i in range(60): u.SetWindowPos(hwnd, None, 0, 0, 1000 - i * 5, 700 - i * 2, 0x40); time.sleep(.03)
    time.sleep(1.5)
    mark("parado"); time.sleep(5)
    print(open(log).read()); p.kill(); sys.exit()

if "teclas" in sys.argv:
    mark("teclas"); T0 = time.time()
    for i in range(26):
        a = grab(); t = time.perf_counter(); key(0x41 + i)
        ch = []; 
        while time.perf_counter() - t < 1.3:
            b = grab()
            if b != a:
                d = [k for k in range(0, len(a), 4) if a[k:k+4] != b[k:k+4]] if len(ch) < 3 else []
                xs = [(k//4) % W for k in d]; ys = [(k//4)//W for k in d]
                ch.append("%d ms px=%d x=%s..%s y=%s..%s" % ((time.perf_counter()-t)*1000, len(d), min(xs, default=0), max(xs, default=0), min(ys, default=0), max(ys, default=0))); a = b
        print("TECLA", chr(65+i), ch, flush=True)
        if i in (3, 25): shot("t%d.jpg" % i)
    print(open(log).read()); p.kill(); sys.exit()
mark("digitacao"); stats("tecla -> tela", latency(30))
cnt = 'foreach($i in 1..170){write-host -n "`r$i  ";start-sleep -m 15}'
mark("contador"); stats("contador: intervalo entre mudancas", run(cnt, 3.2)); time.sleep(1.5)
mark("icones")
ico = 'foreach($i in 1..170){$x="";if($i -eq 60){$x=[char]0xf07b};if($i -eq 90){$x=[char]0xe725};if($i -eq 120){$x=[char]0xf0a1}write-host -n "`r$i $x ";start-sleep -m 15}'
stats("contador com icones novos", run(ico, 3.2)); time.sleep(1.5)
stats("repetindo os mesmos icones", run(ico, 3.2)); time.sleep(1.5)
run("[char]0xf07b+' '+[char]0xe725+' '+[char]0x273b+' '+[char]0x2714+' '+[char]::ConvertFromUtf32(0x1f680)+' '+[char]0x23fa+' fim'", 1); shot("icones.jpg")
mark("pesada"); stats("saida pesada", run('1..4000|%{"linha $_ com algum texto aqui"}', 6)); time.sleep(1.5)
shot("fim.jpg")
mark("digitacao depois"); stats("tecla -> tela, depois da saida", latency(30))
mark("fim"); time.sleep(2.2)
print("FIM"); print(open(log).read()); p.kill()
