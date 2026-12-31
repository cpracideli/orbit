// Types for Orbit plugins, plugin API 1. Types only: there is no runtime code.
// Do not import this from an installed plugin: Orbit requires every module to
// live inside the plugin folder, so copy what you need into it.

export * from "./generated.ts";

import type {
  BridgeError,
  BridgeMethod,
  CommandRunParams,
  EventName,
  EventParams,
  HookParams,
  HookResult,
  RpcError,
  RpcId,
  SidebarNode,
  ThemeTokens,
} from "./generated.ts";

/** A request from Orbit to the plugin process, one JSON object per line. */
export type OrbitRequest =
  | { jsonrpc: "2.0"; id: RpcId; method: "hook.run"; params: HookParams }
  | { jsonrpc: "2.0"; id: RpcId; method: "command.run"; params: CommandRunParams };

/** A notification from Orbit to the plugin process. */
export type OrbitNotification = { jsonrpc: "2.0"; method: "events.event"; params: EventParams };

/** A notification from the plugin process to Orbit. */
export type PluginNotification =
  | { jsonrpc: "2.0"; method: "sidebar.set"; params: { nodes: SidebarNode[] } }
  | { jsonrpc: "2.0"; method: "statusBar.set"; params: { id: string; text: string } };

/** A request from the plugin process to Orbit. */
export type HostRequest = { jsonrpc: "2.0"; id: RpcId } & (
  | { method: "storage.get"; params: { key: string } }
  | { method: "storage.set"; params: { key: string; value: unknown } }
  | { method: "storage.delete"; params: { key: string } }
  | { method: "storage.keys"; params?: Record<string, never> }
  | { method: "events.subscribe"; params: { events: EventName[] } }
  | { method: "events.unsubscribe"; params?: { events?: EventName[] } }
);

export type RpcResponse<T = unknown> =
  | { jsonrpc: "2.0"; id: RpcId; result: T }
  | { jsonrpc: "2.0"; id: RpcId; error: RpcError };

export type HookResponse = RpcResponse<HookResult>;

/** A message from a plugin tab to Orbit. */
export interface BridgeCall {
  v: 1;
  id: string;
  view: string;
  method: BridgeMethod;
  params?: Record<string, unknown>;
}

export type BridgeReply =
  | { v: 1; id: string | null; ok: true; result: unknown }
  | { v: 1; id: string | null; ok: false; error: BridgeError };

/**
 * `window.orbit` in a plugin tab. Today only `theme.current` and `commands.run`
 * without `args` are executed; other methods are rejected with `not_supported`
 * or another `BridgeError`, and no events are delivered to the page.
 */
export interface OrbitApi {
  readonly apiVersion: 1;
  call(method: BridgeMethod, params?: Record<string, unknown>): Promise<unknown>;
  readonly commands: { run(id: string, args?: unknown): Promise<unknown> };
  readonly theme: { current(): Promise<ThemeTokens> };
}

declare global {
  interface Window {
    readonly orbit: OrbitApi;
  }
}
