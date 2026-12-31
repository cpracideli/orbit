// Generated from ../schema/plugin-api.schema.json. Do not edit.
// UPDATE_SDK=1 cargo test -p orbit-plugins --test sdk

export type AgentState = "idle" | "running" | "waiting_input" | "exited";

/** A message from a plugin tab to Orbit. */
export type BridgeCall = { id: string; method: "events.subscribe"; params: { name: EventName }; v: 1; view: string } | { id: string; method: "events.unsubscribe"; params: { name: EventName }; v: 1; view: string } | { id: string; method: "commands.run"; params: { args?: unknown; id: string }; v: 1; view: string } | { id: string; method: "storage.get"; params: { key: string }; v: 1; view: string } | { id: string; method: "storage.set"; params: { key: string; value: unknown }; v: 1; view: string } | { id: string; method: "net.fetch"; params: { init?: Record<string, unknown>; url: string }; v: 1; view: string } | { id: string; method: "workspace.readText"; params: { path: string }; v: 1; view: string } | { id: string; method: "process.request"; params: { method: string; params?: unknown }; v: 1; view: string } | { id: string; method: "theme.current"; params?: Record<string, never>; v: 1; view: string };

export type BridgeError = { code: BridgeErrorCode; message: string };

export type BridgeErrorCode = "too_large" | "invalid_message" | "unsupported_version" | "unknown_view" | "bad_origin" | "unknown_method" | "invalid_params" | "denied" | "not_supported";

/** The answer to a BridgeCall. */
export type BridgeReply = { id: string | null; ok: true; result: unknown; v: 1 } | { error: BridgeError; id: string | null; ok: false; v: 1 };

export type Capability = "ai:pre_prompt" | "ai:post_response" | "ai:tool_guard" | "events:read" | "ui:tab" | "ui:sidebar" | "ui:companion" | "ui:statusbar" | "commands" | "storage" | "net:allowlist" | "fs:workspace_read" | "flow:hooks" | "agents:prompt" | "process:unsandboxed";

export type Command = { id: string; title: string };

export type CommandRunParams = { command: string };

export type Companion = { entry: string; id: string; renderer: string };

export type Contributes = { commands?: Array<Command>; companions?: Array<Companion>; sidebar?: Sidebar; statusBar?: Array<StatusItem>; tabs?: Array<Tab> };

export type Engines = { orbit: string; pluginApi: "1" };

export type EventName = "agent.status" | "terminal.closed";

export type EventParams = { dropped: number; event: "agent.status"; status: AgentState; terminal: string } | { dropped: number; event: "terminal.closed"; terminal: string };

export type Hook = { onFailure?: "continue" | "ask"; point: HookPoint; timeoutMs?: number };

export type HookParams = { origin: Origin | null; point: HookPoint; text: string; tool: string | null };

export type HookPoint = "prompt.transform" | "prompt.context" | "response.observe" | "tool.guard" | "flow.node.before" | "flow.node.after";

export type HookResult = { type: "continue" } | { text: string; type: "replace_prompt" } | { text: string; type: "add_context" } | { reason: string; type: "block" } | { reason: string; type: "ask_user" } | { items: Array<PluginAction>; type: "actions" };

/** A request from the plugin process to Orbit. */
export type HostRequest = { id: RpcId; jsonrpc: "2.0"; method: "storage.get"; params: { key: string } } | { id: RpcId; jsonrpc: "2.0"; method: "storage.set"; params: { key: string; value: unknown } } | { id: RpcId; jsonrpc: "2.0"; method: "storage.delete"; params: { key: string } } | { id: RpcId; jsonrpc: "2.0"; method: "storage.keys"; params?: Record<string, never> } | { id: RpcId; jsonrpc: "2.0"; method: "events.subscribe"; params: { events: Array<EventName> } } | { id: RpcId; jsonrpc: "2.0"; method: "events.unsubscribe"; params?: { events?: Array<EventName> } };

/** The plugin.json file. Orbit enforces more rules than types can express. */
export type Manifest = { activation?: Array<string>; capabilities?: Array<Capability>; contributes?: Contributes; engines: Engines; hooks?: Array<Hook>; id: string; name: string; net?: Net; process?: Process; schemaVersion: 1; version: string };

export type Net = { allow?: Array<string> };

/** A notification from Orbit to the plugin process. */
export type OrbitNotification = { jsonrpc: "2.0"; method: "events.event"; params: EventParams };

/** A request from Orbit to the plugin process. */
export type OrbitRequest = { id: RpcId; jsonrpc: "2.0"; method: "hook.run"; params: HookParams } | { id: RpcId; jsonrpc: "2.0"; method: "command.run"; params: CommandRunParams };

export type Origin = { depth: number; plugin: string };

export type PluginAction = { text: string; type: "queue_prompt" };

/** A notification from the plugin process to Orbit. */
export type PluginNotification = { jsonrpc: "2.0"; method: "sidebar.set"; params: { nodes: Array<SidebarNode> } } | { jsonrpc: "2.0"; method: "statusBar.set"; params: { id: string; text: string } };

export type Process = { entry: string; runtime: Runtime };

export type RpcError = { code: number; data?: unknown; message: string };

export type RpcId = number | string;

/** A response, in either direction. */
export type RpcResponse = { id: RpcId; jsonrpc: "2.0"; result: unknown } | { error: RpcError; id: RpcId; jsonrpc: "2.0" };

export type Runtime = "deno" | "node" | "python" | "native";

export type Sidebar = { nodes?: Array<SidebarNode>; title: string };

export type SidebarItem = { badge?: string; children?: Array<SidebarItem>; command?: string; label: string };

export type SidebarNode = { text: string; type: "markdown" } | { text: string; tone?: "neutral" | "success" | "warning" | "danger"; type: "badge" } | { command: string; label: string; type: "button" } | { items: Array<SidebarItem>; type: "list" } | { items: Array<SidebarItem>; type: "tree" };

export type StatusItem = { command?: string; id: string; text: string };

export type StorageDeleteResult = { deleted: boolean };

export type StorageGetResult = { found: boolean; value: unknown };

export type StorageKeysResult = { keys: Array<string> };

/** The result of events.subscribe and events.unsubscribe. */
export type SubscriptionResult = { events: Array<EventName> };

export type Tab = { entry: string; fallback?: Array<SidebarNode>; id: string; title: string };

export type ThemeTokens = { accent: string; background: string; dark: boolean; surface: string; text: string };
