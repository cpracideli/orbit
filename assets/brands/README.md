# Marcas de outras empresas

Os arquivos desta pasta são marcas dos seus donos. Eles **não** fazem parte da licença MIT do
Orbit: aparecem só para dizer qual agente está em cada aba. O Orbit não é feito, patrocinado nem
endossado por essas empresas.

| Arquivo | O que é | Origem | Regras |
| --- | --- | --- | --- |
| `openai-blossom.svg` | Blossom da OpenAI, usado para o Codex | `OpenaiLogoRegularBoundingBox`, do pacote oficial `@openai/apps-sdk-ui` 0.2.2 (MIT, © 2025 OpenAI) | <https://openai.com/brand/> |
| `gemini-cli-64.png`, `gemini-cli-32.png` | Ícone do Gemini CLI | `gemini-cli-icon_full-color.svg`, do kit de marca, desenhado em 512 px e reduzido para 64 e 32 px | <https://geminicli.com/brand-kit/> |

Conferido em 23 de dezembro de 2026.

## Ao usar

- **OpenAI:** só para falar de um produto da OpenAI, em preto ou branco, com espaço livre em
  volta. Nada de tingir com a cor do estado do agente, cortar ou juntar a outro desenho. Usar o
  logo é aceitar as regras da página acima.
- **Gemini CLI:** o ícone inteiro, com as cores dele. O kit pede para não alterar.
- O estado do agente (aguardando, terminou) aparece num ponto ao lado, nunca na cor da marca.

## Por que o Claude Code e o Antigravity não estão aqui

- **Claude Code:** a Anthropic só permite as marcas dela em material aprovado antes
  (<https://www.anthropic.com/legal/trademark-guidelines>).
- **Antigravity:** o Google pede uma autorização para usar ícones de produto
  (<https://partnermarketinghub.withgoogle.com/brands/google/branding-guidelines/how-to-show-googles-brand/>).

Os dois usam desenhos genéricos do Orbit. Com a autorização, ponha o arquivo nesta pasta, registre a
origem na tabela e acrescente o agente em `Brand::of` (`apps/orbit/src/icons.rs`) e em
`AGENT_MARKS` (`crates/orbit-relay/web/ui.js`).
