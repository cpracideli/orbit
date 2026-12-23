from pathlib import Path
# criar para o usuario
panel(); click(994, 191); click(438, 241); typed(''); click(400, 360); typed('Revisar tela'); click(400, 423); typed('Confere a tela'); shot('1-form'); click(989, 485, 2); shot('2-criada')
f = claude / 'skills/revisar-tela/SKILL.md'; ok('criou a skill do usuario', f.exists(), list(claude.rglob('*'))); print(f.read_text(encoding='utf8') if f.exists() else '')
# editar sem perder CRLF nem campos
before = editar.read_bytes(); panel('editar'); click(918, 333, 2); click(700, 600); combo('ctrl+end'); typed('mais'); combo('ctrl+s', 1); after = editar.read_bytes(); shot('3-editada'); print(after)
ok('editar so acrescenta, com CRLF', b'mais' in after and after.replace(b'mais', b'').rstrip() == before.rstrip() and b'\n' not in after.replace(b'\r\n', b''), after)
typed(' sem salvar'); panel('editar'); click(981, 333); shot('4-pergunta-usuario'); 
panel('apagar'); click(981, 283); shot('5-pergunta-pasta'); click(851, 283) ; shot('6-arquivos')
panel('juncao'); click(981, 343); shot('7-pergunta-atalho')
panel(); click(587, 119); shot('8-mcp')
