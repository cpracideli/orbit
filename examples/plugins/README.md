# Example plugins

| Folder | What it shows |
| --- | --- |
| `prompt-enricher` | A `prompt.context` hook that adds a checklist to each prompt. |
| `tool-guard` | A `tool.guard` hook that asks about or blocks risky shell commands. |
| `custom-tab` | A WebView tab that reads the theme and runs a command. |
| `lottie-mascot` | A Lottie animation in a WebView tab, with original art and its own small player. No process. |
| `sprite-companion` | A native sprite companion with original art. No process. |

```bash
orbit plugin validate examples/plugins/tool-guard
orbit plugin install examples/plugins/tool-guard
```

`prompt-enricher`, `tool-guard` and `custom-tab` need [Deno](https://deno.com) to run; they import nothing and
use no network. `tool-guard` only illustrates the hook: do not rely on it for
security. The art in `lottie-mascot` and `sprite-companion` was drawn for this
repository and is covered by its license.

`lottie-mascot` is not a companion: Orbit cannot dock a WebView yet, and tab
pages receive no agent events, so it plays in a tab and does not follow your
agents. `ui/player.js` draws only the Lottie features its animation uses; it is
not a general Lottie player.
