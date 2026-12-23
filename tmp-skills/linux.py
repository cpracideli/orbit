from lab import *
base = HOME; repo = P; claude = HOME / '.claude'; fails = []
for d in ('.claude/skills', '.agents', '.mcp.json'): sh(f'rm -rf {repo / d}')
sh(f'rm -rf {claude}/skills {HOME}/.agents {HOME}/.claude.json')
h = lambda n, d: f'---\r\nname: {n}\r\ndescription: {d}\r\ncampo-novo: {{a: 1}}  # nota\r\n---\r\n\r\nCorpo.\r\n'
def wb(p, t): p.parent.mkdir(parents=True, exist_ok=True); p.write_bytes(t.encode()); return p
apagar = wb(repo / '.claude/skills/apagar/SKILL.md', h('apagar', 'Pasta com outros arquivos')); wb(apagar.parent / 'scripts/a.py', 'print()\n')
editar = wb(claude / 'skills/editar/SKILL.md', h('editar', 'Do usuário, com CRLF')); real = wb(HOME / 'guardadas/juncao/SKILL.md', h('juncao', 'Um atalho')); (claude / 'skills/juncao').symlink_to(real.parent)
wb(repo / '.mcp.json', json.dumps({'mcpServers': {'banco': {'command': 'npx', 'args': ['x', '--token', SECRET], 'env': {'CHAVE': SECRET}}}}))
CFG.mkdir(parents=True, exist_ok=True); (CFG / 'config.toml').write_text('api_access = "full"\nlanguage = "pt"\nglobal_hotkey = false\n')
o = Orbit().start(); time.sleep(1.5); o.call('create_group', path=str(repo), name='Loja'); o.call('focus', group='Loja'); time.sleep(1.5)
ENTER, END, SAVE, MCP = 'Return', 'ctrl+End', 'ctrl+s', 619
def combo(k, wait=.6): o.key(k, pause=wait)
def click(x, y, wait=1): o.click(x, y, pause=wait)
def typed(t): o.type(t, .8)
def shot(n): time.sleep(1.5); o.shot(n)
def panel(q=''): o.key('Escape', 'Escape', 'Escape'); time.sleep(1); o.cmd('OpenLibrary'); time.sleep(2.5); q and typed(q)
in_trash = lambda n: (HOME / f'.local/share/Trash/files/{n}/scripts/a.py').exists()
exec(open('passos.py').read())
ok('nada do projeto rodou', not pathlib.Path('/tmp/EXECUTOU').exists()); ok('segredo fora dos registros', SECRET not in (OUT / 'orbit.log').read_text() and SECRET not in ''.join(x.read_text(errors='replace') for x in CFG.rglob('*') if x.is_file()))
panel(); o.key('Escape'); o.cmd('OpenSettings'); time.sleep(1.5); shot('14-ajustes'); ok('app vivo', o.alive()); o.stop(); summary('linux')
