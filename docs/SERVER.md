# Orbit Server (`orbit-server`)

O **Orbit Server** é um binário Linux sem interface gráfica que mantém seus terminais e
agentes de IA (Claude Code, Codex, Antigravity, Gemini) ligados 24 horas e acessíveis pelo
**app desktop**, pelo **navegador (PWA tela larga)** e pelo **celular**, usando o mesmo
`orbit-relay` cifrado de ponta a ponta.

## Modelo de segurança

- **Zero portas abertas:** o `orbit-server` faz apenas conexões de saída (`wss://`) para o
  `orbit-relay`. Nenhum listener TCP é aberto.
- **Pareamento somente local:** QR code e link de pareamento só podem ser gerados rodando
  `orbit-server pair` na própria máquina (via socket Unix `0600` acessível apenas pelo mesmo
  usuário). Nenhuma mensagem remota cria pareamento.
- **Nunca como root:** o binário recusa iniciar com `UID == 0`. Crie um usuário dedicado
  (`orbit`) **fora do grupo `docker`** (na Oracle Cloud, o Coolify controla o Docker da
  máquina).
- **Chaves protegidas (`0600`):** `identity.json`, `devices.json` e `push.json` são criados com permissão
  `0600` e o servidor recusa iniciar se estiverem mais abertos. A fila de pedidos
  (`agent_queue.json`) também é gravada com `0600`.
- **Caminhos confinados:** `CreateWorkspace`, arquivos e notas resolvem symlinks com
  `canonicalize` e rejeitam qualquer caminho fora de `allowed_roots` / do workspace / do vault.
- **Registro de acessos:** `access.log` registra pareamento, revogação, conexões e abertura/
  fechamento de sessões — **nunca** grava conteúdo de terminal.
- **Confiança no relay:** o PWA (HTML/JS) é servido pelo `orbit-relay`. Quem controlar o
  relay pode trocar o JavaScript servido ao navegador. Por isso, **use sempre o seu próprio
  `orbit-relay`** mantido atualizado e sob HTTPS.

## Instalação na Oracle Cloud (Always Free ARM — Ampere)

A máquina Always Free (2 OCPU, 12 GB RAM) pode rodar o `orbit-server` ao lado do Coolify
(onde o `orbit-relay` já roda sem nenhuma alteração).

O script [`packaging/install-server.sh`](../packaging/install-server.sh) automatiza os
passos 1, 2, 3 (config de exemplo, sem sobrescrever um existente) e 5 (instala a unidade,
sem iniciar o serviço): detecta `arm64`/`x86_64`, baixa o binário da release, confere
`SHA256SUMS` e a assinatura `SHA256SUMS.asc` com [`release-key.asc`](release-key.asc) e
para se algo não conferir. Pode rodar duas vezes sem quebrar.

```bash
sudo bash packaging/install-server.sh          # release mais recente
sudo bash packaging/install-server.sh 0.89.0   # ou uma versão específica
```

Depois dele, siga o passo 4 (login dos agentes) e inicie o serviço como no passo 5.
Os passos manuais abaixo fazem a mesma coisa, um por um.

### 1. Criar o usuário `orbit` (fora do grupo `docker`)

```bash
sudo useradd -m -s /bin/bash orbit
sudo mkdir -p /etc/orbit-server /home/orbit/projects
sudo chown orbit:orbit /home/orbit/projects
# Confirme que `orbit` NAO esta no grupo docker:
id orbit
```

### 2. Instalar o binário (`aarch64` na Oracle ARM ou `x86_64`)

Baixe o asset da release no GitHub (`orbit-server-linux-arm64` ou `orbit-server-linux-x86_64`),
confira o `SHA256SUMS.asc` e instale em `/usr/local/bin/orbit-server`:

```bash
sudo install -m 0755 orbit-server-linux-arm64 /usr/local/bin/orbit-server
orbit-server --version
```

### 3. Configurar `/etc/orbit-server/config.toml`

```toml
relay_url = "https://seu-relay.exemplo.com"
server_name = "Oracle ARM"
allowed_roots = ["/home/orbit/projects"]
# Opcional: omita ou deixe 0 para sem limite artificial de sessões
# max_sessions = 0
# default_shell = "/bin/bash"
# Opcional: a fila de pedidos segue sozinha depois que o servidor reinicia (padrão: volta pausada)
# resume_queue_after_restart = true

[[workspace]]
name = "orbit"
path = "/home/orbit/projects/orbit"
```

```bash
sudo chown root:orbit /etc/orbit-server/config.toml
sudo chmod 0640 /etc/orbit-server/config.toml
```

### 4. Login dos agentes como usuário `orbit`

Os agentes rodam como o usuário `orbit`, sem tela (login via link/conta ou API):

```bash
sudo -iu orbit
export CLAUDE_CONFIG_DIR=$HOME/.claude   # a mesma pasta do serviço (passo 5)
claude login   # abre URL para autenticar no navegador do seu PC
codex login
agy auth login
exit
```

O serviço só grava em `~/.claude`, não em `~/.claude.json`. Sem o `CLAUDE_CONFIG_DIR`, o Claude Code
pergunta se confia na pasta toda vez que abre, e a fila de pedidos espera essa resposta. Se você já
tinha feito o login sem ele, copie o arquivo uma vez:

```bash
sudo -u orbit cp -n /home/orbit/.claude.json /home/orbit/.claude/.claude.json
```

### 5. Instalar e iniciar o serviço `systemd`

Copie [`packaging/orbit-server.service`](../packaging/orbit-server.service), ajuste
`ReadWritePaths=` se tiver outras pastas de projetos e ative:

```bash
sudo cp packaging/orbit-server.service /etc/systemd/system/orbit-server.service
sudo systemctl daemon-reload
sudo systemctl enable --now orbit-server
sudo systemctl status orbit-server
```

A unidade já aplica `NoNewPrivileges=yes`, `ProtectSystem=strict`, `ProtectHome=read-only`,
`PrivateTmp=yes`, `StateDirectory=orbit-server` (`0700`), `RuntimeDirectory=orbit-server`
(`0700`) e `MemoryHigh=5G` / `MemoryMax=6G` para que agentes pesados não derrubem o Coolify.

## Atualizar um servidor já instalado

Faça com os agentes parados: o reinício fecha os terminais. As abas voltam, e o Claude Code retoma a
conversa, mas o que um agente fazia na hora para no meio. Publique antes o `orbit-relay` da mesma
versão, porque é ele que entrega o app do celular.

```bash
# 1. Guarde a versão de agora, para poder voltar
sudo cp -p /usr/local/bin/orbit-server /usr/local/bin/orbit-server.anterior

# 2. Troque o binário (orbit-server-linux-x86_64 numa máquina x86)
sudo install -m 0755 orbit-server-linux-arm64 /usr/local/bin/orbit-server

# 3. Só ao vir de uma versão até a 0.84.0: a pasta de configuração do Claude Code
sudo -u orbit cp -n /home/orbit/.claude.json /home/orbit/.claude/.claude.json
sudo mkdir -p /etc/systemd/system/orbit-server.service.d
printf '[Service]\nEnvironment=CLAUDE_CONFIG_DIR=/home/orbit/.claude\n' \
  | sudo tee /etc/systemd/system/orbit-server.service.d/claude.conf

# 4. Reinicie e confira
sudo systemctl daemon-reload
sudo systemctl restart orbit-server
sleep 5
sudo -u orbit ORBIT_SERVER_SOCKET=/run/orbit-server/orbit-server.sock orbit-server status
```

O passo 3 junta a linha nova ao serviço sem mexer no arquivo que você ajustou no passo 5 da
instalação. Os aparelhos pareados continuam valendo.

**Para voltar atrás:**

```bash
sudo install -m 0755 /usr/local/bin/orbit-server.anterior /usr/local/bin/orbit-server
sudo rm -f /etc/systemd/system/orbit-server.service.d/claude.conf
sudo systemctl daemon-reload
sudo systemctl restart orbit-server
```

Uma versão sem a fila ignora o `agent_queue.json` e a opção `resume_queue_after_restart`. Os pedidos
ficam guardados e reaparecem quando você atualizar de novo.

## Comandos de operação local

Rode sempre como o usuário `orbit` (apontando para o socket gerenciado pelo systemd):

```bash
# Gerar QR code (blocos Unicode) e link de pareamento para celular, navegador ou desktop
sudo -u orbit ORBIT_SERVER_SOCKET=/run/orbit-server/orbit-server.sock orbit-server pair

# Ver status geral
sudo -u orbit ORBIT_SERVER_SOCKET=/run/orbit-server/orbit-server.sock orbit-server status

# Listar aparelhos pareados (online/offline)
sudo -u orbit ORBIT_SERVER_SOCKET=/run/orbit-server/orbit-server.sock orbit-server devices

# Revogar um aparelho na hora (derruba conexão, apaga inscrição de push e pausa a fila de pedidos)
sudo -u orbit ORBIT_SERVER_SOCKET=/run/orbit-server/orbit-server.sock orbit-server revoke <device_id>

# Ver log de acessos
sudo -u orbit ORBIT_SERVER_SOCKET=/run/orbit-server/orbit-server.sock orbit-server log --lines 50
```

## Deixar pedidos para os agentes

O celular e o navegador mostram a fila de pedidos do servidor na tela do projeto. Abra um agente,
escreva o que vem depois e desligue o computador: cada pedido sai quando o agente termina o
anterior. As regras, as pausas e o limite de uso estão em [QUEUE.md](QUEUE.md).

A fila espera uma resposta sua quando o agente pede permissão. O aviso chega ao celular, e dá para
responder por ele.

## Skills e agentes

O celular mostra e muda as skills, os agentes e as instruções dos projetos e do usuário `orbit`
([LIBRARY.md](LIBRARY.md)). Cada mudança fica no log de acessos.

- As pastas de `ReadWritePaths=` são as únicas em que dá para criar. A unidade nova inclui
  `~/.agents`: quem instalou antes precisa atualizar a unidade.
- O que é apagado vai para a lixeira da pasta gravável, como
  `/home/orbit/projects/.Trash-<uid>/files`. Esvazie de vez em quando.

## Conversas antigas

O celular lista as conversas dos agentes do usuário `orbit`, também as que começaram fora do Orbit, e
continua a escolhida numa sessão nova ([CONVERSATIONS.md](CONVERSATIONS.md)). Só aparecem as das pastas
dos projetos e de `allowed_roots`. Cada retomada fica no log de acessos.

## Modelo do agente

Ao abrir um agente, o celular escolhe entre os modelos que o servidor oferece. A escolha fica no log
de acessos e vale também depois de o servidor reiniciar. Worktrees só existem no Orbit do computador.

## Usar o servidor no app desktop

No Orbit desktop, abra **Configurações › Remoto › Servidores**, cole o link gerado por
`orbit-server pair` e clique em **Adicionar**. O desktop pareia como mais um aparelho
(aparece em `orbit-server devices` como `Orbit Desktop`) e pode ficar ligado a vários
servidores ao mesmo tempo.

- A identidade do desktop e a lista de servidores ficam em `servers.json`, na pasta de
  configuração do Orbit, com permissão `0600` (o app aperta de volta se encontrar o
  arquivo legível por outros).
- Cada servidor reconecta sozinho (1, 2, 4… até 30 s). Se o servidor revogar o desktop
  (`orbit-server revoke`), o app para de tentar e mostra *Acesso revogado*.
- Os projetos do servidor aparecem na barra lateral com ícone de nuvem e o nome do
  servidor.
- Clique numa sessão do servidor para abri-la numa aba remota (mesmo terminal do Orbit);
  o `+` ao lado do projeto abre um shell novo no servidor. Fechar a aba só fecha a vista
  no desktop; *Encerrar no servidor* termina a sessão lá. Links de arquivos, explorador e
  ações de bloco agem neste computador e ficam desativados nas abas remotas.

## Cópia de segurança (backup)

Guarde com segurança (fora da máquina, criptografado):

- `/etc/orbit-server/config.toml`
- `/var/lib/orbit-server/identity.json` (chave X25519 do servidor; sem ela todos os aparelhos
  precisam parear de novo)
- `/var/lib/orbit-server/devices.json`
- `/var/lib/orbit-server/push.json` (para onde mandar os avisos de cada celular)
- `/var/lib/orbit-server/agent_queue.json` (pedidos que esperam na fila; o texto deles está aqui)

## Imagem Docker opcional

Se preferir rodar em container, há um `apps/orbit-server/Dockerfile`. Lembre que o container
precisa ter instaladas (ou montadas) as ferramentas de cada projeto (`git`, `node`, `cargo`,
CLIs dos agentes) e um volume persistente em `/home/orbit/.local/state/orbit-server`.
