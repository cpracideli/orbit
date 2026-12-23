from lab import *
pathlib.Path('/tmp/big').mkdir(exist_ok=True); CFG.mkdir(parents=True, exist_ok=True)
for name, extra in (('claro', 'theme = "orbit-light"\nlanguage = "pt"\n'), ('ingles', 'language = "en"\n')):
    (CFG / 'config.toml').write_text('api_access = "full"\nglobal_hotkey = false\n' + extra)
    o = Screen().start(); time.sleep(2); o.call('create_group', path=str(P), name='Loja'); o.call('focus', group='Loja'); time.sleep(1); o.key('Escape')
    if name == 'ingles': sh(f'xdotool windowsize {o.win} 800 600', check=False); time.sleep(1.5)
    o.cmd('OpenLibrary'); time.sleep(1.5); o.look(name + '-lista')
    o.hit('Instruções' if name == 'claro' else 'Instructions', name=name + '-i', below=70)
    o.hit('Novas' if name == 'claro' else 'New', name=name + '-n', below=150); o.look(name + '-form')
    if name == 'claro':
        o.key('Escape'); o.key('Escape'); o.cmd('OpenSettings'); time.sleep(2.5); o.hit('Agentes', name='ajustes'); time.sleep(1.5); o.look('ajustes-agentes')
        r = [o.click(700, 450, button=5, pause=.1) for _ in range(6)]; time.sleep(.6); r = o.hit('Abrir', name='ajustes-abrir', below=100); time.sleep(1); o.look('ajustes-abriu')
    ok(name, o.alive()); o.stop(); time.sleep(1)
summary('estilos')
