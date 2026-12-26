# Output cards

When a command finishes, Orbit reads its output. If it is a test run or JSON, a card shows up below the command. Everything else stays as it was.

## What becomes a card

| Output | Card |
| --- | --- |
| `cargo test`, pytest, Jest, Vitest, run directly or through a script (`npm test`, `make test`...) | How many passed and failed, and one line per failure: name, file and line, and the reason |
| A JSON list of objects | A table, one row per object. Fields keep their order and numbers keep every digit |
| A JSON object printed in one or two lines | One row per field |

A card lists up to 8 failures or 10 items and counts the rest.

## When there is no card

Orbit only shows a card when it is certain. The output stays as text when:

- the failures found are not exactly the ones that the tool counted, or the exit code says something else;
- the output went through a pipe (`cargo test | tail`), except `tee`, or comes from a viewer such as `cat` or `gh`;
- two test tools ran in the same command;
- it has more than 512 KB, or part of it already left the history;
- the pane is too small, or the tab is not showing command blocks (agents and full-screen programs).

## The original output

The card never changes the output. When all of it fits on the screen it folds into the card, and **Show the original output** brings it back. When it is longer, it stays above the card. **Copy output**, search, selection and the local API always use the original text. A search that finds something in a folded output opens it.

## Buttons

- **Send to ...** sends the failures to the agent named on the button: an agent open in the same repository or worktree, a free one first. Without one, the button offers to open a new agent. The name only changes when that agent closes, when you open the first agent of the repository or when you press **Switch agent**. Nothing is sent before the click. If the agent is busy, is asking something, has text typed in its own field or is at the usage limit, nothing is sent and a notice says why. Secrets are masked in the text sent.
- **Run only the failed ones** runs `cargo test ... -- --exact <names>` or `pytest ... --lf`. It shows up only for a plain `cargo test` or pytest command.
- The file and line of a failure open in the editor.
- **Open formatted** opens the JSON in the editor, one value per line.

With "Hide secrets on screen" on, the card hides them too.

Turn the cards off in Settings > Terminal > Command output, or with `output_cards = false` in `config.toml`.

## For who changes the code

`orbit_core::output_cards` recognizes the output. It is pure and runs in another thread, once per finished command. The files in `testdata/` are real outputs of each tool. `terminal/output_card.rs` draws the card and finds the button under the mouse; its size depends on what it shows, never on the size of the output. `BlockRowLayout`, in `terminal/widget.rs`, opens the space for it. `app/output_cards.rs` does what the buttons say.
