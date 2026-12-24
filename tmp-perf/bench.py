"""python bench.py <orbit.exe> <outdir> [big]: terminal do Orbit medido pela tela e pelo ORBIT_PERF"""
import threading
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
open(os.path.join(cfg, "config.toml"), "w").write('cursor_blink = false\nlanguage = "pt"\nglobal_hotkey = false\n')
lab = "C:\\l"; os.makedirs(lab, exist_ok=True)
fail = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "cargo_fail.txt"), encoding="utf8").read().replace("—", "-").encode("ascii", "replace").decode()
def tests(n):
    return fail.replace("running 8 tests", f"running {n+7} tests").replace("test tests::ok_um ... ok\n", "".join(f"test tests::modulo::caso_{i:05d} ... ok\n" for i in range(n))).replace("1 passed", f"{n} passed")
for name, n in (("f", 1), ("g", 9000), ("h", 40000)): open(f"{lab}\\{name}.txt", "w", newline="\r\n").write(tests(n))
open(lab + "\\p.json", "w").write(json.dumps([dict(id=80+i, cliente=f"Cliente {i}", total=12.5*i, pago=i % 2 == 0, criado_em="2026-12-23 13:58") for i in range(9)]) + "\n")
open(lab + "\\longa.txt", "w").write("".join(f"linha {i} com algum texto aqui para encher a tela de letras\n" for i in range(60000)))
open(lab + "\\cargo.cmd", "w").write('@echo off\nif "%2"=="--lib" (type C:\\l\\g.txt) else if "%2"=="--all" (type C:\\l\\h.txt) else type C:\\l\\f.txt\nexit /b 101\n')
import uuid
ws = str(uuid.uuid4())
json.dump(dict(version=1, active_workspace_id=ws, workspaces=[dict(id=ws, name="Local", root_path="C:\\", active_tab_index=0, tabs=[
    dict(kind="terminal", title="Shell 1", active_session_index=0, layout=None, sessions=[dict(id=str(uuid.uuid4()), title="Shell 1", kind="Shell", cwd="C:\\", blocks=[])])])]),
    open(os.path.join(cfg, "state.json"), "w"))
env = dict(os.environ, ORBIT_CONFIG_DIR=cfg, ORBIT_PERF=log, ORBIT_NO_UPDATE_CHECK="1", PATH=lab + ";" + os.environ["PATH"])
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
X, Y = (r[0] + 104, r[1] + 74) if orbit else (r[0]+12, r[1]+40)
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
        v.append(time.perf_counter() - t); time.sleep(.1)
    [key(8) or time.sleep(.02) for _ in range(n)]; time.sleep(.3)
    return v
def watch(quiet, limit):
    """Intervalos entre mudancas da tela ate ela ficar `quiet` s parada; devolve tambem a duracao."""
    a = grab(); t0 = last = time.perf_counter(); v = []
    while time.perf_counter() - last < quiet and time.perf_counter() - t0 < limit:
        b = grab()
        if b != a:
            n = time.perf_counter(); v.append(n - last); last = n; a = b
    return v[1:], last - t0
RES = {}
def add(name, value): RES[name] = value; print("RES", name, value, flush=True)
def fluid(name, v, total):
    v = sorted(x*1000 for x in v)
    if v: add(name + ": telas/s", round(len(v) / max(total, .001), 1)); add(name + ": pior espera ms", round(v[-1])); add(name + ": p95 ms", round(v[int(len(v)*.95)]))
def lat(name, v): v = sorted(x*1000 for x in v); add(name + ": tecla p50 ms", round(v[len(v)//2])); add(name + ": tecla p95 ms", round(v[int(len(v)*.95)]))
def go(cmd, quiet=1.2, limit=60):
    typ(cmd); time.sleep(.2); key(0x0D); return watch(quiet, limit)
def meanwhile(f):
    t = threading.Thread(target=f); t.start(); return t
typ("cd C:\\l"); key(0x0D); time.sleep(1); typ("cls"); key(0x0D); time.sleep(1)
mark("digitar"); lat("vazio", latency(25)); time.sleep(1)
mark("saida longa"); v, d = go("cmd /c type longa.txt"); add("60 mil linhas: segundos", round(d, 2)); fluid("60 mil linhas", v, d); time.sleep(1)
typ("cls"); key(0x0D); time.sleep(1)
mark("blocos")
for i in range(12):
    go("curl.exe -s file:///C:/l/p.json", .5, 6); go(".\\cargo test", .5, 6)
time.sleep(1.5); shot("cartoes.jpg")
mark("digitar com blocos"); lat("com 24 blocos", latency(25)); time.sleep(1)
mark("rolar")
typ("x"); key(8); time.sleep(.5)
u.SetCursorPos((r[0]+r[2])//2, (r[1]+r[3])//2); time.sleep(.6)
def wheel():
    for i in range(140): u.mouse_event(0x800, 0, 0, 120 if i // 20 % 2 == 0 else -120, 0); time.sleep(.03)
t = meanwhile(wheel); v, d = watch(1.0, 12); t.join(); fluid("rolar 24 blocos", v, d); shot("rolar.jpg")
u.SetCursorPos(1, r[3] + 40); time.sleep(1)
mark("redimensionar")
def resize():
    for i in range(80):
        k = i if i < 40 else 80 - i
        u.SetWindowPos(hwnd, None, 0, 0, r[2]-r[0] - k * 8, r[3]-r[1] - k * 4, 0x40); time.sleep(.03)
t = meanwhile(resize); v, d = watch(1.5, 20); t.join(); fluid("redimensionar", v, d); time.sleep(1); lat("depois de redimensionar", latency(12)); typ("echo aqui"); time.sleep(.5); shot("redimensionar.jpg"); key(0x0D); time.sleep(1)
mark("teste enorme com cartao"); v, d = go(".\\cargo test --lib", 1.5); add("9 mil testes: segundos", round(d, 2)); fluid("9 mil testes", v, d); time.sleep(1.5); shot("enorme.jpg")
mark("digitar depois do enorme"); lat("depois de 9 mil testes", latency(25)); time.sleep(1)
mark("teste grande demais"); v, d = go(".\\cargo test --all", 1.5); add("40 mil testes: segundos", round(d, 2)); fluid("40 mil testes", v, d); time.sleep(1)
mark("parado"); time.sleep(6)
import re
part = None; agg = {}
for l in open(log):
    if l.startswith("=="): part = l[3:].strip(); continue
    m = dict(re.findall(r"(\w+)=(\S+)", l))
    if part and "fps" in m: agg.setdefault(part, []).append(m)
ms = lambda s: float(s.split("ms")[0]) if s and s != "-" else 0.0
for k, rows in agg.items():
    n = sum(int(x["redesenhos"]) for x in rows) or 1
    add("interno " + k, dict(quadros=n, montar=round(sum(int(x["redesenhos"]) * ms(x["grid_medio"]) for x in rows) / n, 2), montar_p95=max(ms(x["grid_p95"]) for x in rows), travadas=sum(int(x["travadas"]) for x in rows), pior_msg=max((x["msg_max"] for x in rows), key=ms), view=max(ms(x["view_max"]) for x in rows), saida_max=max(ms(x["saida_max"]) for x in rows)))
print("JSON", json.dumps(RES)); print(open(log).read()[:400]); p.kill()
