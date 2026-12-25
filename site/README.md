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

## Publicar no GitHub Pages

A pasta `site/` não é uma fonte que o Pages sirva direto de uma branch (só `/` ou
`/docs/`), então a publicação é por GitHub Actions. A integração que abriu o PR não
tem a permissão `workflows`, por isso o arquivo abaixo precisa ser criado uma vez
por quem mantém o repositório:

1. Crie `.github/workflows/pages.yml` com o conteúdo abaixo.
2. Em **Settings → Pages → Build and deployment → Source**, escolha
   **GitHub Actions**.
3. A cada push na `main` que toque em `site/`, a página é publicada em
   <https://cpracideli.github.io/orbit/>.

```yaml
name: Pages

on:
  push:
    branches: [main]
    paths: ["site/**", ".github/workflows/pages.yml"]
  workflow_dispatch:

permissions:
  contents: read
  pages: write
  id-token: write

concurrency:
  group: pages
  cancel-in-progress: false

jobs:
  deploy:
    runs-on: ubuntu-latest
    environment:
      name: github-pages
      url: ${{ steps.deployment.outputs.page_url }}
    steps:
      - uses: actions/checkout@v4
      - uses: actions/configure-pages@v5
      - uses: actions/upload-pages-artifact@v3
        with:
          path: site
      - id: deployment
        uses: actions/deploy-pages@v4
```

Se preferir não usar Actions, a alternativa é mover o conteúdo de `site/` para
`docs/` e escolher **Deploy from a branch → main → /docs** em Settings → Pages —
mas isso mistura a landing com a documentação do projeto e publica os `.md` junto.
