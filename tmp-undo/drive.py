"""Real orbit.exe on Windows: a stand-in Codex changes files, then the undo window is clicked."""
import ctypes, json, os, pathlib, subprocess, sys, time, urllib.request
exe, out = os.path.abspath(sys.argv[1]), pathlib.Path(sys.argv[2]).resolve(); out.mkdir(parents=True, exist_ok=True)
u = ctypes.windll.user32; u.SetProcessDPIAware()
cfg = out / 'cfg'; cfg.mkdir(); (cfg / 'config.toml').write_text('api_access = "full"\nlanguage = "pt"\nglobal_hotkey = false\n', encoding='utf8')
fails = []
def ok(name, cond, extra=''):
    print(('ok   ' if cond else 'FAIL ') + name, '' if cond else ascii(extra)[:900], flush=True); cond or fails.append(name)
bins = out / 'bin'; bins.mkdir()
(bins / 'codex.cmd').write_text('@"%s" "%%~dp0codex_stub.py" %%*\n' % sys.executable)
(bins / 'codex_stub.py').write_text(r'''
import sys, os, json, time, uuid, datetime, pathlib
if '--version' in sys.argv: print('1.0'); sys.exit()
now=lambda: datetime.datetime.now(datetime.timezone.utc); iso=lambda: now().isoformat().replace('+00:00','Z'); id=str(uuid.uuid4()); n=now()
d=pathlib.Path(os.environ['CODEX_HOME'])/'sessions'/n.strftime('%Y/%m/%d'); d.mkdir(parents=True,exist_ok=True); f=d/f"rollout-{n.strftime('%Y-%m-%dT%H-%M-%S')}-{id}.jsonl"
w=lambda o: open(f,'a',encoding='utf8').write(json.dumps(o)+'\n')
w({'timestamp':iso(),'type':'session_meta','payload':{'id':id,'timestamp':iso(),'cwd':os.getcwd(),'source':'cli'}}); print('codex> ',end='',flush=True)
for l in sys.stdin:
    w({'timestamp':iso(),'type':'event_msg','payload':{'type':'user_message','message':l.strip()}})
    for i in range(6): time.sleep(.3); print('.',end='',flush=True)
    for name in ('Relatório.txt','preso.txt'):
        b=open(name,'rb').read(); open(name,'wb').write(b.replace(b'linha 2\r\n',b'do agente\r\n'))
    os.makedirs('src/ação',exist_ok=True); open('src/ação/novo.txt','w').write('novo\n'); os.remove('apagado.txt')
    print('\npronto\ncodex> ',end='',flush=True)
''', encoding='utf8')
repo = out / 'Loja do João'; repo.mkdir(); crlf = b''.join(b'linha %d\r\n' % i for i in range(1, 13))
for n in ('Relatório.txt', 'preso.txt', 'apagado.txt'): (repo / n).write_bytes(crlf)
g = lambda *a: subprocess.run(['git', '-c', 'user.name=Ana', '-c', 'user.email=ana@example.com', *a], cwd=repo, capture_output=True, text=True, encoding='utf8').stdout
g('init', '-q', '-b', 'main'); g('add', '.'); g('commit', '-qm', 'um'); state = lambda: g('rev-parse', 'HEAD') + g('ls-files', '-s') + g('for-each-ref'); g0 = state()
env = dict(os.environ, ORBIT_CONFIG_DIR=str(cfg), ORBIT_NO_UPDATE_CHECK='1', CODEX_HOME=str(out / 'codex-home'), PATH=str(bins) + ';' + os.environ['PATH'])
p = subprocess.Popen([exe], env=env, stderr=open(out / 'stderr.txt', 'w'))
def call(tool, **a):
    i = json.loads((cfg / 'api.json').read_text()); r = urllib.request.Request(i['url'] + '/v1/call', json.dumps({'tool': tool, 'arguments': a}).encode(), {'Authorization': 'Bearer ' + i['token'], 'Content-Type': 'application/json'})
    try: d = json.load(urllib.request.urlopen(r, timeout=60))
    except urllib.error.HTTPError as e: d = json.load(e)
    return d.get('result') if d.get('ok') else {'error': d.get('error')}
for _ in range(60):
    time.sleep(1)
    if (cfg / 'api.json').exists(): break
time.sleep(4); wins = []
CB = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
def each(h, _):
    pid = ctypes.c_ulong(); u.GetWindowThreadProcessId(ctypes.c_void_p(h), ctypes.byref(pid)); b = ctypes.create_unicode_buffer(99); u.GetWindowTextW(ctypes.c_void_p(h), b, 99)
    if pid.value == p.pid and b.value.startswith('Orbit'): wins.append(h)
    return True
u.EnumWindows(CB(each), 0); hwnd = ctypes.c_void_p(wins[0]); u.MoveWindow(hwnd, 0, 0, 1280, 800, True)
def front():
    u.GetForegroundWindow.restype = ctypes.c_void_p
    for _ in range(8):
        fg = u.GetForegroundWindow()
        if fg in wins: return
        if fg: u.ShowWindow(ctypes.c_void_p(fg), 6)
        u.keybd_event(0x12, 0, 0, 0); u.keybd_event(0x12, 0, 2, 0); u.SetForegroundWindow(hwnd); time.sleep(.7)
def click(x, y, wait=2.5):
    r = (ctypes.c_long * 4)(); u.GetWindowRect(hwnd, r); u.SetCursorPos(r[0] + x, r[1] + y); time.sleep(.2); u.mouse_event(2, 0, 0, 0, 0); u.mouse_event(4, 0, 0, 0, 0); time.sleep(wait)
def shot(name):
    subprocess.run(['powershell', '-NoProfile', '-Command', "Add-Type -A System.Windows.Forms,System.Drawing;$b=[Windows.Forms.Screen]::PrimaryScreen.Bounds;$i=New-Object Drawing.Bitmap $b.Width,$b.Height;$g=[Drawing.Graphics]::FromImage($i);$g.CopyFromScreen(0,0,0,0,$i.Size);$i.Save('%s')" % (out / (name + '.png'))])
front(); print('api', ascii(call('create_group', path=str(repo), name='Loja'))); call('focus', group='Loja')
t = call('start_agent', group='Loja', agent='codex', focus=True); print(ascii(t)); t = t['terminal']; time.sleep(6)
call('send_input', terminal=t, text='Troque a linha 2', enter=True); time.sleep(12)
print(ascii(json.dumps(call('read_terminal', terminal=t), ensure_ascii=False)[-600:]))
recs = [r for f in (cfg / 'request-undo').glob('*/records.json') for r in json.loads(f.read_text(encoding='utf8'))['records']]; print(ascii([(r.get('title'), bool(r.get('after'))) for r in recs]))
R = lambda n: (repo / n).read_bytes() if (repo / n).exists() else None
ok('o agente mudou os arquivos', b'do agente' in R('Relatório.txt') and R('apagado.txt') is None and R('src/ação/novo.txt'))
ok('guardou o pedido com o texto', recs and recs[-1].get('title') == 'Troque a linha 2' and recs[-1].get('after'), recs)
(repo / 'Relatório.txt').write_bytes(R('Relatório.txt').replace(b'linha 11\r\n', b'minha\r\n'))
# Outro programa segura preso.txt: deixa ler, nao deixa trocar.
k = ctypes.windll.kernel32; k.CreateFileW.restype = ctypes.c_void_p
h = k.CreateFileW(str(repo / 'preso.txt'), 0x80000000, 1, None, 3, 0, None); print('preso', h)
front(); print(call('run_app_command', id='UndoRequest')); time.sleep(3); shot('1-lista'); click(1048, 583, 4); shot('2-desfeito')
ok('voltou o que podia', R('Relatório.txt') == crlf.replace(b'linha 11\r\n', b'minha\r\n') and R('apagado.txt') == crlf and R('src/ação/novo.txt') is None and not (repo / 'src').exists(), {n: R(n) for n in ('Relatório.txt', 'apagado.txt', 'src/ação/novo.txt')})
ok('o preso ficou inteiro', b'do agente' in R('preso.txt')); ok('sem sobras', not [f for f in os.listdir(repo) if '.orbit-' in f], os.listdir(repo))
ok('git intacto', state() == g0)
k.CloseHandle(ctypes.c_void_p(h)); click(1048, 583, 4); shot('3-voltou')
ok('voltou atras', b'do agente' in R('Relatório.txt') and b'minha' in R('Relatório.txt') and R('apagado.txt') is None and R('src/ação/novo.txt'), {n: R(n) for n in ('Relatório.txt', 'apagado.txt')})
p.kill(); print('stderr', (out / 'stderr.txt').read_text(errors='replace')[:800]); print('falhas', fails); sys.exit(bool(fails))
