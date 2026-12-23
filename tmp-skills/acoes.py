from lab import *
import tomllib
pathlib.Path('/tmp/big').mkdir(exist_ok=True); CFG.mkdir(parents=True, exist_ok=True)
(CFG / 'config.toml').write_text('api_access = "full"\nlanguage = "pt"\nglobal_hotkey = false\n')
o = Screen().start(); time.sleep(2)
o.call('create_group', path=str(P), name='Loja'); o.call('focus', group='Loja'); time.sleep(1.5); o.key('Escape')
def act(item, label, name):
    a = o.find(item, name=name, below=200)
    if not a: return ok(f'{label} {item}', False, 'item fora da tela')
    b = [h for n in range(12) if (h := near(label, n))]
    at = min(b, key=lambda h: abs(h[1] - a[1] - 14)); o.click(int(at[0]), int(at[1]), pause=.8); return True
def near(label, n):
    ws = near.words if n else None
    if ws is None:
        big = OUT / (o.last + '.png'); keep = big.read_bytes(); big.write_bytes(pathlib.Path('/tmp/big', o.last + '.png').read_bytes()); near.words = ws = words(o.last); big.write_bytes(keep)
    hits = [(w[1] / 2 + w[3] / 4, w[2] / 2 + w[4] / 4) for w in ws if w[0].strip('.,') == label]
    return hits[n] if n < len(hits) else None
opened = lambda: o.cmd('OpenLibrary') and time.sleep(1.5)
# 1. criar
opened(); o.hit('Nova', 'skill', name='lista'); time.sleep(.5); o.type('Revisar Preços: já'); o.look('form-nome')
o.hit('Codex', name='form-para', below=200); o.key('Tab'); o.look('form-codex')
d = o.find('O', 'que', 'faz', name='form-desc') or o.find('Descrição', name='form-desc2'); 
o.click(int(d[0]), int(d[1])); o.type('Confere preços: "cheios" # e promoções'); o.look('form-pronto')
o.hit('Criar', 'e', name='form-criar'); time.sleep(1.5); o.look('criada-no-editor')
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
o.hit('Apagar', nth=1, name='confirma-aberta', below=200); time.sleep(1); o.look('recusa')
ok('não apaga com alteração não salva', crlf.exists())
# 4. apagar pasta inteira vai para a lixeira
o.key('Escape'); o.key('Escape'); o.key('Escape'); opened(); o.type('revisar-pr'); act('revisar-pr', 'arquivos', 'arquivos'); o.look('arquivos-abertos')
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
o.key('Escape'); o.key('Escape'); opened(); o.hit('MCP', name='mcp', below=70); act('figma', 'arquivo', 'mcp-abrir'); o.look('mcp-pergunta')
ok('nada do projeto rodou', not pathlib.Path('/tmp/EXECUTOU').exists()); ok('app vivo', o.alive())
ok('segredo fora dos registros', SECRET not in (OUT / 'orbit.log').read_text() and SECRET not in ''.join(p.read_text(errors='replace') for p in CFG.rglob('*') if p.is_file()))
o.stop(); summary('acoes')
