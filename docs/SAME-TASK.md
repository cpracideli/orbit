# The same task in several agents

Give one task to 2 to 5 agents, each in its own worktree, compare what they did and keep one result.

Open it from the palette (`Ctrl+K`, "Send the same task to several agents") or from **The same task in several agents** in the agent picker (`Ctrl+Shift+A`). Write the task and choose how many of each agent. It can be the same agent more than once.

**It costs more.** Every agent reads the project and works on its own, so expect about as many times the usage of one agent as the number of agents you open. Orbit shows the number and asks before starting, and changing the task or the number asks again.

## Starting

Each agent gets a branch and a folder next to the project, created from the last commit and [set up like any other worktree](WORKTREES.md): local files such as `.env` are copied, and your set-up command runs in each one. Uncommitted changes in the project are not seen by the agents, and Orbit says so when there are any.

The task is sent when the agent is ready. If it first asks whether you trust the folder, answer it in its tab and the task goes right after.

Requests in the [queue](QUEUE.md) that are for any agent skip these agents, because they work in a copy of the project. A request with one of their tabs chosen still goes to it.

## Comparing

Open "Compare the agents' results" from the palette. For each agent you see what it is doing, the files it changed with the difference, and its cost when Orbit knows it (Claude Code and Antigravity). With a subscription, that value is only what the usage would cost on the API.

Changes count from the moment the worktree was ready, whether the agent committed or not. Files that your set-up command creates and Git does not ignore are counted too.

## Keeping a result

**Bring into the project** first lists what will change, file by file. The project's files change, and nothing is committed.

- A file you did not touch gets the agent's version.
- A file you changed in other lines gets both changes.
- A file you changed in the same lines stays as you left it, and the list says so.

To go back, use [Undo a request](UNDO.md): the result shows up there like any request. You can bring results from more than one agent. An agent that is still working has to stop first.

## Closing the agents

Bringing a result closes nothing. **Close this one**, **Close the others** and **Close all** ask first and then, for each agent:

1. close its tab and any other tab in its folder;
2. save the files it changed, and stop there if that fails;
3. delete the folder;
4. delete its branch, unless the agent made commits on it.

What each agent changed can still be compared and brought in for 7 days. These do not stay: files that Git ignores and files over 10 MB. When there are changed files over 10 MB, the question lists them.

On Windows, a folder that another program is using cannot be deleted. Orbit checks before deleting anything, leaves the folder whole and tells you, so you can close the program and try again.

## Where it is kept

The list is in `agent-races.json` in the configuration folder, and the files are in the same copies used by [Undo a request](UNDO.md#where-the-copies-are). Deleting those copies in **Settings > Agents** also deletes these results.
