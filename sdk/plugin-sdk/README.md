# Orbit plugin SDK

TypeScript types for plugin API 1: `plugin.json`, the stdio JSON-RPC protocol
and hooks, and `window.orbit`. It is not published to any registry.

- `schema/plugin-api.schema.json`: the JSON Schema of the API.
- `src/generated.ts`: generated from the schema. Do not edit it.
- `src/index.ts`: message envelopes and `window.orbit`.

`cargo test -p orbit-plugins --test sdk` fails when the schema, the generated
types and the Rust code disagree. After changing the schema, regenerate with:

```bash
UPDATE_SDK=1 cargo test -p orbit-plugins --test sdk
```

The schema describes shapes only. Orbit also enforces limits and rules between
fields: see [docs/PLUGINS.md](../../docs/PLUGINS.md) and run
`orbit plugin validate`.

An installed plugin cannot import files outside its own folder, so copy the
types you need into it. Examples are in [examples/plugins](../../examples/plugins).
