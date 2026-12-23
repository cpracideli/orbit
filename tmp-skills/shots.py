from lab import *
pathlib.Path('/tmp/big').mkdir(exist_ok=True)
CFG.mkdir(parents=True, exist_ok=True)
(CFG / 'config.toml').write_text('api_access = "full"\nlanguage = "pt"\nglobal_hotkey = false\n')
o = Screen().start(); time.sleep(3); o.look('inicio')
print(o.call('list_groups')); 
r = o.call('create_group', path=str(P), name='Loja'); print(r); o.call('focus', group='Loja'); time.sleep(2)
o.key('Escape'); o.look('grupo')
print(o.cmd('OpenLibrary')); time.sleep(2); o.look('skills')
for t in ('Agentes', 'Comandos', 'Instruções', 'MCP', 'Hooks', 'Skills'):
    o.hit(t, name='antes-' + t, below=70); o.look('aba-' + t)
print(pathlib.Path('/tmp/EXECUTOU').exists()); o.stop()
