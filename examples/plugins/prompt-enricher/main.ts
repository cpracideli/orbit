// Adds the same short checklist to each prompt, as extra context.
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

const CHECKLIST = [
  "Keep the change small and focused.",
  "Run the tests that cover the change before you finish.",
  "Say what you could not verify.",
].map((line) => `- ${line}`).join("\n");

function handle(request: Request): Reply {
  if (request.method !== "hook.run" || request.params?.point !== "prompt.context") return notFound;
  return { result: { type: "add_context", text: CHECKLIST } };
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
