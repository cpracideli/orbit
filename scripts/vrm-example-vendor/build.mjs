// Writes the plugin's ui/vendor.js and the license notices of what is in it.
// Run `npm ci && npm run build` in this folder after changing a version.
import { readFileSync, writeFileSync } from "node:fs";
import { build } from "esbuild";

const ui = new URL("../../examples/plugins/vrm-viewer/ui/", import.meta.url);
const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const versionOf = (name) => JSON.parse(read(`node_modules/${name}/package.json`)).version;

const result = await build({
  entryPoints: ["entry.js"],
  bundle: true,
  minify: true,
  format: "iife",
  globalName: "VRMKit",
  target: "es2020",
  legalComments: "none",
  metafile: true,
  write: false,
});

// Every package that ended up in the bundle, not only the direct dependencies.
const names = new Set();
for (const input of Object.keys(result.metafile.inputs)) {
  const match = input.match(/node_modules\/((?:@[^/]+\/)?[^/]+)/);
  if (match) names.add(match[1]);
}

const list = [...names].sort().map((name) => `${name} ${versionOf(name)}`);
writeFileSync(
  new URL("vendor.js", ui),
  `/* MIT, see THIRD_PARTY_LICENSES.txt: ${list.join(", ")} */\n${result.outputFiles[0].text}`,
);

const notices = [...names].sort().map((name) => {
  const meta = JSON.parse(read(`node_modules/${name}/package.json`));
  if (meta.license !== "MIT") throw new Error(`${name} is ${meta.license}, not MIT`);
  let text;
  for (const file of ["LICENSE", "LICENSE.md", "license"]) {
    try {
      text = read(`node_modules/${name}/${file}`);
      break;
    } catch {}
  }
  if (!text) throw new Error(`no license file in ${name}`);
  return `${name} ${meta.version}\n\n${text.trim()}\n`;
});
writeFileSync(new URL("THIRD_PARTY_LICENSES.txt", ui), notices.join(`\n${"-".repeat(72)}\n\n`));
