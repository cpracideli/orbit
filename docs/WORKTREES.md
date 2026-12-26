# Worktrees prontas para usar

Uma worktree nova traz só o que está no git: falta o `.env` e faltam as dependências. O Orbit
completa isso sozinho quando você:

- abre um agente com **Isolar em worktree** ligado no iniciador (`Ctrl+Shift+A`, tecla `W`). Vale
  também para os agentes que você cadastrou, e a branch leva o nome dele;
- escolhe **Worktree própria** ao abrir um agente pelo celular ligado ao computador;
- cria uma worktree no painel Git (`Ctrl+Shift+G`, aba Branches);
- manda [a mesma tarefa a vários agentes](SAME-TASK.md);
- roda uma tarefa no orquestrador, em cada subtarefa que mexe no código.

## O que acontece

1. **Copia arquivos locais** da pasta de onde a worktree saiu. Sem você mexer em nada:
   `.env`, `.env.*`, `.envrc` e `.claude/settings.local.json`.
2. **Roda um comando**, se você escolheu um para o projeto, num terminal próprio na worktree. O
   agente abre ao mesmo tempo, sem esperar o comando terminar. No orquestrador não há terminal: a
   subtarefa espera o comando, por até 10 minutos, e a saída aparece nela. Se ele falhar, a
   subtarefa segue do mesmo jeito, com um aviso.

O aviso no canto diz o que foi copiado e o que está rodando.

## Ajustar

Em **Configurações > Agentes > Worktrees novas**, ou em **Mudar** no iniciador. As escolhas valem
para o repositório do projeto aberto e para todas as worktrees dele.

- **Copiar:** padrões separados por vírgula. Sem barra, valem para o nome do arquivo em qualquer
  pasta; com barra, para o caminho desde a raiz. `*` vale por qualquer texto dentro de um nome.
  Deixe vazio para não copiar nada.
- **Rodar:** qualquer comando do seu shell. O Orbit sugere um pelo arquivo de travas do projeto
  (`npm ci`, `pnpm install`, `uv sync`...), mas nada roda sem você aceitar.

No `config.toml` fica assim:

```toml
[worktree_setup."/home/ana/loja"]
copy = ".env, config/*.local.json"
command = "npm ci"
```

## Cuidados

- Só entram arquivos que o git ignora. Um `.env` sem regra no `.gitignore` fica de fora, porque
  um `git add .` do agente o levaria para o commit.
- Um arquivo que já existe na worktree nunca é trocado. Arquivos com mais de 5 MB ficam de fora.
- As escolhas ficam só no seu computador. O Orbit não lê comandos de um arquivo do projeto, então
  um repositório baixado não consegue rodar nada por aqui.
- No orquestrador o comando roda em `sh` (no Windows, em `cmd`), e não no shell que você escolheu
  para os terminais.
- Se você interromper uma subtarefa do orquestrador durante o preparo, ele roda de novo quando ela
  for reexecutada. **Concluir** espera uma subtarefa que ainda usa a worktree.

# Do commit ao fim da worktree

A tela **Worktrees do projeto** mostra em que pé está cada worktree. Abra pela paleta ou pelo
botão **Ver PRs e testes** no painel Git, aba Branches.

Cada linha traz os commits que ainda não estão na branch principal, os arquivos sem commit, a aba
aberta nela, o PR e o resultado dos testes. Com a tela aberta, ela se atualiza a cada 30 segundos.

- **Pedir commit** e **Pedir correção** mandam o pedido ao agente daquela worktree. Ele entra na
  [fila](QUEUE.md) e sai quando o agente estiver livre. A correção leva o número do PR e os nomes
  dos testes que falharam.
- **Criar PR** envia a branch e cria o PR com o título e o texto que você revisar. Arquivos sem
  commit ficam fora, e a tela avisa.
- **Concluir** tira a pasta, fecha as abas abertas nela e, quando nada se perde, tira também a
  branch local. Fica em destaque quando o PR já foi mesclado.

O merge continua no GitHub: clique no nome do PR para abrir.

## Aviso quando os testes terminam

Com a tela fechada, o Orbit avisa quando os testes de um PR seu terminam. Vale para as branches
que estão nas pastas e worktrees dos projetos abertos.

- **Passaram:** um aviso no canto.
- **Falharam:** um cartão com os nomes dos testes, **Ver no GitHub** e, se houver um agente aberto
  naquela pasta, **Pedir correção**.

Com o Orbit fora de foco, sai também um aviso do sistema. O Orbit consulta o GitHub a cada 30
segundos com testes rodando e a cada 3 minutos sem nenhum. Para desligar: **Configurações >
Notificações > Notificar testes de PR**.

## O que o Concluir nunca faz sem avisar

- Com arquivos sem commit, o botão vira **Descartar e remover** e diz quantos são.
- A branch só sai se os commits dela já estão na branch principal, ou se o PR dela foi mesclado
  exatamente nesse commit (vale para squash). Senão ela fica, e a tela diz por quê.
- `main`, `master`, `develop` e a branch no GitHub nunca saem por aqui.
- Se a worktree mudar enquanto a tela está aberta, o Orbit para e mostra de novo.
- Arquivos ignorados pelo git, como o `.env` copiado, saem junto com a pasta.

## Pelo celular

No projeto, abra **Git** e **Worktrees**. Cada linha traz a branch, o PR, o resultado dos testes, os
commits novos e o agente aberto nela; as que têm testes falhando vêm primeiro. A pasta principal
aparece quando a branch dela tem um PR aberto. A tela se atualiza a cada 30 segundos.

**Pedir correção** mostra o pedido inteiro antes de mandar e o põe na fila do agente daquela
worktree. Cada commit aceita um pedido, então tocar duas vezes não repete. Sem agente na worktree, a
tela diz que falta abrir um.

Criar o PR e concluir a worktree continuam no computador. O `orbit-server` ainda não tem esta tela.

## GitHub CLI

O PR e os testes vêm do [GitHub CLI](https://cli.github.com) (`gh`), com a conta que você já
conectou nele. Sem ele, **Criar PR** envia a branch e abre a página do GitHub já preenchida, e
**Concluir** funciona igual. Em outros serviços, o botão é **Enviar branch**.
