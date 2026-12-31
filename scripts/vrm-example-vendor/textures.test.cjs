// Loads the plugin's scripts as its page does and parses models with them.
// Needs no `npm ci`. `cargo test -p orbit-plugins --test sdk` runs it.
const assert = require("node:assert");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const vm = require("node:vm");

const ui = join(__dirname, "../../examples/plugins/vrm-viewer/ui");
const page = { console, navigator: { userAgent: "test" }, TextDecoder, URL, AbortController };
page.window = page.self = page;
vm.createContext(page);
for (const file of ["vendor.js", "textures.js"]) {
  vm.runInContext(readFileSync(join(ui, file), "utf8"), page, { filename: file });
}

function parse(textures) {
  const loader = new page.VRMKit.GLTFLoader();
  loader.register(page.embeddedTextures);
  const json = { asset: { version: "2.0" }, textures, images: [{ bufferView: 0 }] };
  return loader.parseAsync(JSON.stringify(json), "");
}

(async () => {
  for (const name of ["EXT_texture_webp", "KHR_texture_basisu"]) {
    await assert.rejects(parse([{ extensions: { [name]: { source: 0 } } }]), {
      message: "The model uses an unsupported texture format.",
    });
  }
  await parse([{ source: 0 }]);
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
