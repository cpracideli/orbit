# Example plugins

| Folder | What it shows |
| --- | --- |
| `prompt-enricher` | A `prompt.context` hook that adds a checklist to each prompt. |
| `tool-guard` | A `tool.guard` hook that asks about or blocks risky shell commands. |
| `custom-tab` | A WebView tab that reads the theme and runs a command. |
| `sprite-companion` | A native sprite companion with original art. No process. |

```bash
orbit plugin validate examples/plugins/tool-guard
orbit plugin install examples/plugins/tool-guard
```

The first three need [Deno](https://deno.com) to run; they import nothing and
use no network. `tool-guard` only illustrates the hook: do not rely on it for
security. The art in `sprite-companion` was drawn for this repository and is
covered by its license.
