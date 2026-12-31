# Orbit plugin SDK

TypeScript types for plugin API 1: `plugin.json`, the stdio JSON-RPC protocol
and hooks, and `window.orbit`. It is not published to any registry.

- `schema/plugin-api.schema.json`: the JSON Schema of the API.
- `src/generated.ts`: generated from the schema. Do not edit it.
- `src/index.ts`: `window.orbit`, written by hand because a schema cannot describe functions.

`cargo test` fails when the schema, the generated types and the Rust code
disagree. Real messages are checked in both directions: the manifest, the
process protocol, the hooks and the messages of a tab
(`crates/orbit-plugins/tests/sdk.rs`, and `*_match_the_sdk_schema` in
`apps/orbit`). Not checked:

- the argument and return types of the functions in `OrbitApi`; only its member
  names are compared with the script Orbit injects;
- a new optional parameter that Orbit starts to accept in a storage, event,
  `sidebar.set`, `statusBar.set` or tab message and the schema does not list;
- a new method that Orbit sends to a process from outside `plugin_host.rs`.

After changing the schema, regenerate the types with:

```bash
UPDATE_SDK=1 cargo test -p orbit-plugins --test sdk
```

The schema describes shapes only. Orbit also enforces limits and rules between
fields: see [docs/PLUGINS.md](../../docs/PLUGINS.md) and run
`orbit plugin validate`.

An installed plugin cannot import files outside its own folder, so copy the
types you need into it. Examples are in [examples/plugins](../../examples/plugins).
