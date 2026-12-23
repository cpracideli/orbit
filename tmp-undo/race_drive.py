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
def typed(text):
    for c in text: v = 0x20 if c == ' ' else ord(c.upper()); u.keybd_event(v, 0, 0, 0); u.keybd_event(v, 0, 2, 0); time.sleep(.03)
    time.sleep(.6)
R = lambda n, d=repo: (d / n).read_bytes() if (d / n).exists() else None
print(call('run_app_command', id='RaceAgents')); time.sleep(2); typed('troque a linha'); shot('1-nova'); click(893, 345, 1.5); shot('2-confirma')
ok('nada comecou sem confirmar', state() == g0 and not (cfg / 'agent-races.json').exists()); click(858, 404, 18); shot('3-abriu')
race = json.loads((cfg / 'agent-races.json').read_text(encoding='utf8'))[-1]; wt = [pathlib.Path(r['isolation']['worktree']) for r in race['runners']]
print(ascii(race['task']), ascii([str(w) for w in wt])); print(ascii(json.dumps(call('read_terminal', terminal=race['runners'][0]['session']), ensure_ascii=False)[-500:]))
ok('os dois trabalharam', all(b'do agente' in R('Relatório.txt', w) and R('src/ação/novo.txt', w) for w in wt)); ok('projeto intacto', R('Relatório.txt') == crlf)
(repo / 'Relatório.txt').write_bytes(crlf.replace(b'linha 11\r\n', b'minha\r\n'))
call('create_group', path=str(wt[1]), name='Dentro'); call('focus', group='Loja'); time.sleep(3)
front(); print(call('run_app_command', id='CompareAgents')); time.sleep(4); shot('4-compara'); click(1050, 601, 4); shot('5-plano'); click(1060, 601, 5); shot('6-trouxe')
ok('trouxe e juntou com o meu', R('Relatório.txt') == crlf.replace(b'linha 2\r\n', b'do agente\r\n').replace(b'linha 11\r\n', b'minha\r\n') and R('src/ação/novo.txt') and R('apagado.txt') is None, R('Relatório.txt'))
click(840, 601, 2); shot('7-pergunta'); ok('ainda existem', all(w.exists() for w in wt)); click(1070, 605, 15); shot('8-fechou')
ok('worktrees sairam', not any(w.exists() for w in wt), [os.listdir(w) if w.exists() else None for w in wt]); ok('sem sobras ao lado', not [f for f in os.listdir(out) if f.endswith('.orbit')], os.listdir(out))
ok('so a main', g('branch').split() == ['*', 'main'] and len(g('worktree', 'list').splitlines()) == 1, g('branch') + g('worktree', 'list')); ok('git intacto', g('rev-parse', 'HEAD') + g('ls-files', '-s') + g('for-each-ref') == g0)
print(json.loads((cfg / 'agent-races.json').read_text(encoding='utf8'))[-1]['runners'][1].get('removed'))
p.kill(); print('stderr', (out / 'stderr.txt').read_text(errors='replace')[:800]); print('falhas', fails); sys.exit(bool(fails))
