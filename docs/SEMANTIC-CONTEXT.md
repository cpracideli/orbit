# Semantic context

A message such as `@src/orders.rs why does load_orders fail?` makes many agents send the whole file to the model, when most of the time its signatures and one function are enough. The **Semantic Context Engine** writes that shorter version. It is off until you turn it on in *Settings > Agents > Semantic context*, because it changes what is sent to the agents.

## What goes with a message

Orbit looks at the files and names the message mentions and adds one block, between `<semantic_context>` tags, with:

- the **signatures** of the mentioned files, with line numbers, so the agent can read only the part it needs;
- the **definition** of the names in the message, and the types their signatures use;
- the **references** to those names in other files;
- the **errors and warnings** the language server reported in those files, when *Inject LSP diagnostics automatically* is on.

A message that names no code goes exactly as you wrote it. Text that looks like a known kind of secret is masked, and files with credentials or outside the project are never read. What a conversation already received in the last 10 minutes is not sent again.

**Whole files.** A file mentioned with `@` gives way to its signatures only when all of this is true: the agent sends the content of mentioned files (Claude Code, Qwen Code, Copilot and OpenCode; Codex sends only the path), the file is Rust, TypeScript, JavaScript, Python or Go, Git says it has no changes, it takes about 800 tokens or more, and the signatures are really smaller. A file that you or the agent changed goes whole, because its content is what the message is about. The block says which files were shortened, so the agent can still open them.

## When the context fills up

The [context notice](COSTS.md#long-contexts) also sets the size of the block. Below it, the block has up to about 8,000 characters. At the first notice it is limited to 5,000 and at the second one to 3,000, and from the first notice on Orbit only replaces files and adds nothing else. **Continue clean** adds the signatures of the files touched to the handover.

## Where it applies

- messages sent to an agent from the prompt composer and the [request queue](QUEUE.md);
- **Continue clean**;
- Flow: the planner, each step and the advisor's plan and failure opinions. A step with nothing to look up gets the structural map of the repository.

It does **not** reach what you type straight into the agent's own screen, what you send from the phone, tabs of an Orbit Server, and the files an agent decides to read by itself. Orbit doesn't control those.

## With and without a language server

Orbit asks only the language servers that are **already running** for the editor, in folders you trusted. It never starts one for this. Files are opened in the server for reading and closed again; what is on the editor is left alone.

Without a server for the file, or when it doesn't answer in time, Orbit reads the text itself and uses the same structural index as Flow. That gives signatures, definitions and references by name, but no compiler errors. There is no notice, and the message is never held for it: each question to a server waits up to 0.4 s, all of them 1.2 s, and after 2.5 s in total the message goes as it was written. All of it runs outside the interface thread.

Signatures are kept in memory per file and read again when the file's size or modification time changes.

## Tokens saved

The AI pill of the status bar shows, for the tab on screen, about how many tokens were not sent, and the notice after sending names the files. A Flow step says it in its output. The number is an estimate: the characters of the files the agent would have attached, minus the block Orbit sent, divided by 4. What the block adds to a message that replaced no file is not counted as a saving. If the agent reads the file later anyway, the real saving is smaller.

## `config.toml`

```toml
[semantic_context]
enabled = true          # default: false
lsp_diagnostics = false # default: true, counts only while enabled
```

The code is in `crates/orbit-core/src/semantic_context.rs`. `SemanticEngine::prepare_within` takes a message and gives it back with the block.
