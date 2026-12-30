# Clone a repository into a new project

Orbit clones a repository and adds the folder as a project, without a terminal.

## Where it is

- Home screen: **Clone repository**.
- Project list: the **+** button, then **Clone from Git or Azure DevOps**.
- Command Palette: **Clone repository**.

## Steps

1. **Which repository.** Paste an address, or pick from the list. The field takes HTTPS and SSH addresses, the page of a repository copied from the browser, `owner/repo` for GitHub and a whole `git clone` command. `Tab` switches between GitHub and Azure DevOps.
2. **Where.** Orbit suggests the folder where the project on screen lives and the name of the repository. Missing folders are created. A folder with something in it is never touched: if it already has this same repository, Orbit offers to add it.
3. **Clone.** The dialog shows the progress and can cancel. `Esc` leaves the clone running in the background, with a row in the project list; the project joins the list when it ends, without taking the screen.

A clone that fails or is cancelled deletes only what it wrote.

## Lists and logins

| Source | List of repositories | Login of the clone |
| :--- | :--- | :--- |
| GitHub | The account connected to the GitHub CLI (`gh auth login`) | The GitHub CLI, then the login git already has |
| Azure DevOps | A token (PAT) that can read **Code** | The token, then the login git already has |
| Any other server | None, paste the address | The login git already has (credential manager, SSH key) |

The Azure DevOps token is the one of the sprint panel. On Windows it is kept in the Credential Manager, one for each organization; on Linux and macOS Orbit reads it from `AZURE_DEVOPS_EXT_PAT` and does not store it. A token limited to **Work Items** cannot list or clone, but the clone still goes on with the login of git.

Without `gh` or a token, pasting the address works with whatever login git has on the computer. With SSH, a server never used before has to be accepted once in a terminal.

## What Orbit does with passwords

- A password or token inside a pasted address is taken out of it and used only for that clone. The `origin` of the project never has it.
- A token reaches git through a credential helper that reads it from the environment of that one process. It is not in the command line, in the messages or in any file.
- The saved Azure DevOps token goes only to Azure DevOps, and only over HTTPS.
- Addresses that make git run a program (`ext::`) are refused.

## Limits

- Submodules, a branch other than the default one and shallow clones are not in the dialog.
- A connection with no data for 60 seconds counts as lost.
