# GitManager

> Manage repositories and worktrees, review GitLab merge requests, and pick up Claude Code and Codex sessions by ticket or day. GitManager runs on Windows as a single portable executable (~15 MB).

![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)
![Rust](https://img.shields.io/badge/rust-stable-orange.svg)
![Platform: Windows](https://img.shields.io/badge/platform-Windows-blue.svg)
[![Build](https://img.shields.io/github/actions/workflow/status/TimAltmann/gitmanager/ci.yml?branch=main&label=build)](https://github.com/TimAltmann/gitmanager/actions)

[AI sessions and work week](#ai-sessions-and-work-week) · [Download](#-download--installation) · [Merge requests](#-merge-requests) · [Configuration](#-configuration)

GitManager supports **English and German**. Switch languages in the top bar or under **Settings → Language**.

## 🎬 Demo

![Repository list with favorites, branch controls and GitLab status](assets/media/repo-list.png)

Pin a repository, [search its branches](assets/media/repo-branch-search.png) or open it in your IDE. The status chips show local changes, incoming and outgoing commits, and the merge request checked out in each folder.

**[AI sessions and work week](#ai-sessions-and-work-week)** · [Watch the MP4](assets/media/demo-work-week.mp4)

Preview a conversation, expand a ticket and find the **Resume** button for the session you want.

![Preview a session and find its ticket in Work week](assets/media/demo-work-week.gif)

<details>
<summary>Watch branch switching, favorites and merge requests</summary>

**Branches and favorites** · [Watch the MP4](assets/media/demo-repos.mp4)

![Search for a branch, review the local changes dialog and pin a favorite](assets/media/demo-repos.gif)

**Merge requests** · [Watch the MP4](assets/media/demo-merge-requests.mp4)

![Filter merge requests, inspect checkout options and browse merged work](assets/media/demo-merge-requests.gif)

</details>

| Browse and clean up | Review and check out |
|---|---|
| ![Worktree menu](assets/media/repo-card-menu.png)<br>*Copy the path or branch, change the profile or remove a worktree.* | ![Merge Requests](assets/media/merge-requests.png)<br>*Review your own merge requests and those from others.* |
| ![Clean up](assets/media/cleanup.png)<br>*Find worktrees from merged requests and branches whose upstream is gone.* | ![Checkout menu](assets/media/mr-checkout.png)<br>*Check out a branch in a worktree, a new clone or an existing clone.* |
| ![Merged merge requests](assets/media/mr-merged.png)<br>*Browse work merged in the last 7, 30 or 90 days.* | ![Settings → Merge Requests](assets/media/settings-merge-requests.png)<br>*Check glab access and choose repositories.* |

> All [recordings](#screenshots--videos) use fictional repositories, people, prompts and GitLab responses. The Linux build runs in an offline Docker container, so paths start with `/home/demo/Code/`. The tray popup and terminal focus require Windows.

---

## 📥 Download & Installation

> **TL;DR — no installation needed. Download, double-click, add a folder in Settings, done.**

### Option 1 — GitHub Releases (recommended)

1. Go to **Releases** → https://github.com/TimAltmann/gitmanager/releases
2. Download `gitmanager-v<version>-windows-gnu.exe` from the release assets.
3. Double-click to run — portable, no installer, no admin rights.

On Windows x64, choose **Update now** when prompted, or use **Settings → General → Check for updates now**. Turning off startup checks still allows manual checks. GitManager downloads the stable release from GitHub, checks its size and SHA-256 digest, waits for Git operations, builds and scripts, and restarts at the same path. You can cancel before installation begins. Save any pending settings changes first.

Keep the EXE in a folder you can write to. The temporary helper keeps a backup until the new window initializes. If startup fails, it tries to restore and restart the previous version. The GitHub link remains available when the download cannot be verified or installed. Releases through v0.1.5 need a one-time manual upgrade to a version with the updater.

> CI builds also publish the `.exe` as a workflow artifact on every push to `main` (see `Actions → CI → Artifacts`).

### Option 2 — Build from source (no local Rust needed, via Docker)

**Linux / WSL:**
```bash
./scripts/build.sh
# -> ./gitmanager.exe + target/x86_64-pc-windows-gnu/release/gitmanager.exe
```

**Windows PowerShell:**
```powershell
.\scripts\build.ps1
```

**Manual (Docker):**
```bash
# GNU target (simple, needs mingw)
docker compose run --rm dev cargo build --target x86_64-pc-windows-gnu --release

# MSVC target (smaller, recommended for Store/AV)
docker compose run --rm dev cargo xwin build --target x86_64-pc-windows-msvc --release

# Tests & local run (Linux, no GUI in container)
docker compose run --rm dev cargo test
```

After building: double-click `gitmanager.exe`. On first launch go to `⚙ Settings` → add a path like `C:\Dev` → Save. The default profile `.NET` (scans `*.sln`, `*.slnf` and `*.slnx`) is pre-selected.

### Requirements

- **Runtime:** Windows 10/11 (the `.exe` runs anywhere; built via cross-compile).
- **Build only:** Docker + Docker Compose *or* a local Rust toolchain (`rustup target add x86_64-pc-windows-gnu`).
- **Merge Requests (optional):** GitLab CLI `glab` ≥ 1.111 — see [Merge Requests](#-merge-requests).

---

## ✨ Features

| Area | What it does |
|------|--------------|
| **🔍 Fast scan** | Scans configured root folders in parallel. Set the search depth from 1 to 10. |
| **🌿 Branch management** | Dropdown with search + `↻` refresh (local + remote `origin/*`). `git fetch --all` via button. Switch only when clean; if dirty: dialog `Stash & Switch` / `Force Discard`; if in merge/rebase: error only. Switching to a remote branch fast-forwards a local branch that is behind and never resets one with own commits. |
| **🔎 Search & worktrees** | Search field above the list (`Ctrl+F`, `Esc` clears) filters by name, branch, path and — for worktrees — the main repository; several words must all match. The list is split into *Repositories* and *Worktrees* (linked worktrees, labelled *worktree of {repo}*), both collapsible. `+ New worktree` (toolbar, or `⋯ → New worktree …` on a repository card) creates a worktree from an existing local or remote branch (`origin/x` → local `x` with upstream) or from a new branch based on any branch; branches already checked out in a worktree are greyed out. The folder is suggested as `{default folder}\{repo}-{branch}` — default folder in `Settings → General → Default folder for new worktrees`, empty = next to the repository — and can be edited or picked with `Browse …`. |
| **🔄 Fetch & behind indicator** | Background fetch of all repos every 10 min (`Settings → General → Auto-fetch interval`, 0 = off); worktrees of the same repository are fetched once. The `↓n` chip on the card shows *n commit(s) behind*. SSH uses the ssh-agent / Pageant or your keys in `%USERPROFILE%\.ssh`, HTTPS the Git credential manager; if that fails, the system `git` takes over. |
| **🔀 Merge Requests** | The badge counts reviews waiting for you. The view separates *My merge requests* (most approvals first, open or merged) and *From others* (chips `Reviewer` / `Mentioned` / `All open`) with approval bar, pipeline (click opens it in the browser), threads and review state, plus a search per column. Data comes from the GitLab CLI `glab`. Check out an MR branch into a new worktree, a new clone or an existing clone, then open an agent, shell, Explorer or IDE. See [Merge Requests](#-merge-requests). |
| **🖥 Tray popup** | Left-click the tray icon: compact popup with your repos (most recently used first, `Settings → Tray Icons → Max repos`), branch dropdown with filter, fetch button and the IDE / agent / shell / Explorer icons. Footer: `Main window` · `Merge Requests` (with badge) · `Quit`. Icon order and visibility in `Settings → Tray Icons`, tray icon for dark or light taskbars, optional `Minimize to tray on close`. |
| **🏷 Repo card & status chips** | Each card shows ☆ favorite, name (*worktree of {repo}* for linked worktrees), branch and solution dropdowns, then status chips: `✓ clean` / `• n changed` (staged, unstaged, untracked — respects `.gitignore`) / `Conflict` / `Merge in progress` (also rebase, cherry-pick, revert), `↑n` unpushed commits, `↓n` behind (click = fast-forward), the merge request checked out in this folder (`!iid · approvals · pipeline`, click jumps to it in the Merge Requests view) and separate tags for open Claude and Codex sessions: `{agent} waiting` (needs your answer), `{agent} working`, `{agent} ready` (turn finished) or `{agent} open` (no status yet, or the turn was aborted); on Windows a click brings the session's terminal to the front. Below: subject, author and age of the last commit. |
| **⬇ Pull (fast-forward only)** | Click the `↓n` chip: fetches the upstream and fast-forwards the branch when the working tree is clean and there are no own commits. Otherwise nothing is changed and a message says why (*local changes – commit or stash first*, *branch has diverged (↑a ↓b)*, *no upstream branch configured*). Never merges, rebases or resets. |
| **🧹 Clean up & remove worktree** | `⋯ → Remove worktree …` on a worktree card: a clean worktree is removed after a confirmation; uncommitted changes or unpushed commits are listed and need `Remove anyway`. `Delete local branch` is only offered when the branch is fully pushed or merged into the default branch; branches whose MR was merged (e.g. squash merges) are recognised by `Clean up …`. `Clean up …` in the toolbar runs `fetch --prune` and lists worktrees whose MR was merged (the local branch tip is part of the merged MR) or whose remote branch was deleted, plus local branches whose upstream is gone — each with reason and checkbox; dirty or unpushed entries and worktrees with an open MR or an open Claude or Codex session are pre-deselected and marked (`Remove worktree …` warns as well); results per entry. |
| **⭐ Favorites** | ☆/★ on repo and worktree cards and on AI session cards. Favorites are pinned to the top of their section (*Repositories*, *Worktrees*, sessions) and keep the chosen sort order among themselves. Stored in `config.json` (`favorite_repos`, `favorite_sessions`). |
| **📄 Project files** | Per-repo solution/project files (e.g. `.sln` for .NET, `Cargo.toml` for Rust) — dropdown with search, depth 3, cap 20, per-repo profile override possible. |
| **🚀 Open in IDE** | One-click open via official brand icons: **Visual Studio** (`devenv` via `vswhere`), **VS Code** (`code`), **Rider** (`rider`). Each card shows as many IDEs as will fit, prioritizing the last selection or profile default. Find the remaining IDEs under `⋯ → Open in`. Fully configurable per language profile (`program` + `args` with `{file}` `{dir}` `{repo}` placeholders). |
| **[AI Sessions](#ai-sessions-and-work-week)** | Find Claude Code and Codex sessions by repository, branch or prompt. Pin favorites, preview messages and resume a conversation. |
| **[Work week](#work-week)** | Browse activity by day, expand tickets across repositories and resume individual sessions. |
| **🤖 AI agents** | Launch any CLI agent in a terminal (`wt` → `powershell` → `cmd` auto-detected, `cmd /K` keeps window open). Presets: Claude, Codex, Gemini, Copilot, Cursor, Aider — add your own. |
| **📂 Explorer** | Icon button (`explorer` / `xdg-open`). |
| **🔧 Config dropdowns** | Per-profile XML `key=value` switching (`App.config` `<add key="Database" value="...">`) – define `file`, `key`, options in `Settings → Languages/Profiles`, shown as dropdown per repo row. |
| **⚙ Profiles** | Language profiles (e.g. `.NET` → `*.sln,*.slnf,*.slnx`, `Rust` → `Cargo.toml`) + agents + terminal preference; per-repo override in the card's `⋯` menu (*Profile*). Stored as `config.json` v17. |
| **[Scripts](#local-powershell-scripts)** | Run trusted local PowerShell scripts with saved defaults, optional confirmation, live output and a manual follow-up. |
| **↕ Sorting** | Repo list sorted by last used (default) or by name — menu next to `Refresh` or `Settings → General → Sorting`. |
| **🎨 Theming** | 5 themes: Light, Dark, Nord, Dracula, Solarized Light. Instant preview. |
| **⏻ Autostart & updates** | Optional start with Windows (`Settings → General`, Registry Run key) and one-click updates from GitHub Releases. Automatic startup checks can be disabled for offline / corporate networks. |
| **🌐 Languages** | App UI in **English** and **German** — switch in the top bar (`Language`) or `Settings → Language`. |
| **🪶 Portable** | Single `.exe` ~15 MB (with icon + SVGs), no installer, config in `%APPDATA%\gitmanager\config\config.json` (atomic write, auto-migration from legacy `repomanager`). |

---

## Build and start an application

![Repository card with Build, Rebuild and Start at the top right and Running beside clean](assets/media/repo-build.png)

Select a solution or solution filter in **Repositories**. The top right of the card shows **Build**, **Rebuild** and **Start**. To select individual .NET projects, add `*.csproj,*.vbproj,*.fsproj` to the file patterns under **Settings → Profiles**.

- **Start** runs an existing executable without building. The button stays greyed out until GitManager finds an executable for this selection. GitManager checks project output paths in the background and verifies the file again before launch. If shared build files or MSBuild variables determine the output path, run **Build** once so that GitManager can take the path from MSBuild.
- **Build** builds the selection and starts the program on success. Only the selected project or projects listed in the selected solution or filter can launch. Tools built solely as dependencies are excluded. **Rebuild** cleans the outputs first, then builds and starts the program. Test projects are never offered as programs. A library builds without starting anything.
- If several programs are available, GitManager asks which one to run and remembers the choice for this solution in this worktree. **Shift-click Start** to choose again. While one program is running, **Start** offers the remaining ones.
- The blue **Running** badge appears beside the Git status while the application is open. Hover for the executable path. On Windows, GitManager also checks for apps started elsewhere by matching known build outputs. Before the first build, it checks the output paths and target frameworks declared by the selected projects.
- A failed build never launches an older executable. The error dialog lets you copy the diagnostics.

GitManager uses MSBuild from Visual Studio when available, then looks for `msbuild` or `dotnet msbuild`. Install the project's SDK and targeting packs. Only build repositories you trust. Builds can run project-defined commands.

## Local PowerShell scripts

Open **Scripts → Add script**. The tab works even with no repositories configured. Choose a trusted local `.ps1` file and give the card a name. The list starts empty. GitManager never scans repositories for scripts.

![Four script cards showing a simulated restore at 45 percent, its inputs, warning and output](assets/media/scripts.png)

To try it without changing any data, save this example locally as `Preview.ps1`. Add a **List** parameter with the PowerShell name `Format`, enter `CSV` and `PDF` on separate lines, then choose `CSV` as the default. Select `PDF` on the card and click **Start**.

```powershell
param([string]$Format)
Write-Output "Previewing $Format"
Write-Output "PROGRESS 45"
Start-Sleep -Seconds 2
Write-Output "Preview complete"
exit 0
```

- Each parameter has a label, a PowerShell name without the leading dash and a required default. Use **Text**, **List** or **Fixed value**. Names must be unique and use ASCII letters, digits or underscores, starting with a letter or underscore. Values must be nonempty, single-line strings without a leading dash. Each run resets only that card to its defaults.
- For two restore presets, point two cards at the same local script. Give each a fixed backup, a fixed server and a list of allowed targets. Enable **Confirm before each run** and describe the risk of overwriting data. The local script must validate the target, handle failures and restore database access as appropriate. A failed run does not imply rollback.
- Create a separate access card with an editable database field and a user field. On each restore card choose this follow-up and map the database parameter. After success, **Continue to** copies the actual target after checking it against the destination. Review the user and start the second script yourself. Saving changes to either card invalidates the previous handoff.
- One script runs at a time per GitManager instance. While it runs, card definitions are locked. Switch tabs or minimize to the tray and use the status bar to return. Click the card status for the time, values and recent output. **Quit after run** waits for success. A failure keeps the app open and cancels any waiting update.

GitManager uses `pwsh` on `PATH`, falling back to Windows PowerShell on Windows. The working directory is the script folder. The runner uses `-NoProfile -NonInteractive -File`, passes named values as separate arguments and respects the current execution policy. Use UTF-8 output. An exact stdout line such as `PROGRESS 45` updates the bar. Exit with code 0 on success and a nonzero code on failure. Wait for any child processes your task requires before exiting.

**Keep credentials out of parameters and output.** Card definitions and defaults are stored in plain text in the local GitManager configuration. Command-line values may be visible to other tools. GitManager keeps run inputs and the last output excerpt in memory only. Removing a card leaves the script file untouched.

Back up `config.json` before switching to an older build. Versions without script support can drop the cards when they save the configuration.

## AI sessions and work week

Install the Claude Code or Codex CLI and check its command under **Settings → AI Agents**. Select one or both agents in the top bar to show **New Claude session** and **New Codex session** in the repository view.

GitManager adds missing template files when you create a worktree or start a new session in a folder. Existing files are preserved. Resuming a session leaves those files untouched.

![AI Sessions with a Claude Code conversation preview and Codex history](assets/media/ai-sessions.png)

In **AI Sessions**, search by repository, path, branch, title or last prompt. Filter by provider, star a favorite or turn on **Full paths** to distinguish clones. Select a title to read the conversation preview.

- **History** includes sessions associated with a scanned repository or worktree. **Refresh** rescans `~/.claude/projects` and `~/.codex/sessions`. GitManager respects `CLAUDE_CONFIG_DIR` and `CODEX_HOME`.
- **Open** includes running sessions, even outside a repository. On Windows, select a card to bring its terminal forward or use the arrow to preview it. On other platforms, selecting the card opens the preview.
- **Codex status** is available on Windows and Linux while the session file is locked. GitManager reads task events and questions from the local rollout. A pending command or patch approval may still appear as *working* because the rollout omits that request. On Windows, terminal focus requires one matching Codex process with a verified PID and start time.

### Work week

1. Choose a week and select a day. Enable **Sat / Sun** to include the weekend.
2. Expand a ticket to see sessions from different repositories and providers. Select a row to find related activity on other days.
3. Choose **Resume** on an individual session, including inside an expanded group. Claude Code uses its launch directory. Codex uses its most recent working directory and falls back to the launch directory. For a running session on Windows, **Show terminal** brings the existing window forward.

![Work week showing three sessions for SHOP-128 with individual Resume buttons](assets/media/work-week.png)

**How the total works.** Each session spans its first to last recorded activity that day in local time, including breaks. For `SHOP-128`, the first two sessions overlap from 09:45 to 10:30. Together they cover 09:00–11:00. The third adds 11:30–12:15, giving **2 h 45 min** for the ticket. The half-hour gap is excluded.

**Ticket matching.** Preview your pattern in **Settings → Work week**. The default `\b[A-Z][A-Z0-9]+-\d+\b` checks the session title first, then the branches recorded that day, most recent first. For example, `feature-AB-1239-v2` matches `AB-1239` even after switching back to `main`. On the last active day, GitManager also checks the session branch. If neither the title nor a branch matches, it checks that day’s repository or worktree name. This also works when the recorded branch is `HEAD`. GitManager skips look-alikes such as `UTF-8`, `SHA-256`, `ISO-8601` and `GPT-4`. Unmatched sessions keep their own titles. Clear the pattern to disable grouping.

---

## 🔀 Merge Requests

The `Merge Requests` view shows the open merge requests of the GitLab projects behind your scanned repos. All GitLab access goes through the **GitLab CLI `glab`**; GitManager has no own GitLab login.

### Requirements

- **glab ≥ 1.111** in `PATH`, or set the full path in `Settings → Merge Requests → glab program`. Install with `winget install GLab.GLab`; older versions show *glab … is too old* (`winget upgrade GLab.GLab`). After installing, restart GitManager (or set the full path to `glab.exe` and use `Check again`).
- glab signed in to your GitLab host — either `glab auth login` in a terminal or `Settings → Merge Requests → Add token …`.
- **Token scope:** `read_api` is enough for GitManager. glab's own write commands (`glab mr approve/merge/note/create`) need **`api` + `write_repository`** (glab's recommendation); with `read_api` only, the settings show *glab: read-only*. A token with only `read_user` shows *Missing rights*. An OAuth login via glab (`glab auth login --web`) always has full rights.

### Token handling

- **The token is stored in glab, never by GitManager** — not in `config.json`, logs or command lines. `Add token …` verifies the token first (passed to glab via the child-process environment), shows a preview (user, scopes, expiry, accessible repos) and then saves it with `glab auth login --stdin`. glab keeps it in the Windows Credential Manager (or in its config file).
- The token **replaces glab's sign-in for that host — also for glab in the terminal**. Replacing a sign-in that has `api` with a `read_api`-only token shows a warning (*glab loses write access*) and needs `Save anyway`.
- If `GITLAB_TOKEN` (or `GITLAB_ACCESS_TOKEN` / `OAUTH_TOKEN`) is set, it overrides stored tokens for all hosts; the settings show a banner.
- GitLab over plain `http://` works, but token checks and saving show a warning (*the token is sent unencrypted*).
- There is no sign-out in GitManager; use `glab auth logout` in a terminal.

### Which hosts are contacted

- Only GitLab hosts: hosts glab is signed in to, plus hosts added via `Add as GitLab host`. Detection is local (reads glab's config, no network). Remotes on github.com, Bitbucket etc. never get a request.
- An SSH host that differs from the web host is matched via glab's `ssh_host` or the `belongs to …` mapping in the settings.

### What is shown

- **My merge requests:** sorted by most approvals; `ready to merge` when GitLab reports the MR as mergeable. The approval bar fills up to the project's approval rule and turns green when it is reached; for projects without a rule, `Settings → Merge Requests → Number of approvals for a full bar` sets the goal (default 2, 0 = off).
- **From others:** review requests (`Reviewer`) and mentions (`Mentioned`); `All open` adds open MRs of your local projects you are not involved in. `Approved by you` also shows when you approved without being a reviewer; those MRs are listed below the ones you have not approved yet.
- **Search:** each column has a search field (magnifier, `X` or `Esc` clears). It filters live over title, `!iid`, branches, project and author (all words must match, case-insensitive) and also covers *All open*.
- **Merged:** `Open | Merged` switches *My merge requests* to your MRs merged in the last 7, 30 or 90 days (`merged … by …`, pipeline, approvals; `Load more` pages further).
- If GitLab hides your to-dos from the token (fine-grained token without *Todo: Read*), mentions are missing — *From others* shows a banner with a link to the settings.
- `Settings → Merge Requests → Repositories for merge requests` selects the projects (new projects are included automatically). The selection applies to all groups and the badge. `Also show MRs from projects without a local clone` is on by default.
- Clicking the title or `Open in browser` opens the MR; clicking the pipeline status opens the pipeline. `Refresh` reloads the MRs; automatic refresh every 3 min (0 = off).

### Where a branch is checked out

The checkout button opens a menu — GitManager never switches a clone silently:

- **New worktree (recommended):** for MRs from others in the review folder (`{review_root}\{repo}-mr-{iid}`), for your own MRs (or without a review folder) next to the base clone (`{parent}\{repo}-mr-{iid}`; base clone = the most recently used clone of the project). The base clone stays unchanged. `…` picks another folder.
- **New clone …:** choose a folder, clone, check out the branch.
- **Switch an existing clone:** every local clone with branch and state (*free*, *in use for !{iid}*, *{n} changes* → `Stash & Switch` / `Force Discard` dialog).
- **Existing local branch** (new worktree or switch): a branch that is behind is fast-forwarded; one with its own commits is used as it is; a diverged one is used as it is and a notice is shown. GitManager never resets a branch.
- **Then open:** AI agent (e.g. Claude Code), shell, Explorer, IDE or nothing — the last choice is remembered.
- If the branch is already checked out somewhere, a folder-arrow menu offers *Show in repository list*, the agent, shell, Explorer and IDE instead.
- Put the review folder (`Settings → Merge Requests → Checkout`) inside a search path so new worktrees show up in the repo list; the settings offer `Add as search path`.
- Fork MRs and MRs whose source branch was deleted cannot be checked out yet.

### Configuration & downgrade

The settings live in `config.json` under `merge_requests` (config v15):

```json
{
  "merge_requests": {
    "glab_program": "glab",
    "refresh_interval_min": 3,
    "show_uninvolved_default": false,
    "ignore_bot_approvals": true,
    "approval_goal": 2,
    "include_nonlocal": true,
    "excluded_projects": ["gitlab.example.com/group/app"],
    "extra_hosts": [],
    "host_aliases": [{"from": "ssh.gitlab.example.com", "to": "gitlab.example.com"}],
    "review_root": "C:\\Dev\\Reviews",
    "after_checkout_default": "last_used",
    "after_checkout_last": {"agent": "claude"}
  }
}
```

> **Downgrade:** an older GitManager (config below v15) ignores `merge_requests` and drops it on its next save. After updating again, the defaults apply (repo selection, hosts and review folder must be set again). The glab sign-in is not affected — it lives in glab.

---

## 🌐 Language Settings

GitManager ships with **English (default) and German**:

- **Top bar:** `Language` dropdown (English / Deutsch) — changes instantly, persists to `config.json`.
- **Settings:** `Settings → Language` tab — same selector with larger preview.
- **Persistence:** `config.json → "language": "en" | "de"` (`v7`). Missing field defaults to `en` for backward compatibility.
- **Adding translations:** edit `src/i18n.rs` (`tr(lang, key)`) and add a new `Language` variant — the settings UI picks it up automatically.

> The legacy config path `%APPDATA%\repomanager\config\config.json` is automatically imported on first launch if `%APPDATA%\gitmanager\...` does not exist.

---

## ⚙ Configuration

Config lives at `%APPDATA%\gitmanager\config\config.json` (resolved via `directories::ProjectDirs::from("com","gitmanager","gitmanager")`):

```json
{
  "config_version": 17,
  "scripts": [],
  "roots": ["C:\\Dev"],
  "max_depth": 2,
  "active_profile_id": "dotnet",
  "language": "en",
  "profiles": [
    {
      "id": "dotnet",
      "display_name": ".NET",
      "file_extension": ".sln",
      "file_pattern": "*.sln,*.slnf,*.slnx",
      "max_scan_depth": 3,
      "default_ide_id": "vs2022",
      "ides": [
        {"id":"vs2022","display_name":"Visual Studio","program":"devenv","args":["{file}"]},
        {"id":"vscode","display_name":"VS Code","program":"code","args":["{file}"]},
        {"id":"rider","display_name":"Rider","program":"rider","args":["{file}"]}
      ]
    }
  ],
  "agents": [
    {"id":"claude","display_name":"Claude Code","program":"claude","args":[],"launch_mode":"terminal"},
    {"id":"codex","display_name":"Codex (OpenAI)","program":"codex","args":[],"launch_mode":"terminal"}
  ],
  "active_agent_ids": ["claude", "codex"],
  "work_week_ticket_regex": "\\b[A-Z][A-Z0-9]+-\\d+\\b",
  "theme": "light",
  "terminal": {"preference":"auto","fallback":"cmd"},
  "auto_fetch_interval_min": 10,
  "main_sort_mode": "last_used",
  "minimize_to_tray": true,
  "autostart": false,
  "check_for_updates": true,
  "repo_state": {
    "C:\\Dev\\MyApp": {"selected_solution":"C:\\Dev\\MyApp\\MyApp.sln","profile_override":null}
  }
}
```

- `file_extension` is normalized (`.slN` → `.sln`), `file_pattern` supports `*.sln` or exact names like `Cargo.toml` and comma-separated lists (`pom.xml,build.gradle`).
- `program` + `args` support placeholders `{file}`, `{dir}`, `{repo}`. `use_shell=false` by default for safety; `allow_unsafe` enables `&|;`.
- `terminal.preference`: `Auto` → `wt` → `powershell` → `cmd` (probed via `where`/`which`).
- `merge_requests`: settings of the Merge Requests view — see [Configuration & downgrade](#configuration--downgrade).
- `scripts` holds the [local PowerShell cards](#local-powershell-scripts), including their parameter defaults.

---

## 🛠 Development

```bash
# Build container
docker compose build

# Interactive shell
docker compose run --rm dev bash

# Tests / fmt / lint (inside container)
docker compose run --rm dev cargo test
docker compose run --rm dev cargo fmt
docker compose run --rm dev cargo clippy

# Without Docker (local Rust)
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
cargo test
```

**Project layout:**
```
src/
  main.rs       # eframe bootstrap + load_icon (256)
  app.rs        # MyApp, image loaders, scan thread, branch dialog, top/status bars, language switch
  i18n.rs       # Language enum (En/De) + TEXTS table + tr() translations
  config.rs     # AppConfig v17 (roots, profiles, agents, terminal, theme, language, repo_state, merge_requests, scripts) + migration
  scripts.rs / scripts/runner.rs  # Local script definitions, session values and PowerShell process
  git/          # mod.rs (RepoInfo, branches), fetch.rs, checkout.rs (safe/force/stash), worktree.rs,
                #   cleanup.rs, launch.rs (IDE/agent/shell/explorer), ide_discovery.rs
  scanner.rs    # WalkDir + rayon, scan_repos + scan_solutions_for_repo (depth 3, cap 20)
  gitlab/       # Merge Requests without UI: remotes/hosts, glab runner, GraphQL, model, service, checkout menu
  claude_sessions.rs / codex_sessions.rs  # Session discovery and repository matching
  claude_live.rs / codex_live.rs          # Running sessions and terminal focus
  claude_preview.rs  # Conversation previews
  work_week.rs  # Daily activity, ticket matching and session log cache
  cleanup.rs    # Clean-up candidates (merged MR, upstream gone) without UI
  app/          # MyApp parts: Merge Requests view wiring, checkout, settings workers; pull.rs (fast-forward),
                #   remove_worktree.rs, cleanup.rs (dialog + workers), repo_badges.rs (MR chip per folder)
  tray.rs / tray_service.rs  # Windows tray icon, menu and popup service
  autostart.rs  # Windows autostart (Registry Run key)
  updater.rs    # GitHub release checks, asset selection and integrity checks
  updater/install.rs # Windows update helper, replacement and rollback
  ui/
    claude_sessions.rs / work_week.rs  # Session list, previews and weekly journal
    merge_requests.rs  # Merge Requests view (two columns, chips, checkout menu)
    settings/     # One file per settings tab (general, profiles, agents, icons, tray_icons, merge_requests)
    repo_list.rs  # Repo card: ☆ + name + branch combo (search+refresh) + solution combo, last commit, Explorer/shell/IDE/agent icons, ⋯ menu
    repo_card_chips.rs  # Status chips (state, ↑/↓, MR, Claude and Codex), favorite star, ⋯ menu
    settings.rs   # Tabbed settings window + state; tabs Terminal, Appearance, Language
    icons.rs      # All embedded SVG icon constants
    widgets.rs    # Small shared widgets
    tray_popup.rs # Tray popup (repo cards, branch filter, footer buttons)
    theme.rs      # Light/Dark/Nord/Dracula/Solarized themes
assets/
  icon.ico/icon.png (6 sizes, winres)
  media/ (README screenshots & videos)
  icons/*.svg (Simple Icons CC0 + Phosphor MIT)
scripts/
  build.sh / build.ps1 (Docker → gitmanager.exe)
  demo/ (sample repositories, AI session logs, fake glab and recording scripts)
```

### Screenshots & videos

Run the script from the repository root with Bash, Docker and Docker Compose. The build downloads its dependencies as needed. Each recording runs in a separate container with networking disabled, a fresh `/home/demo` and its own virtual display. Only the Linux binary, the selected demo scripts and their example configuration are mounted as inputs.

```bash
./scripts/demo/run.sh                 # Repository, merge request, session and work week media
./scripts/demo/run.sh build            # Only the Build / Start card
./scripts/demo/run.sh shots week      # Screenshots and the AI Sessions / Work week tour
./scripts/demo/run.sh repos mrs       # Branch and merge request tours
```

Set `DEMO_OUT` to a separate directory to preview a recording before replacing the README assets. The demo creates Git repositories with local mirrors, writes fictional Claude Code and Codex history and uses `fake-glab.py` for GitLab responses. It needs no credentials, account or installed AI agent. `record.sh` drives the UI with xdotool on Xvfb and captures it with ImageMagick and FFmpeg.

The separate Scripts screenshot uses PowerShell with fictional inputs and simulated progress. It does not require a database.

---

## 📦 Releases & Cross-compile Details

- **GNU (`x86_64-pc-windows-gnu`):** `mingw-w64` + `windres` symlink, simple, works everywhere. `strip=true` + `whole-archive` for `.rsrc`.
- **MSVC (`x86_64-pc-windows-msvc`):** `cargo-xwin` (fetches Windows SDK), smaller, preferred for Store/AV.
- **Release profile:** `opt-level="z"`, `lto=true`, `strip=true`, `panic="unwind"` → ~15 MB (GNU, with icon+SVGs).

CI builds the GNU artifact on every push (see `.github/workflows/ci.yml`).

---

## 🎨 Icons & Licenses

This project bundles icons under `assets/icons/`:

- **Phosphor Icons** (`folder.svg`; repo card: `star.svg`, `star-fill.svg`, `dots-three.svg`, `arrow-up.svg`, `arrow-down.svg`; Merge Requests: `mr/*.svg`, e.g. `check-circle`, `x-circle`, `circle-notch`, `chat-circle-dots`, `git-pull-request`, `arrow-square-out`, `terminal-window`, `lock-simple` — full list in `THIRD_PARTY_LICENSES.md`; `mr/folder-arrow.svg` is Phosphor `folder` with an added arrow) — **MIT** — https://github.com/phosphor-icons/core/blob/main/LICENSE
- **Simple Icons** (`vscode.svg`, `visualstudio.svg`, `rider.svg`, `claude.svg`, `codex.svg`, `gemini.svg`, `copilot.svg`, `cursor.svg`, `aider.svg`) — **CC0 1.0 Universal** — https://github.com/simple-icons/simple-icons/blob/develop/LICENSE.md  
  The *collection* is CC0, but **individual brand icons are trademarks** of their owners:
  - Visual Studio Code / Visual Studio — Microsoft
  - Rider — JetBrains s.r.o.
  - Claude — Anthropic, Codex — OpenAI, Gemini — Google, Copilot — GitHub/Microsoft, Cursor — Cursor Inc., Aider — Paul Gauthier
- Use is **nominative fair use**: icons identify the target app when opening (`Open in VS Code`), not endorsement. When redistributing, keep `assets/icons/LICENSE.txt` and respect trademark guidelines:
  - VS Code: https://code.visualstudio.com/brand
  - Visual Studio: https://visualstudio.microsoft.com/license-terms/
  - JetBrains: https://www.jetbrains.com/company/brand/
  - Anthropic: https://www.anthropic.com/brand

Alternative: replace Simple Icons with generic Phosphor icons (`code`, `cube`, `sparkle`) — MIT + trademark-free, unified style. Current choice favors **official brand icons for recognizability**.

See the [third-party notices](THIRD_PARTY_LICENSES.md) for dependency versions, licenses and bundled components.

---

## ❓ FAQ

**Q: Branch dropdown shows only the current branch?**  
A: It lists local + remote (`origin/*`) via `list_branches`. Use `↻` next to the branch dropdown for `git fetch --all` to pull new remote branches. Type in the dropdown to filter.

**Q: Branch switch fails?**  
A: If dirty → dialog (Stash & Switch / Force Discard / Cancel). If merge/rebase in progress → error only. Check `git status`, commit or stash manually.

**Q: VS / Rider button does nothing?**  
A: Program must be in `PATH`. For VS, `vswhere` at `C:\Program Files (x86)\...\vswhere.exe` is used; for Rider `rider`/`rider64.exe` or Toolbox shim. In Settings → Languages/Profile → IDE, set `program` to full path (e.g. `C:\...\devenv.exe`) if not found. Test with `where devenv`.

**Why won’t a session start or resume?**

Check `where claude` or `where codex` in Command Prompt and the matching profile under **Settings → AI Agents**. Check **Settings → Terminal** and confirm the working directory still exists.

**Q: Explorer doesn't open?**  
A: Uses `explorer <path>` (Windows) or `xdg-open` (Linux). Path must exist.

**Q: Scan finds no `.sln`?**  
A: Check profile (extension `.sln`, depth 3). `.sln` is often in subfolders — increase depth or keep `file_pattern` `*.sln`. Cap is 20, use search to filter.

**Q: Where is the `.exe`?**  
A: After Docker build at `./gitmanager.exe` (~15 MB, incl. `.rsrc` for the icon) and `target/x86_64-pc-windows-gnu/release/gitmanager.exe`. CI also publishes it as an artifact.

**Q: App language stuck in German / English?**  
A: Change via top bar `Language` dropdown or `Settings → Language`. The value is stored in `config.json` (`"language": "en"`). Delete the config file to reset to English.

**Q: Config from `repomanager` not showing?**  
A: On first launch GitManager imports the legacy config from `%APPDATA%\repomanager\config\config.json` if its own config does not exist yet, then saves to the new path.

**Q: Fetch fails with *remote rejected authentication* (SSH)?**  
A: GitManager offers the ssh-agent / Pageant once, then each key in `%USERPROFILE%\.ssh` (`id_ed25519`, `id_rsa`, `id_ecdsa`, `id_dsa`, without passphrase), then falls back to the system `git`. A key with a passphrase needs a running agent (`Get-Service ssh-agent`, `ssh-add`). Host aliases from `~/.ssh/config` are only used by the system `git` fallback.

**Q: Merge Requests view says *No GitLab host detected*?**  
A: glab is not signed in to any of your remote hosts. Use `Add token` on the card (or `glab auth login --hostname <host>` in a terminal); the view reloads without a restart. For a GitLab host glab doesn't know yet, use `Add as GitLab host` in `Settings → Merge Requests`.

**Q: Config dropdown shows error / missing value?**  
A: The selector reads `<add key="Database" value="...">` from `App.config` (or your configured `file_path`/`key`). Check `Settings → Languages/Profiles → Config dropdowns` – `file_path` must point to a well-formed XML file relative to the repository root. Check that the key exists. The dropdown tooltip shows `file:key = value` or the error (e.g. `Key 'Database' not found`). Switching the value rewrites the file atomically and rescans.

---

## 🤝 Contributing

PRs welcome! Please:

1. `cargo fmt` + `cargo clippy` + `cargo test` (or `docker compose run --rm dev cargo test`)
2. Keep portable, no admin required, <15 MB `.exe`.
3. For icon/brand changes, keep trademark notices intact.

---

## 📄 License

**MIT** — see `LICENSE`.  
Icon licenses: Phosphor MIT, Simple Icons CC0 1.0 + trademark notes (see `assets/icons/LICENSE.txt` and the `Icons & Licenses` section above).  
Third-party crate licenses: see `THIRD_PARTY_LICENSES.md`.

---

## 🙏 Acknowledgements

- [egui](https://github.com/emilk/egui) / [eframe](https://github.com/emilk/egui/tree/master/crates/eframe) for the immediate-mode GUI
- [libgit2](https://libgit2.org/) via [git2](https://crates.io/crates/git2) for Git operations
- [Phosphor Icons](https://phosphoricons.com/) and [Simple Icons](https://simpleicons.org/) for the icon sets
- `walkdir` + `rayon` for fast parallel scanning
