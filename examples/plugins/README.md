# Example plugins

| Folder | What it shows |
| --- | --- |
| `prompt-enricher` | A `prompt.context` hook that adds a checklist to each prompt. |
| `tool-guard` | A `tool.guard` hook that asks about or blocks risky shell commands. |
| `custom-tab` | A WebView tab that reads the theme and runs a command. |
| `lottie-mascot` | A Lottie animation in a WebView tab, with original art and its own small player. No process. |
| `vrm-viewer` | A WebView tab that shows a VRM model you open yourself. No model included, no process. |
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

`vrm-viewer` ships no model. It draws a placeholder built from primitives until
you choose **Open model…** and pick a `.vrm` file of your own (VRM 0.x or 1.0,
up to 100 MB). The file is read in the page: it is not uploaded, copied or
saved, so you choose it again the next time the page loads. You are responsible
for the license of the models you open. Models with WebP or KTX2 textures
probably fail to open or show without those textures. Like `lottie-mascot`, it is a tab, not a
companion, and does not follow your agents.

It draws with [three.js](https://threejs.org) and
[@pixiv/three-vrm](https://github.com/pixiv/three-vrm), both MIT, bundled into
`ui/vendor.js` (notices in `ui/THIRD_PARTY_LICENSES.txt`). Rebuild it with
`npm ci && npm run build` in `scripts/vrm-example-vendor`.

**Live2D:** there is no Live2D example. The Live2D Cubism SDK is proprietary,
with its own license terms, so Orbit cannot ship it.
