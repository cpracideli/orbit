base = ''.join('linha %d\n' % i for i in range(1, 31))
(repo / 'texto.txt').write_text(base, encoding='utf8', newline=''); (repo / 'src').mkdir(); (repo / 'src' / 'codigo.txt').write_text('um\ndois\n', encoding='utf8', newline='')
g('add', '.'); g('commit', '-qm', 'dois'); (cfg / 'state.json').write_text('{"news_seen": 1}', encoding='utf8')
