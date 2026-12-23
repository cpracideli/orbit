(repo / 'grande.txt').write_text(''.join('linha %d\n' % i for i in range(1, 401)), encoding='utf8')
(repo / 'nota.md').write_text('# Nota\n', encoding='utf8')
g('add', '.'); g('commit', '-qm', 'dois'); g('branch', 'outra'); (cfg / 'state.json').write_text('{"news_seen": 1}', encoding='utf8')
