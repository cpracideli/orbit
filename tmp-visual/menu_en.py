from cena import *
o = abre('theme = "orbit-light"\n'.replace('orbit', 'orbit')); (CFG / 'config.toml').write_text((CFG / 'config.toml').read_text().replace('"pt"', '"en"')); time.sleep(3)
direito(o, 'dev'); o.look('en-atual', .4); o.move(260, linha(ATUAL, 'Track', Y['dev'])); o.look('en-tracking', .6); o.esc(1)
direito(o, 'o/main'); o.look('en-remota', .4); o.esc(1)
sh(f'xdotool windowsize {o.win} 840 520'); time.sleep(1.5); o.click(150, 391, 3, .6); o.move(260, 400); o.look('en-pequena', .5)
print('vivo', o.alive()); o.stop(); mock.kill()
