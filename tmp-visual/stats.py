import json, os
from orbitlab import *
import demo
TEMA = os.environ.get('TEMA', 'dark')
home = pathlib.Path('/tmp/casa'); shutil.rmtree(home, ignore_errors=True); home.mkdir(parents=True); shutil.rmtree(CFG, ignore_errors=True); CFG.mkdir(parents=True)
os.environ['HOME'] = str(home); sh('git config --global user.name Demo; git config --global user.email demo@loja.exemplo')
repos = {'loja': demo.write(home / 'loja-demo'), 'grande': demo.write(home / 'grande', days=3000, scale=float(os.environ.get('GRANDE', '18'))), 'parado': demo.write(home / 'parado', days=40)}
# An idle repository: every commit two years back.
sh("git init -q -b main /tmp/casa/vazio"); sh("rm -rf parado && git init -q -b main parado", cwd=home)
for i in range(5): sh(f'GIT_AUTHOR_DATE="2023-0{i+3}-10T1{i}:00:00-0300" git commit -q --allow-empty -m c{i}', cwd=home / 'parado')
LANG = ('en' if TEMA == 'light' else 'pt')
(CFG / 'config.toml').write_text(f'api_access = "full"\nlanguage = "{LANG}"\nglobal_hotkey = false\n')
o = Orbit(env={'HOME': str(home)}).start(); n = 0
def size(w, h): sh(f'xdotool windowsize {o.win} {w} {h}', check=False); time.sleep(1.5)
def look(name, wait=1.0):
    global n; time.sleep(wait); n += 1; o.shot(f'{n:02d}-{name}')
size(1600, 1000); o.key('Escape')
if TEMA == 'light': print(o.cmd('SelectTheme("orbit-light")'))
for name, p in [('Loja', 'loja-demo'), ('Grande', 'grande'), ('Parado', 'parado'), ('Vazio', 'vazio')]: print(o.call('create_group', path=str(home / p), name=name))
o.call('focus', group='Loja'); o.cmd('OpenGitArea'); time.sleep(2)
for step in json.loads(open('PASSOS').read()):
    kind, *a = step
    if kind == 'click': o.click(*a)
    elif kind == 'move': o.move(*a)
    elif kind == 'key': o.key(a[0])
    elif kind == 'type': o.type(a[0])
    elif kind == 'cmd': print(o.cmd(a[0]))
    elif kind == 'group': print(o.call('focus', group=a[0])); time.sleep(1); print(o.cmd('OpenGitArea')); time.sleep(1.5)
    elif kind == 'look': look(*a)
    elif kind == 'wait': time.sleep(a[0])
    elif kind == 'scroll': sh(f'xdotool mousemove {a[0]} {a[1]} click --repeat {a[2]} --delay 30 {a[3] if len(a) > 3 else 5}', check=False); time.sleep(.6)
    elif kind == 'size': size(*a)
    elif kind == 'sh': print(sh(a[0], cwd=home, check=False))
    elif kind == 'cpu':
        t = sh(f"ps -o cputimes= -p {o.p.pid}").strip(); m = sh(f"ps -o rss= -p {o.p.pid}").strip(); print('cpu s', t, 'rss KB', m)
print('vivo', o.alive()); o.stop()
