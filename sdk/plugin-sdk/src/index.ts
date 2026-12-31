// Types for Orbit plugins, plugin API 1. Types only: there is no runtime code.
// Do not import this from an installed plugin: Orbit requires every module to
// live inside the plugin folder, so copy what you need into it.

export * from "./generated.ts";

import type { BridgeCall, ThemeTokens } from "./generated.ts";

/**
 * `window.orbit` in a plugin tab. Today only `theme.current` and `commands.run`
 * without `args` are executed; other methods are rejected with `not_supported`
 * or another `BridgeError`, and no events are delivered to the page.
 */
export interface OrbitApi {
  readonly apiVersion: 1;
  call(method: BridgeCall["method"], params?: Record<string, unknown>): Promise<unknown>;
  readonly commands: { run(id: string, args?: unknown): Promise<unknown> };
  readonly theme: { current(): Promise<ThemeTokens> };
}

declare global {
  interface Window {
    readonly orbit: OrbitApi;
  }
}
