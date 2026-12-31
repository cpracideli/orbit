// Asks before risky shell commands and blocks a few destructive ones.
// An example of the hook, not a security boundary: patterns are easy to bypass.
const decoder = new TextDecoder();
const encoder = new TextEncoder();

async function send(message: unknown) {
  let bytes = encoder.encode(JSON.stringify(message) + "\n");
  while (bytes.length > 0) {
    bytes = bytes.subarray(await Deno.stdout.write(bytes));
  }
}

type Request = {
  id?: number | string;
  method?: string;
  params?: { point?: string; text?: string; tool?: string | null; command?: string };
};

type Reply = { result: unknown } | { error: { code: number; message: string } };

const notFound: Reply = { error: { code: -32601, message: "method not found" } };

const BLOCK: [RegExp, string][] = [
  [/\brm\s+-(?:rf|fr)\s+(?:\/|~)(?:\s|"|$)/, "deletes the root or home folder"],
  [/\bmkfs(?:\.\w+)?\s/, "formats a disk"],
];
const ASK: [RegExp, string][] = [
  [/\brm\s+-\w*r/, "removes folders recursively"],
  [/\bgit\s+push\b[^\n]*(?:--force|\s-f\b)/, "force-pushes"],
  [/\bgit\s+reset\s+--hard\b/, "discards local changes"],
];

/** The arguments arrive as compact JSON; only shell commands are inspected. */
function commandOf(text: string): string {
  const args = JSON.parse(text);
  return typeof args?.command === "string" ? args.command : "";
}

function handle(request: Request): Reply {
  if (request.method !== "hook.run" || request.params?.point !== "tool.guard") return notFound;
  if (request.params.tool !== "Bash") return { result: { type: "continue" } };
  // Arguments that cannot be read throw: no answer, so Orbit asks the user.
  const command = commandOf(request.params.text ?? "");
  for (const [rules, type] of [[BLOCK, "block"], [ASK, "ask_user"]] as const) {
    const hit = rules.find(([pattern]) => pattern.test(command));
    if (hit) return { result: { type, reason: `This command ${hit[1]}.` } };
  }
  return { result: { type: "continue" } };
}

let buffer = "";
for await (const chunk of Deno.stdin.readable) {
  buffer += decoder.decode(chunk, { stream: true });
  const lines = buffer.split("\n");
  buffer = lines.pop() ?? "";
  for (const line of lines) {
    try {
      const request: Request = JSON.parse(line);
      // Notifications need no answer.
      if (request.id === undefined) continue;
      await send({ jsonrpc: "2.0", id: request.id, ...handle(request) });
    } catch (error) {
      console.error("could not handle a message:", error);
    }
  }
}
