# Automatic tasks

Orbit can split a large request to an agent into smaller tasks, run each one with the model that fits it and put the result together. It is **off** until you turn on *Settings > Orchestrator > Split requests into tasks automatically*.

It runs on the same engine as the Orchestrator (Flow): the same plan, dependencies, worktrees, history and process handling. What you ask in the Flow tab itself, in any of its modes, does not go through any of this.

**It uses more of your plan.** Each split request adds one call to plan it, and every task is an agent of its own. A plan that ends in several places also gets a closing task that reviews and joins the results.

## Which requests are split

Orbit looks at what you send to an agent tab:

- from the message composer (`Ctrl+Shift+I`), for every built-in agent;
- typed straight into Claude Code, when *Settings > Agents > Agent requests* is on, because Claude Code tells Orbit about a prompt before it starts on it. The other CLIs do not, so what you type in their own screen goes straight to them.

Requests from the queue, the phone and the API are never split.

First comes a check on your computer, without any model. It counts the different kinds of work asked for (create, fix, refactor, test, document...), the items of a list, words of sequence ("then", "finally") and of scope ("the whole project"), and the length. Pasted code does not count.

| Result | Example | What happens |
| --- | --- | --- |
| Simple | "Fix the typo in the title" | Goes straight to the agent |
| Medium | "Create the sign-up screen, write its tests and update the docs" | Goes to the planner |
| Complex | A long list, or a change across the project | Goes to the planner |

A request that leans on the conversation ("the plan you suggested"), a command (`/clear`) or a message with an image is always simple, because a task would not see what it refers to. Write "do not split" or "split into tasks" at the beginning or the end of the request to decide it yourself.

Then the planner answers with a plan of up to 6 tasks, or says that one agent does it in a single step. In that case, and whenever the plan is not valid, the planner fails or takes longer than 4 minutes, the request goes whole to the agent you sent it to.

## Which model runs each task

The planner gives each task a complexity, which maps to a profile:

| Profile | For | Claude Code | Codex | Antigravity |
| --- | --- | --- | --- | --- |
| Economy (`low`) | searching, summarizing, small edits | haiku | gpt-5-mini | Flash, low |
| Balanced (`medium`) | implementing, refactoring, tests, and the plan itself | sonnet | gpt-5 | Flash, medium |
| Advanced (`high`, `reasoning`) | architecture, hard bugs, the closing review | opus | gpt-5, high effort | Flash, high |

These are the models the Orchestrator already used, in the agent that got the request. Orbit has no model list or API keys of its own: "available" means that the CLI is installed. In *Settings > Orchestrator* you can choose another model for each profile, from any installed agent.

The **default model** is the reserve. It is the one chosen for the tab, or else the one in *Settings > Agents > Claude defaults*, or else whatever the CLI is set to. It is used:

- in every task, when *Automatic model per task* is off;
- in GitHub Copilot, OpenCode and Qwen Code, unless you choose models for the profiles;
- when the CLI refuses the model of a task, for example because your account does not have it. The task runs once more, now with the default model;
- when the agent of the model you chose is no longer installed (then the profile's own model is tried first).

## What each task sees

Its own instructions, the files the planner says it should start from, and a short summary of the tasks it depends on. It does not get the conversation of the tab nor what the other tasks did.

With [semantic context](SEMANTIC-CONTEXT.md) on, the plan and each task also get the signatures of the code they mention, as in any Flow.

Tasks that change code run in a worktree that starts from your files as they were when you sent the request, uncommitted changes included. Files that look like secrets and very large ones stay out. Outside a Git repository, only plans that change no files are run; the others go whole to the agent.

## Following it

A strip at the top of the agent tab shows the plan: each task, its state, the agent and model that run it and the time. You can fold it, stop it, open it in Flow or, before the tasks start, send the request straight to the agent. Only one Flow runs at a time, so while one is running new requests go to the agents as usual.

At the end, the strip shows the answer of the closing task.

If the project had no uncommitted changes when you sent the request and every task ended well, the work is already committed in the branch you were on, [as in any Flow](WORKTREES.md#where-the-work-of-a-flow-goes). To go back, use `git revert` or `git reset`.

Otherwise the changes wait for you, because the tasks started from files you had not committed, and committing those is up to you. The strip then offers:

- **Bring N files into the project** puts the changes in your files, without a commit. Files you changed in other lines get both changes, and files you changed in the same lines stay as you left them, with a warning. To go back, use [Undo a request](UNDO.md). Until you press it, nothing in your project changes.

In both cases, **Tell the agent** sends the request and the result to the agent of the tab, so that the conversation can go on from there. That is one more message to it.

Closing the strip or Orbit before bringing the changes does not delete them: they stay in the `orbit/` branches of the run, listed in the Flow history. While a tab has changes to bring, its next requests go straight to the agent.
