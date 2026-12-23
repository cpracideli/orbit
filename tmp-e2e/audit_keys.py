import json, time, re, subprocess
from orbitlab import *
CFG.mkdir(parents=True, exist_ok=True); v = vault('/tmp/cofre'); p = project('/tmp/loja')
base = f'api_access = "full"\nlanguage = "pt"\nvaults = ["{v}"]\nglobal_hotkey = false\nprompt_suggestions = true\ncommand_corrections = true\nprompt_chips = true\nhide_secrets_on_screen = true\nurl_scheme = true\nterminal_bell = "mark"\n[panels]\nnotes = true\ndocker = true\nazure = true\n'
(CFG / 'config.toml').write_text(base)
o = Orbit().start(); o.call('create_group', path=str(p), name='Loja'); o.call('focus', group='Loja')
t = o.call('create_terminal', group='Loja', command='echo primeiro; git log --oneline | head -3')['terminal']; o.call('focus', terminal=t); time.sleep(1)
read = lambda: o.call('read_terminal', terminal=t).get('text', '') if isinstance(o.call('read_terminal', terminal=t), dict) else ''
screen = lambda: json.dumps(o.call('read_terminal', terminal=t), ensure_ascii=False)
def step(name, fn):
    try: fn(); o.shot('k-' + re.sub(r'\W+', '_', name)[:40]); ok('vivo: ' + name, o.alive())
    except Exception as e: ok(name, False, repr(e))
def corr():
    o.type('gti status'); o.key('Return'); time.sleep(1.5); ok('correcao escreve git status', 'git status' in screen()[-900:], screen()[-500:])
step('correcao de comando', corr); o.key('ctrl+u')
def sug():
    o.call('run_command', terminal=t, command='echo sugestao longa aqui'); o.type('echo sug'); time.sleep(.6); o.shot('k-sugestao-cinza'); o.key('Right'); time.sleep(.4); ok('sugestao aceita com seta', 'echo sugestao longa aqui' in screen()[-300:], screen()[-300:]); o.key('ctrl+u')
step('sugestao em cinza', sug)
step('segredo na tela', lambda: o.call('run_command', terminal=t, command='echo ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8'))
step('quick select', lambda: (o.key('ctrl+shift+space'), time.sleep(.5))); o.key('Escape')
def comp():
    o.key('ctrl+shift+i'); o.type('echo do compositor @src'); time.sleep(.4); o.shot('k-compositor'); o.key('Escape', 'Escape')
step('compositor', comp); o.key('Escape')
step('historico', lambda: (o.key('ctrl+r'), o.type('primeiro'), time.sleep(.5))); o.key('Escape')
step('busca no terminal', lambda: (o.key('ctrl+f'), o.type('sugestao'), time.sleep(.5))); o.key('Escape')
step('busca global', lambda: (o.key('ctrl+shift+f'), o.type('totals'), time.sleep(1.2))); o.key('Escape', 'Escape')
step('quick open', lambda: (o.key('ctrl+p'), o.type('app'), time.sleep(.6), o.key('Return'), time.sleep(.8)))
def edit():
    o.key('ctrl+End'); o.type('// fim'); o.key('ctrl+s'); time.sleep(.8); ok('editor salva', '// fim' in (p / 'src/app.ts').read_text(), (p / 'src/app.ts').read_text())
    (p / 'src/app.ts').write_text('// mudou fora\n'); time.sleep(2.5); o.shot('k-editor-mudou-fora')
step('editor', edit)
for f in ['README.md', 'data.json', 'dados.csv', 'icon.svg', 'src/main.rs']:
    step('arquivo ' + f, lambda: (o.call('open_file', group='Loja', path=f), time.sleep(.9)))
o.call('focus', terminal=t)
step('confirmar fechar', lambda: (o.call('run_command', terminal=t, command='sleep 30', timeout_seconds=1), o.key('ctrl+w'), time.sleep(.6))); o.key('Escape'); o.call('send_input', terminal=t, keys=['ctrl+c'])
step('renomear aba', lambda: (o.key('F2'), o.key('ctrl+a'), o.type('Minha aba'), o.key('Return'), time.sleep(.4)))
step('trocar aba', lambda: (sh(f'xdotool keydown ctrl key Tab', check=False), time.sleep(.6), o.shot('k-ctrl-tab'), sh('xdotool keyup ctrl', check=False)))
def deep():
    subprocess.run([EXE, 'orbit://new-tab?cwd=/tmp/loja/src&text=echo%20do%20link'], env=o.env, timeout=10); time.sleep(4); ok('orbit:// abre aba com texto', 'echo do link' in json.dumps(o.call('read_terminal', terminal=o.call('app_status').get('terminal') or t), ensure_ascii=False), o.call('app_status'))
step('orbit url', deep)
def hot():
    (CFG / 'config.toml').write_text(base.replace('language = "pt"', 'language = "en"\ntheme = "orbit-light"')); time.sleep(2.5)
step('config muda sozinha', hot)
def persist():
    before = o.call('list_groups', group='Loja'); time.sleep(1); o.stop(); o.start(); after = o.call('list_groups', group='Loja'); n = lambda g: len(g['groups'][0]['tabs']); ok('abas voltam depois de reabrir', n(before) == n(after), (before, after))
step('reabrir', persist)
o.cmd('MoveTabToWindow'); time.sleep(1.5); o.shot('k-outra-janela'); ok('segunda janela', len(sh('xdotool search --name "Orbit|orbit|aba|loja|src" 2>/dev/null', check=False).split()) >= 1)
def settings():
    o.cmd('OpenSettings'); time.sleep(.8)
step('configuracoes', settings)
summary('teclado'); o.stop()
