"""Helpers to drive a real Orbit window under Xvfb: local API + xdotool + screenshots."""
import json, os, subprocess, sys, time, urllib.request, pathlib, shutil, textwrap
OUT = pathlib.Path(os.environ.get('LAB_OUT', '/tmp/out')); OUT.mkdir(parents=True, exist_ok=True)
CFG = pathlib.Path(os.environ.get('ORBIT_CONFIG_DIR', '/tmp/cfg'))
EXE = os.environ.get('ORBIT_EXE', './orbit')
RESULTS = []
def sh(cmd, cwd=None, check=True, **k):
    return subprocess.run(cmd, shell=True, cwd=cwd, check=check, text=True, capture_output=True, **k).stdout
def ok(name, cond, extra=''):
    RESULTS.append((bool(cond), name)); print(('ok   ' if cond else 'FAIL ') + name + ('' if cond else '  ' + str(extra)[:700]), flush=True); return cond
class Orbit:
    def __init__(self, cfg=CFG, env=None, size='1500x950'):
        self.cfg = pathlib.Path(cfg); self.env = {**os.environ, 'ORBIT_CONFIG_DIR': str(cfg), 'ICED_BACKEND': 'tiny-skia', 'ORBIT_NO_UPDATE_CHECK': '1', 'WINIT_UNIX_BACKEND': 'x11', **(env or {})}
        self.env.pop('WAYLAND_DISPLAY', None); self.p = None; self.win = None
    def start(self, wait=30):
        (self.cfg / 'api.json').unlink(missing_ok=True)
        self.log = open(OUT / 'orbit.log', 'a')
        self.p = subprocess.Popen([EXE], env=self.env, stdout=self.log, stderr=self.log)
        for _ in range(wait * 5):
            if (self.cfg / 'api.json').exists(): break
            time.sleep(.2)
        for _ in range(50):
            ids = sh(f'xdotool search --pid {self.p.pid} 2>/dev/null || xdotool search --name Orbit', check=False).split()
            if ids: self.win = ids[-1]; break
            time.sleep(.2)
        time.sleep(1); self.focus(); return self
    def focus(self): sh(f'xdotool windowfocus {self.win}', check=False)
    def stop(self):
        self.p.terminate()
        try: self.p.wait(10)
        except Exception: self.p.kill()
    def alive(self): return self.p.poll() is None
    def call(self, tool, timeout=60, **args):
        info = json.loads((self.cfg / 'api.json').read_text())
        req = urllib.request.Request(info['url'] + '/v1/call', json.dumps({'tool': tool, 'arguments': args}).encode(), {'Authorization': 'Bearer ' + info['token'], 'Content-Type': 'application/json'})
        try:
            with urllib.request.urlopen(req, timeout=timeout) as r: d = json.load(r)
        except urllib.error.HTTPError as e: d = json.load(e)
        return d.get('result') if d.get('ok') else {'error': d.get('error')}
    def cmd(self, id): return self.call('run_app_command', id=id)
    def key(self, *keys, pause=.25):
        for k in keys: sh(f'xdotool key --window {self.win} --clearmodifiers {k}', check=False); time.sleep(pause)
    def type(self, text, pause=.3): subprocess.run(['xdotool', 'type', '--window', self.win, '--delay', '12', text]); time.sleep(pause)
    def click(self, x, y, button=1, pause=.3): sh(f'xdotool mousemove {x} {y} click {button}', check=False); time.sleep(pause)
    def move(self, x, y, pause=.3): sh(f'xdotool mousemove {x} {y}', check=False); time.sleep(pause)
    def shot(self, name):
        f = OUT / (name + '.png'); sh(f'import -window root {f}', check=False); return f
def project(path):
    p = pathlib.Path(path); shutil.rmtree(p, ignore_errors=True); (p / 'src').mkdir(parents=True); (p / 'docs').mkdir()
    W = lambda f, t: (p / f).write_text(textwrap.dedent(t).lstrip('\n'))
    W('src/main.rs', '''
        use std::collections::HashMap;
        /// Soma os pedidos por cliente.
        fn totals(orders: &[(String, f64)]) -> HashMap<String, f64> {
            let mut map = HashMap::new();
            for (name, value) in orders { *map.entry(name.clone()).or_insert(0.0) += value; }
            map
        }
        fn main() { println!("{:?}", totals(&[("ana".into(), 10.0)])); }
        ''')
    W('src/app.ts', 'export const soma = (a: number, b: number): number => a + b;\nconsole.log(soma(1, 2));\n')
    W('README.md', '# Loja\n\nUm projeto de **teste**.\n\n- item um\n- item dois\n\n```bash\nls -la\n```\n')
    W('package.json', '{"name":"loja","scripts":{"build":"echo build ok","test":"echo test ok"}}\n')
    W('Makefile', 'all:\n\techo make ok\nlint:\n\techo lint\n'); W('justfile', 'deploy:\n    echo deploy\n')
    W('Cargo.toml', '[package]\nname = "loja"\nversion = "0.1.0"\nedition = "2021"\n')
    W('data.json', '{"nome": "Loja", "itens": [1, 2, {"a": true}]}\n'); W('dados.csv', 'nome,valor\nAna,10\nBia,20\n')
    W('icon.svg', '<svg xmlns="http://www.w3.org/2000/svg" width="80" height="80"><circle cx="40" cy="40" r="30" fill="tomato"/></svg>\n')
    W('.gitignore', '.env\n.env.local\nnode_modules/\n'); W('.env', 'CHAVE=local\n')
    g = lambda c: sh('git -c user.name=Ana -c user.email=ana@example.com ' + c, cwd=p)
    g('init -q -b main'); sh('git config user.name Ana; git config user.email ana@example.com', cwd=p)
    g('add .'); g('commit -qm "Primeiro commit"'); g('checkout -qb feature/login'); W('src/login.rs', 'pub fn login() -> bool { true }\n'); g('add .'); g('commit -qm "Login"')
    g('checkout -q main'); W('docs/guia.md', '# Guia\n'); g('add .'); g('commit -qm "Guia"'); g('merge -q --no-ff feature/login -m "Mescla login"'); g('tag v0.1.0')
    g('checkout -qb fix/total'); W('src/app.ts', 'export const soma = (a: number, b: number): number => a + b + 0;\n'); g('commit -qam "Ajusta soma"'); g('checkout -q main')
    (p / 'README.md').write_text('# Loja\n\nUm projeto de **teste** alterado.\n\n- item um\n- item tres\n'); (p / 'novo.txt').write_text('arquivo novo\n')
    return p
def vault(path):
    v = pathlib.Path(path); (v / '.obsidian').mkdir(parents=True, exist_ok=True); (v / 'Ideias').mkdir(exist_ok=True)
    (v / 'Inicio.md').write_text('---\ntags: [orbit]\n---\n# Inicio\n\nVeja [[Plano]] e #projeto/orbit.\n\n```bash\necho da nota {{nome:mundo}}\n```\n'); (v / 'Ideias/Plano.md').write_text('# Plano\n\nVolta para [[Inicio]].\n')
    return v
def summary(title):
    bad = [n for c, n in RESULTS if not c]
    print(f'\n{title}: {len(RESULTS) - len(bad)} ok, {len(bad)} falhas'); [print('  -', b) for b in bad]
    (OUT / 'summary.json').write_text(json.dumps([{'ok': c, 'name': n} for c, n in RESULTS], ensure_ascii=False, indent=1))
