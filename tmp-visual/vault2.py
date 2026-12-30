from vcena import *
base(); T2 = home / 'Trabalho'; shutil.rmtree(T2, ignore_errors=True); (T2 / '.obsidian').mkdir(parents=True)
for i in range(40): w(f'Nota {i:02d}.md', f'# Nota {i:02d}\n\ntexto\n', T2)
w('Zona/Fim.md', '# Fim\n', T2); w('Alfa/Comeco.md', '# Comeco\n[[Nota 39]] [z](../Zona/Fim.md)\n', T2)
(loja / '.orbit').mkdir(exist_ok=True)
(loja / '.orbit/project.toml').write_text('schema_version = 1\n\n# notas para os agentes\n[[vault_links]]\nvault = "Notas"\nscope = "folder"\npath = "Projetos"\n')
docs = loja / 'docs'; (docs / 'guia.md').write_text('# Guia\n\n**Negrito** na nota do projeto.\n\nlinha cinco\n')
config(f'vaults = ["{V}", "{T2}", "{docs}"]\nnotes_template = "{V}/Projetos/Roteiro.md"\n' + ('theme = "Orbit Paper"\n' if TEMA != 'dark' else ''))
o = App(env=env).start(); sh(f'xdotool windowsize {o.win} {W} {H}'); time.sleep(1.5); o.esc(1)
o.call('create_group', path=str(loja), name='Loja'); o.call('focus', group='Loja'); o.run('ToggleNotes', 2); o.look('tres-vaults')
import sys as s_
TOP = int(os.environ.get('TOP', '0')) or None
print(o.call('open_file', group='Loja', path='docs/guia.md', line=5)); o.look('pelo-api'); o.type('X'); time.sleep(2); ok('abre como nota, na linha pedida', 'Xlinha cinco' in (docs / 'guia.md').read_text(), (docs / 'guia.md').read_text())
o.click(26, 142); time.sleep(1); o.look('explorador')
print('vivo', o.alive()); o.stop(); mock.kill(); summary('vault2')
