# Página do Orbit (GitHub Pages)

Landing page estática do Orbit: HTML, CSS e JS puros, sem build. Abra `index.html`
no navegador ou sirva a pasta (`python3 -m http.server -d site`) para ver localmente.

- `index.html` — conteúdo (português), SEO e Open Graph.
- `style.css` — visual grafite com acento azul/violeta, Inter + JetBrains Mono.
- `app.js` — galeria de prints, terminal digitando, reveal on scroll e a paleta
  Ctrl+K de demonstração (funciona de verdade na página).
- `shots.js` — prints reais do app (`docs/images/readme/`, 19/12/2026) otimizados
  para web (1280 px, JPEG qualidade 78, 55–80 KB cada) e embutidos em base64,
  porque o push pela integração do GitHub só aceita arquivos UTF-8. Para usar
  arquivos binários, suba os JPEGs nesta pasta e troque os valores em `shots.js`
  por caminhos relativos.
- `brands/` — ícones oficiais dos agentes, cópias dos arquivos de `assets/brands/`
  (origem e regras lá). Aparecem só para identificar cada agente.

## Publicação

`.github/workflows/pages.yml` publica esta pasta em https://cpracideli.github.io/orbit/ a cada mudança em `site/` na `main` (ou em Actions > Pages > Run workflow), junto com o repositório dnf em `/rpm/`. O job `dnf-repo` do `ci.yml` faz o mesmo nas tags `v*`.

## Testar localmente

```bash
python3 -m http.server -d site 8000
```
