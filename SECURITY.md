# Política de segurança

## Reportar uma falha

Não abra uma issue pública nem divulgue detalhes de uma falha de segurança
antes de ela ser corrigida. Use o relatório privado de vulnerabilidades do
GitHub (*private vulnerability reporting*): na aba **Security** deste
repositório, escolha **Report a vulnerability**, ou acesse
<https://github.com/cpracideli/orbit/security/advisories/new>.

Se o botão não aparecer ou o link não abrir, abra uma issue pedindo apenas um
contato privado, sem nenhum detalhe da falha.

No relatório, inclua o que ajudar a reproduzir e a medir o impacto:

- descrição da falha e do impacto esperado;
- versão do Orbit (e do `orbit-relay` ou `orbit-server`, se envolvidos) ou o
  commit testado;
- passos para reproduzir, com uma prova de conceito mínima quando possível;
- sistema operacional e como o relay ou o servidor estavam configurados.

Não inclua segredos reais no relatório: chaves privadas, o conteúdo de
`remote.json`, `identity.json` ou `devices.json`, imagens de QR de pareamento,
links de pareamento completos nem tokens de outros serviços. Teste apenas na
sua própria instalação e nos seus próprios aparelhos.

## Versões suportadas

Mantenha o Orbit, o `orbit-relay` e o `orbit-server` atualizados: correções de
segurança são publicadas em novas versões, e versões antigas podem não receber
correção retroativa. Ao atualizar um servidor, publique antes o `orbit-relay`
da mesma versão, porque é ele que entrega o app do celular.

## Modelo de segurança (resumo)

Este é um resumo fiel do modelo descrito em [docs/REMOTE.md](docs/REMOTE.md)
(Orbit Remote, relay e app do celular) e em [docs/SERVER.md](docs/SERVER.md)
(Orbit Server). Os detalhes, as ameaças consideradas e os limites estão nesses
documentos; em caso de divergência, valem eles e o código.

### Conexões e relay

- O desktop e o `orbit-server` só fazem conexões de saída (`wss://`) para o
  `orbit-relay`. Nenhuma porta é aberta no computador e o servidor não abre
  nenhum listener TCP, então o acesso remoto funciona atrás de NAT ou firewall
  que permita HTTPS.
- O relay só repassa envelopes cifrados. Ele autentica as pontas por prova de
  posse da chave estática X25519, controla códigos de pareamento de uso único,
  limites e rate limit, mas nunca recebe chaves de sessão nem texto claro. O
  estado do relay fica só em memória.
- Um relay malicioso ou comprometido não lê o conteúdo das mensagens e não
  consegue parear um dispositivo próprio, porque não conhece o segredo de
  pareamento. Ele pode negar serviço, derrubar conexões e ver metadados (IPs,
  horários, tamanhos e ids públicos).
- O relay escuta HTTP/WebSocket puro e espera um proxy reverso terminando o TLS
  na frente. Não exponha o relay sem HTTPS.

### Criptografia e pareamento

- A sessão entre o computador e o celular é cifrada de ponta a ponta com
  X25519, HKDF-SHA256 e ChaCha20-Poly1305, com chaves por direção, dados
  associados ligados à sessão e contador monotônico, o que protege contra
  replay e reordenação.
- Desktop, servidor e celular têm cada um uma chave estática X25519; o id
  público é um hash da chave pública.
- O pareamento usa um código de 8 caracteres de uso único, com expiração curta
  (5 minutos por padrão), mais um `pairing_secret` aleatório de 32 bytes que só
  existe na memória do computador e no QR exibido na tela. O segredo nunca é
  enviado ao relay: ele vai no fragmento (`#`) da URL, que o navegador não envia
  em requisições HTTP. Quem só vê o código, sem o segredo do QR, não consegue
  parear; a oferta é consumida a cada tentativa.
- Quem fotografar o QR enquanto ele está na tela pode parear antes de você. Não
  compartilhe a imagem do QR nem cole a URL completa de pareamento em chats ou
  encurtadores. A lista de dispositivos pareados mostra nome e data, e
  **Revogar** remove o acesso na hora.
- Cada par computador + celular tem um número de segurança de 16 dígitos,
  calculado das duas chaves públicas, para conferência opcional nos dois
  aparelhos. Números diferentes indicam chaves trocadas no caminho: esqueça o
  computador e pareie de novo.
- Um link de compartilhamento de aba cria um convidado somente leitura. É o
  computador quem garante isso, não o app web: o convidado só pode listar e
  assinar aquela sessão, e qualquer outra ação volta com o erro `read_only`. O
  link vale uma vez, expira junto com o código de pareamento e o acesso termina
  sozinho depois de 8 horas, ao fechar a aba ou ao revogar.

### Chaves e arquivos locais

- No desktop, `remote.json` guarda a chave privada e os dispositivos pareados,
  com permissão `0600` no Linux e no macOS. Quem ler esse arquivo pode se
  passar pelo desktop perante dispositivos já pareados. Proteja a conta do
  sistema; para resetar a identidade, apague o arquivo e pareie todos os
  aparelhos de novo.
- No `orbit-server`, `identity.json`, `devices.json` e `push.json` são criados
  com permissão `0600`, e o servidor recusa iniciar se estiverem mais abertos.
  Guarde cópias de segurança fora da máquina, criptografadas.
- A identidade do celular fica no IndexedDB do navegador. A trava local do app
  web é só uma proteção de conveniência daquele navegador.
- Arquivos enviados pelo celular caem numa pasta `uploads` própria, com nome
  escolhido pelo computador, e somem depois de 7 dias ou quando a pasta passa
  de 500 MB. Convidados somente leitura não enviam arquivos.

### Orbit Server

- O pareamento só pode ser gerado localmente, rodando `orbit-server pair` na
  própria máquina, por um socket Unix `0600` acessível apenas pelo mesmo
  usuário. Nenhuma mensagem remota cria pareamento.
- O servidor recusa iniciar como root (`UID == 0`). Rode-o com um usuário
  dedicado, fora do grupo `docker`.
- Caminhos de workspaces, arquivos e notas têm os symlinks resolvidos e são
  rejeitados fora de `allowed_roots`, do workspace ou do vault. Nas mensagens
  remotas de skills, agentes e conversas, nenhum caminho vem do celular: ele
  devolve um id da lista e o host relê as pastas para achar o item.
- O `access.log` registra pareamento, revogação, conexões e abertura e
  fechamento de sessões, e nunca grava conteúdo de terminal.
- A unidade systemd de exemplo aplica, entre outros, `NoNewPrivileges=yes`,
  `ProtectSystem=strict`, `ProtectHome=read-only` e `PrivateTmp=yes`.

### App do celular e notificações

- O app web (PWA) é servido pelo relay: quem controlar o relay controla o
  JavaScript entregue ao navegador e, com isso, poderia trocar o código que
  guarda a identidade do aparelho. Use sempre o seu próprio `orbit-relay`,
  mantido atualizado e sob HTTPS.
- As bibliotecas de criptografia e as fontes do app web são servidas
  localmente pelo relay; nada é carregado de CDN.
- As notificações push saem do próprio computador, direto ao serviço de push do
  navegador, com o texto cifrado para o aparelho. O serviço de push vê o
  endereço do aparelho, o instante, o tamanho e um código que identifica a aba;
  o relay não vê nada. Só aparelhos pareados recebem, e revogar um dispositivo
  remove a inscrição dele.

### O que este modelo não promete

- Um aparelho pareado tem acesso amplo aos terminais e agentes daquele
  computador, inclusive responder pedidos de permissão dos agentes. Permita
  apenas aparelhos seus e revogue na hora um aparelho perdido. Permitir um
  pedido vale só para aquele pedido; regras permanentes só se criam no
  terminal.
- O relay pode negar serviço e observar metadados, como descrito acima, e quem
  controla o relay controla o código do app web.
- Quem lê os arquivos de identidade (`remote.json`, `identity.json`) ou
  controla a conta do sistema operacional onde o Orbit roda está fora do
  alcance deste modelo.
