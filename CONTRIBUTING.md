# Contribuindo com o Orbit

Este guia resume como compilar, testar e abrir um pull request. Os comandos
abaixo são os mesmos que o CI roda (`.github/workflows/ci.yml`) e os que o
[README](README.md) documenta; se algo aqui divergir deles, o CI e o README
valem.

Antes de mexer no código, vale ler:

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — limites entre os crates e o desenho geral;
- a seção "Workspace layout" do [README](README.md) — onde fica cada parte (`crates/`, `apps/orbit`, `apps/orbit-server`, `docs/`, `packaging/`, `vendor/`);
- o documento da área que você vai tocar em `docs/` (por exemplo
  [docs/REMOTE.md](docs/REMOTE.md) para o acesso pelo celular e
  [docs/I18N.md](docs/I18N.md) para textos da interface).

## Pré-requisitos

- Toolchain Rust **stable**, com os componentes `rustfmt` e `clippy` (são os
  que o CI instala):

  ```bash
  rustup component add rustfmt clippy
  ```

- Node.js **22**, só para os testes do app do celular
  (`crates/orbit-relay/web/tests/`), como no CI.
- No Linux (Debian/Ubuntu), os cabeçalhos de janela, fonte e do navegador
  integrado. A lista é a mesma que o CI instala:

  ```bash
  sudo apt-get update
  sudo apt-get install -y --no-install-recommends \
    pkg-config \
    libfontconfig1-dev \
    libxkbcommon-dev \
    libwayland-dev \
    libx11-dev \
    libxcursor-dev \
    libxrandr-dev \
    libxi-dev \
    libwebkit2gtk-4.1-dev \
    libgtk-3-dev
  ```

  Sem `libgtk-3-dev` e `libwebkit2gtk-4.1-dev` a compilação do app para no
  `pkg-config`, porque o navegador integrado (feature `browser`, ligada por
  padrão) depende do WebKitGTK. Para compilar sem o navegador integrado, use
  `--no-default-features` (ver abaixo).

## Compilar e rodar

Rodar o app desktop em modo de desenvolvimento:

```bash
cargo run --package orbit
```

Compilar o binário de release:

```bash
cargo build --release --package orbit
```

Sem o navegador integrado (sem dependência de WebView2/WebKitGTK):

```bash
cargo build --release --package orbit --no-default-features
```

O executável sai em `target/release/orbit` (ou `orbit.exe` no Windows). No
Windows, o CI compila com a feature do navegador explicitamente ligada:
`cargo build --release --package orbit --features browser`.

## Verificações e testes

Rode antes de abrir o PR o mesmo trio que o job `check` do CI roda:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Se a mudança toca o app do celular (`crates/orbit-relay/web/`), rode também
os testes Node que o CI roda:

```bash
node --test crates/orbit-relay/web/tests/uploads.test.mjs
node --test crates/orbit-relay/web/tests/queue.test.mjs crates/orbit-relay/web/tests/review.test.mjs crates/orbit-relay/web/tests/worktrees.test.mjs crates/orbit-relay/web/tests/library.test.mjs crates/orbit-relay/web/tests/conversations.test.mjs crates/orbit-relay/web/tests/agent-options.test.mjs
node --test crates/orbit-relay/web/tests/i18n.test.mjs
node --test crates/orbit-relay/web/tests/crypto.test.mjs crates/orbit-relay/web/tests/push.test.mjs crates/orbit-relay/web/tests/notices.test.mjs crates/orbit-relay/web/tests/ui.test.mjs crates/orbit-relay/web/tests/term.test.mjs crates/orbit-relay/web/tests/fit.test.mjs crates/orbit-relay/web/tests/chat.test.mjs crates/orbit-relay/web/tests/approvals.test.mjs
```

No Windows, o CI roda ainda dois recortes que só fazem sentido lá (ConPTY,
arquivos presos por outro programa, CRLF e caminhos longos):

```bash
cargo test --package orbit-pty
cargo test --package orbit-core -- request_undo agent_race agent_library
```

Se alguma verificação não puder rodar na sua máquina (por exemplo, falta de
biblioteca de sistema no Linux), diga isso na descrição do PR em vez de
omitir: o que foi testado e o que não foi.

## Abrindo um pull request

1. Parta da `main` atualizada e crie uma branch para a sua mudança.
2. Mantenha o PR pequeno e focado em uma mudança só. Se o trabalho for maior
   do que cabe num PR, entregue uma primeira parte que se sustenta sozinha e
   declare o restante na descrição.
3. Antes de abrir, confira se a mesma mudança já não está num PR aberto ou
   num commit recente da `main`, para não duplicar trabalho.
4. Rode as verificações acima.
5. Na descrição, diga o que mudou, como testar, quais arquivos foram tocados
   e o que não foi testado.
6. Não inclua segredos (chaves, tokens, senhas) no código nem na descrição.

O CI roda em todo pull request: formatação, Clippy e testes no Linux
(job `check`), build do Windows, build do Linux, e os builds de
`orbit-relay` e `orbit-server`. Os jobs de release e publicação só rodam em
tags `v*`. Um push novo num PR cancela a execução anterior do mesmo PR, então
o resultado que vale é o do commit mais recente da branch.
