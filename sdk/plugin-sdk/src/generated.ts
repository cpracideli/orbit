// Generated from ../schema/plugin-api.schema.json. Do not edit.
// UPDATE_SDK=1 cargo test -p orbit-plugins --test sdk

export type AgentState = "idle" | "running" | "waiting_input" | "exited";

export type BridgeError = { code: BridgeErrorCode; message: string };

export type BridgeErrorCode = "too_large" | "invalid_message" | "unsupported_version" | "unknown_view" | "bad_origin" | "unknown_method" | "invalid_params" | "denied" | "not_supported";

export type BridgeMethod = "events.subscribe" | "events.unsubscribe" | "commands.run" | "storage.get" | "storage.set" | "net.fetch" | "workspace.readText" | "process.request" | "theme.current";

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

export type HostMethod = "storage.get" | "storage.set" | "storage.delete" | "storage.keys" | "events.subscribe" | "events.unsubscribe";

/** The plugin.json file. Orbit enforces more rules than types can express. */
export type Manifest = { activation?: Array<string>; capabilities?: Array<Capability>; contributes?: Contributes; engines: Engines; hooks?: Array<Hook>; id: string; name: string; net?: Net; process?: Process; schemaVersion: 1; version: string };

export type Net = { allow?: Array<string> };

export type NotificationMethod = "sidebar.set" | "statusBar.set";

export type OrbitMethod = "hook.run" | "command.run" | "events.event";

export type Origin = { depth: number; plugin: string };

export type PluginAction = { text: string; type: "queue_prompt" };

export type Process = { entry: string; runtime: Runtime };

export type RpcError = { code: number; data?: unknown; message: string };

export type RpcId = number | string;

export type Runtime = "deno" | "node" | "python" | "native";

export type Sidebar = { nodes?: Array<SidebarNode>; title: string };

export type SidebarItem = { badge?: string; children?: Array<SidebarItem>; command?: string; label: string };

export type SidebarNode = { text: string; type: "markdown" } | { text: string; tone?: "neutral" | "success" | "warning" | "danger"; type: "badge" } | { command: string; label: string; type: "button" } | { items: Array<SidebarItem>; type: "list" } | { items: Array<SidebarItem>; type: "tree" };

export type StatusItem = { command?: string; id: string; text: string };

export type Tab = { entry: string; fallback?: Array<SidebarNode>; id: string; title: string };

export type ThemeTokens = { accent: string; background: string; dark: boolean; surface: string; text: string };
