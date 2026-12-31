// Answers the Ping command, from the tab or the Command Palette.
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

function handle(request: Request): Reply {
  if (request.method === "command.run" && request.params?.command === "ping") return { result: null };
  return notFound;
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
