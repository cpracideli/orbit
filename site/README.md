# Página do Orbit (GitHub Pages)

Landing page estática do Orbit: HTML, CSS e JS puros, sem build. Abra `index.html`
no navegador ou sirva a pasta (`python3 -m http.server -d site`) para ver localmente.

- `index.html` — conteúdo (português), SEO e Open Graph.
- `style.css` — visual: dia, noite e amanhecer em volta do planeta; Archivo + JetBrains Mono (`fonts/`).
- `app.js` — órbitas que seguem o scroll, clipes, abas e a paleta Ctrl+K da página.
- `media/` — clipes mudos do app real (MP4 H.264) e o pôster JPG de cada um. O app
  desktop foi gravado em Xvfb com projetos de demonstração e uma pasta de usuário
  vazia; os `celular-*` são do app web do Orbit Remote. `fluxo.jpg` é o print de
  `docs/images/readme/agent-flow.png`. `amanhecer.*` é só ilustração, gerada por IA.
  Clipes: 4 a 10 s, menos de 1,5 MB, sem nenhum dado pessoal.
- `brands/` — ícones oficiais dos agentes, cópias dos arquivos de `assets/brands/`
  (origem e regras lá). Aparecem só para identificar cada agente.

## Publicação

`.github/workflows/pages.yml` publica esta pasta em https://cpracideli.github.io/orbit/ a cada mudança em `site/` na `main` (ou em Actions > Pages > Run workflow), junto com o repositório dnf em `/rpm/`. O job `dnf-repo` do `ci.yml` faz o mesmo nas tags `v*`.

## Testar localmente

```bash
python3 -m http.server -d site 8000
```
