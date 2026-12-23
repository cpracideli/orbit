# Marcas de outras empresas

Os desenhos desta pasta representam marcas dos seus donos. Eles **não** fazem parte da licença MIT
do Orbit: aparecem só para dizer qual agente está em cada aba. O Orbit não é feito, patrocinado
nem endossado por essas empresas.

| Arquivo | O que é | Origem | Regras |
| --- | --- | --- | --- |
| `claude-spark.svg` | Fagulha do Claude, em clay `#D97757` | Desenho vetorial feito pelo Orbit, fiel à marca do Claude Code; não é arquivo oficial da Anthropic | <https://www.anthropic.com/legal/trademark-guidelines> |
| `antigravity-arch.svg` | Arco do Antigravity, nas cores do Google | Desenho vetorial feito pelo Orbit, fiel à marca do Antigravity; não é arquivo oficial do Google | <https://partnermarketinghub.withgoogle.com/brands/google/branding-guidelines/how-to-show-googles-brand/> |

Conferido em 23 de dezembro de 2026.

## Ao usar

- A Anthropic e o Google pedem autorização para o uso das marcas deles. Estes desenhos ficam
  enquanto ela não vem; com a autorização, troque pelos arquivos oficiais, registre a origem na
  tabela e ajuste `Brand` (`apps/orbit/src/icons.rs`) e `AGENT_MARKS`
  (`crates/orbit-relay/web/ui.js`).
- Nada de tingir com a cor do estado do agente, cortar ou juntar a outro desenho. O estado
  (aguardando, terminou) aparece num ponto ao lado, nunca na cor da marca.
- O desktop desenha a mesma geometria em código (`Brand::draw`); o celular usa o mesmo desenho
  em SVG embutido. Ao mudar um, mude os três lugares: este arquivo, o código e o celular.
