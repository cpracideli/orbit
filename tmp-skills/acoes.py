from lab import *
import tomllib
pathlib.Path('/tmp/big').mkdir(exist_ok=True); CFG.mkdir(parents=True, exist_ok=True)
(CFG / 'config.toml').write_text('api_access = "full"\nlanguage = "pt"\nglobal_hotkey = false\n')
pathlib.Path("/tmp/big").mkdir(exist_ok=True)
o = Screen().start(); time.sleep(2)
o.call('create_group', path=str(P), name='Loja'); o.call('focus', group='Loja'); time.sleep(1.5); o.key('Escape')
act = o.act
opened = lambda: o.cmd('OpenLibrary') and time.sleep(1.5)
# 1. criar
opened(); o.hit('Nova', 'skill', name='lista'); time.sleep(.5); o.type('Revisar Preços: já'); o.look('form-nome')
o.hit('Gemini', name='form-para', below=200)
d = o.find('Descrição', name='form-desc', below=300); o.click(int(d[0]) + 60, int(d[1]) + 26); o.type('Confere preços: "cheios" # e promoções'); o.look('form-pronto')
o.hit('Criar', name='form-criar', below=300); time.sleep(1.5); o.look('criada-no-editor')
f = HOME / 'loja/.agents/skills/revisar-precos-ja/SKILL.md'
ok('skill criada no lugar escolhido', f.exists(), list((HOME / 'loja/.agents').rglob('*')))
print(f.read_text() if f.exists() else '')
# 2. editar: CRLF e campos que o Orbit não conhece
before = crlf.read_bytes(); opened(); o.type('traduzir'); o.look('busca'); act('traduzir', 'Editar', 'editar'); time.sleep(1.2)
o.click(640, 500); o.key('ctrl+End'); o.type('linha nova'); o.key('ctrl+s'); time.sleep(1); o.look('editado')
after = crlf.read_bytes(); print(after)
ok('editar só acrescenta', after.replace(b'linha nova', b'') .rstrip() == before.rstrip() and b'linha nova' in after, after)
ok('continua com CRLF', b'\n' not in after.replace(b'\r\n', b''))
# 3. alteração não salva impede apagar
o.type(' sem salvar'); opened(); o.type('traduzir'); act('traduzir', 'Apagar', 'apagar-aberta'); o.look('pergunta')
q = o.find('Cancelar', name='confirma-aberta', below=200); o.click(int(q[0]) - 75, int(q[1])); time.sleep(1); o.look('recusa')
ok('não apaga com alteração não salva', crlf.exists())
# 4. apagar pasta inteira vai para a lixeira
o.key('Escape'); o.key('Escape'); o.key('Escape'); opened(); o.type('revisar-pr'); act('revisar-pr', '2 arquivos', 'arquivos'); o.look('arquivos-abertos')
act('revisar-pr', 'Apagar', 'apagar-pasta'); o.look('pergunta-pasta'); q = o.find('Cancelar', name='confirma-pasta', below=200)
o.click(int(q[0]) - 75, int(q[1])); time.sleep(1.5); o.look('apagada')
trash = HOME / '.local/share/Trash/files'
ok('pasta saiu do projeto', not (HOME / 'loja/.claude/skills/revisar-pr').exists())
ok('pasta inteira na lixeira', (trash / 'revisar-pr/scripts/lista.py').exists(), sh(f'find {HOME}/.local -maxdepth 6; ls -a {P}', check=False))
# 5. atalho: o original fica
o.key('Escape'); o.key('Escape'); opened(); o.type('changelog'); act('changelog', 'Apagar', 'apagar-atalho'); q = o.find('Cancelar', name='confirma-atalho', below=200)
o.click(int(q[0]) - 75, int(q[1])); time.sleep(1.2); o.look('atalho-apagado')
ok('atalho saiu e o original ficou', not (HOME / '.agents/skills/changelog').is_symlink() and (HOME / 'guardadas/changelog/SKILL.md').exists())
# 6. arquivo de configuração pergunta antes
o.key('Escape'); o.key('Escape'); opened(); o.hit('MCP', name='mcp', below=70); act('figma', 'Abrir arquivo', 'mcp-abrir'); o.look('mcp-pergunta')
ok('nada do projeto rodou', not pathlib.Path('/tmp/EXECUTOU').exists()); ok('app vivo', o.alive())
ok('segredo fora dos registros', SECRET not in (OUT / 'orbit.log').read_text() and SECRET not in ''.join(p.read_text(errors='replace') for p in CFG.rglob('*') if p.is_file()))
o.stop(); summary('acoes')
