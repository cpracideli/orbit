from base import *
import random, base64, glob
REM = pathlib.Path('/tmp/remotos'); BIN = pathlib.Path('/tmp/bin'); BIN.mkdir(exist_ok=True); shutil.copy('gh', BIN / 'gh'); os.chmod(BIN / 'gh', 0o755)
def bare(path, big=0):
    d = REM / path; d.parent.mkdir(parents=True, exist_ok=True); w = pathlib.Path('/tmp/w'); shutil.rmtree(w, ignore_errors=True); w.mkdir()
    (w / 'README.md').write_text(f'# {d.name}\n'); (w / 'src').mkdir(); (w / 'src/ação.txt').write_text('oi\n')
    for i in range(big): (w / f'src/dados{i}.bin').write_bytes(random.Random(i).randbytes(60000))
    sh('git init -q -b main && git add . && git -c user.name=Ana -c user.email=a@x commit -qm Primeiro', cwd=w); sh(f'git clone -q --bare {w} "{d}"'); sh(f'git -C "{d}" config http.receivepack false')
bare('dev.azure.com/andritz/Vendas/_git/portal', 60); bare('dev.azure.com/andritz/Vendas/_git/loja'); bare('dev.azure.com/andritz/Gestão de Turbinas/_git/Medições de campo'); bare('github.com/caio/orbit.git'); bare('github.com/caio/loja-web.git', 30)
bare('github.com/publico/aberto.git')
R = [('caio/orbit', 'Terminal workspace em Rust', False), ('caio/loja-web', 'Loja de peças', True), ('caio/agent-control-expo', '', True), ('acme/pagamentos-api', 'API de cobrança', True), ('acme/site-institucional', None, False)] + [(f'acme/servico-{i:02d}', 'Serviço interno', True) for i in range(30)]
pathlib.Path('/tmp/repos.json').write_text(json.dumps([{'full_name': n, 'description': d, 'private': p, 'clone_url': f'https://github.com/{n}.git', 'ssh_url': f'git@github.com:{n}.git'} for n, d, p in R])); pathlib.Path('/tmp/gh-token').write_text('gh-valido')
srv = subprocess.Popen([sys.executable, 'server.py']); time.sleep(1)
proj = home / 'projetos'; proj.mkdir(); app0 = project(proj / 'pagamentos'); (home / '.gitconfig').write_text('[user]\n\tname = Ana\n\temail = ana@example.com\n')
E2 = {**env, 'PATH': f'{BIN}:' + os.environ['PATH'], 'GIT_SSL_CAINFO': '/tmp/tls/cert.pem', 'ORBIT_AZURE_DEVOPS_BASE_URL': 'http://127.0.0.1:8901'}
LANG = os.environ.get('IDIOMA', 'pt')
def groups(): return {g['name']: g for g in o.call('list_groups')['groups']}
def screen(): return next(g['name'] for g in o.call('list_groups')['groups'] if g.get('on_screen'))
def start(token=None):
    global o
    CONF2 = CONF.replace('"pt"', f'"{LANG}"'); (CFG / 'config.toml').write_text(CONF2)
    e = {**E2, **({'AZURE_DEVOPS_EXT_PAT': token} if token else {})}
    n = o.n if 'o' in globals() else 0
    o = App(env=e).start(); o.n = n; sh(f'xdotool windowsize {o.win} {W} {H}', check=False); time.sleep(2); o.esc(1)
    if TEMA == 'light' and time.sleep(0) is None: o.run('SelectTheme("orbit-light")')
    if 'pagamentos' not in groups(): o.call('create_group', path=str(app0), name='pagamentos', focus=True)
    return o
def clone(): r = o.run('CloneRepository'); time.sleep(1); return r
def field(text): o.key('ctrl+a'); o.type(text)
def git(d, c): return sh(f'git -C "{d}" {c}', check=False).strip()
def procs(): return [l for l in sh('ps -eo pid,args').splitlines() if 'git' in l and 'clone' in l and 'ps -eo' not in l and 'http-backend' not in l]
P = os.environ.get('PARTE', 'a')
start('azpat-valido' if P in 'cd' else None); o.look('antes')
if P == 'a':
    # GitHub: lista, busca, onde, clona
    clone(); o.look('github-lista', 1.5); o.key(*['Down'] * 9); o.look('github-setas'); field('pecas'); o.look('github-busca'); o.key('Return'); o.look('onde')
    o.key('Return'); done = o.until(lambda: 'loja-web' in groups(), 40); ok('github privado clonado e adicionado', done, open('/tmp/server.log').read()[-600:]); o.look('github-pronto')
    d = proj / 'loja-web'; ok('na pasta ao lado', (d / 'src/ação.txt').is_file()); ok('na tela', screen() == 'loja-web', screen()); ok('origin sem token', git(d, 'remote get-url origin') == 'https://github.com/caio/loja-web.git', git(d, 'remote get-url origin')); ok('config sem token', 'valido' not in (d / '.git/config').read_text() and 'credential' not in (d / '.git/config').read_text(), (d / '.git/config').read_text())
    # ja existe
    clone(); time.sleep(1.5); field('acme/pagamentos-api'); o.look('digitado'); field('caio/loja-web'); o.look('ja-no-orbit'); o.key('Return'); o.look('ja-no-orbit-onde'); o.key('Return'); o.look('mesma-pasta'); (o.key('Escape'), time.sleep(.6), o.key('Escape'), time.sleep(.6))
    # pasta ocupada
    (proj / 'orbit').mkdir(); (proj / 'orbit/meu.txt').write_text('importante'); clone(); time.sleep(1); field('https://github.com/caio/orbit/tree/main'); o.key('Return'); time.sleep(.8); o.key('Return'); o.look('pasta-ocupada', 1.5); ok('pasta ocupada intacta', (proj / 'orbit/meu.txt').read_text() == 'importante' and len(list((proj / 'orbit').iterdir())) == 1); (o.key('Escape'), time.sleep(.6), o.key('Escape'), time.sleep(.6))
    # github recusa o login
    pathlib.Path('/tmp/gh-token').write_text('gh-errado'); clone(); time.sleep(1); field('caio/orbit'); o.key('Return'); time.sleep(.8); o.key('Tab'); time.sleep(.4); field('orbit-dois'); o.key('Return'); o.look('github-login', 3); ok('recusado nao deixa pasta', not (proj / 'orbit-dois').exists()); pathlib.Path('/tmp/gh-token').write_text('gh-valido'); o.key('Return'); ok('tenta de novo e clona', o.until(lambda: 'orbit-dois' in groups(), 20)); time.sleep(1)
    o.stop()
if P == 'b':
    # gh sem conta, mas publico clona
    pathlib.Path('/tmp/gh-sem-conta').write_text('x'); clone(); o.look('gh-sem-conta', 1.5); 
    # Azure sem token
    o.key('Tab'); o.look('azure-org'); o.type('andritz'); o.key('Return'); o.look('azure-sem-token', 1.5); o.esc(1); os.remove('/tmp/gh-sem-conta')
    clone(); time.sleep(1); field('https://andritz@dev.azure.com/andritz/Vendas/_git/loja'); o.key('Return'); time.sleep(.8); o.key('Return'); o.look('azure-login', 3); ok('azure sem login nao deixa pasta', not (proj / 'loja').exists()); (o.key('Escape'), time.sleep(.6), o.key('Escape'), time.sleep(.6)); o.stop()
    # Azure com token
    start('azpat-valido'); clone(); time.sleep(1); 
    if True: o.key('Tab'); time.sleep(.5); field('andritz'); o.key('Return')
    o.look('azure-lista', 2); field('medicoes'); o.look('azure-busca'); o.key('Return'); o.look('azure-onde'); o.key('Return'); ok('azure com espaco e acento', o.until(lambda: 'Medições de campo' in groups(), 20), open('/tmp/server.log').read()[-900:]); d = proj / 'Medições de campo'; ok('origin do azure limpo', git(d, 'remote get-url origin') == 'https://dev.azure.com/andritz/Gest%C3%A3o%20de%20Turbinas/_git/Medi%C3%A7%C3%B5es%20de%20campo', git(d, 'remote get-url origin')); time.sleep(1)
    o.stop()
if P == 'c':
    # andamento, segundo plano, cancelar
    pathlib.Path('/tmp/lento').write_text('0.05'); clone(); time.sleep(1.5); field('https://dev.azure.com/andritz/Vendas/_git/portal'); o.key('Return'); time.sleep(.8); o.key('Return'); o.look('andamento', 2); p = procs(); ok('token fora da linha de comando', p and not any('azpat' in l for l in p), p); print(p[:1]); o.key('Escape'); time.sleep(.5); o.run('ToggleSidebar'); o.look('segundo-plano', 1); antes = screen(); ok('termina em segundo plano', o.until(lambda: 'portal' in groups(), 60)); ok('nao toma a tela', screen() == antes, screen()); o.look('segundo-plano-pronto')
    pathlib.Path('/tmp/lento').write_text('0.2'); clone(); time.sleep(1.5); field('https://dev.azure.com/andritz/Vendas/_git/portal'); o.key('Return'); time.sleep(.8); o.key('Tab'); time.sleep(.4); field('portal-dois'); o.key('Return'); time.sleep(3); o.look('cancelar-antes'); x = (W // 2 + 250, None); g = [l for l in procs()]; o.cancel_at = None
    import re
    o.click(int(os.environ.get('CX', 866)), int(os.environ.get('CY', 282))); o.look('cancelado', 2.5); ok('cancelado limpa a pasta', not (proj / 'portal-dois').exists(), list(proj.iterdir())); ok('cancelado encerra o git', not procs(), procs())
    if (proj / 'portal-dois').exists(): o.until(lambda: 'portal-dois' in groups(), 60)
    (o.key('Escape'), time.sleep(.6), o.key('Escape'), time.sleep(.6)); os.remove('/tmp/lento')
    # rede cai no meio
    pathlib.Path('/tmp/cai').write_text('x'); clone(); time.sleep(1.5); field('https://dev.azure.com/andritz/Vendas/_git/portal'); o.key('Return'); time.sleep(.8); o.key('Tab'); time.sleep(.4); field('portal-tres'); o.key('Return'); o.look('rede-caiu', 4); ok('rede caiu limpa a pasta', not (proj / 'portal-tres').exists()); os.remove('/tmp/cai'); o.key('Return'); ok('depois da queda clona', o.until(lambda: 'portal-tres' in groups(), 30)); time.sleep(1)
    o.stop()
if P == 'd':
    # senha dentro do endereco
    clone(); time.sleep(1); field('https://x:azpat-valido@dev.azure.com/andritz/Vendas/_git/loja'); o.look('senha-no-endereco'); o.key('Return'); time.sleep(.8); o.key('Return'); ok('senha no endereco clona', o.until(lambda: 'loja' in groups(), 20)); ok('e nao fica no projeto', 'azpat' not in (proj / 'loja/.git/config').read_text()); time.sleep(1)
    # formulario do novo workspace e paleta
    o.run('NewWorkspace'); o.look('formulario'); o.stop()
leaks = sh('grep -rlE "azpat-valido|gh-valido" /tmp/cfg /tmp/casa/projetos 2>/dev/null', check=False).split(); ok('nenhum token em disco', not leaks, leaks); ok('nenhum token em url', 'url-com-token' not in open('/tmp/server.log').read())
print(open('/tmp/server.log').read()[-3000:]); srv.kill(); mock.kill(); summary('clonar')
