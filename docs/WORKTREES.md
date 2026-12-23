# Worktrees prontas para usar

Uma worktree nova traz só o que está no git: falta o `.env` e faltam as dependências. O Orbit
completa isso sozinho quando você:

- abre um agente com **Isolar em worktree** ligado no iniciador (`Ctrl+Shift+A`, tecla `W`);
- cria uma worktree no painel Git (`Ctrl+Shift+G`, aba Branches);
- manda [a mesma tarefa a vários agentes](SAME-TASK.md).

## O que acontece

1. **Copia arquivos locais** da pasta de onde a worktree saiu. Sem você mexer em nada:
   `.env`, `.env.*`, `.envrc` e `.claude/settings.local.json`.
2. **Roda um comando**, se você escolheu um para o projeto, num terminal próprio na worktree. O
   agente abre ao mesmo tempo, sem esperar o comando terminar.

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
- As subtarefas do orquestrador usam worktrees próprias, sem interface, e ainda não passam por
  este preparo.
