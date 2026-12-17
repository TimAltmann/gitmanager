# GitManager

> Lightweight Git repository manager for Windows — written in Rust, ships as a single portable `.exe` (~15 MB, no installer). Keeps the overview over many repos, clones and worktrees, and shows your GitLab merge requests next to them.

![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)
![Rust](https://img.shields.io/badge/rust-1.75%2B-orange.svg)
![Platform: Windows](https://img.shields.io/badge/platform-Windows-blue.svg)
[![Build](https://img.shields.io/github/actions/workflow/status/TimAltmann/gitmanager/ci.yml?branch=main&label=build)](https://github.com/TimAltmann/gitmanager/actions)

**Language / Sprache:** the app supports **English and German** (switch in the top bar or `Settings → Language`, see [Language Settings](#-language-settings)). This README is in English.

## 🎬 Demo

![Repository list](assets/media/repo-list.png)
*Repository list: favorites pinned on top, branch and solution dropdowns, status chips (clean / changed / conflict, ↑ unpushed, ↓ behind with one-click fast-forward, the checked-out merge request with approvals and pipeline), the last commit, and one-click buttons for Explorer, shell, IDE and AI agents.*

**Branches & favorites** — search, switch, the `Stash & Switch` / `Force Discard` dialog when a repo has changes, and pinning a repo as favorite ([MP4](assets/media/demo-repos.mp4)):

![Searching and switching branches](assets/media/demo-repos.gif)

**Merge Requests** — approvals, filter chips, search, checkout menu and merged MRs ([MP4](assets/media/demo-merge-requests.mp4)):

![Merge Requests view](assets/media/demo-merge-requests.gif)

| | |
|---|---|
| ![Card menu](assets/media/repo-card-menu.png)<br>*`⋯` menu of a worktree card: other IDEs, profile, copy path/branch, open in browser, remove worktree* | ![Clean up](assets/media/cleanup.png)<br>*`Clean up …`: worktrees with a merged MR or a deleted remote branch, local branches whose upstream is gone* |
| ![Merge Requests](assets/media/merge-requests.png)<br>*My merge requests and those from others* | ![Checkout menu](assets/media/mr-checkout.png)<br>*Checkout into a worktree, a new clone or an existing clone* |
| ![Merged merge requests](assets/media/mr-merged.png)<br>*Merged MRs of the last 7/30/90 days* | ![Settings → Merge Requests](assets/media/settings-merge-requests.png)<br>*`Settings → Merge Requests`: glab, token, repositories* |

> All screenshots and videos use invented demo data (`gitlab.example.com`, `acme/*` projects, fictional people). They are recorded with the Linux build in Docker (see [Screenshots & videos](#screenshots--videos)), so paths look like `/home/demo/Code/…` — on Windows you see `C:\…` and the Windows title bar. The tray popup is Windows-only and therefore not shown.

---

## 📥 Download & Installation

> **TL;DR — no installation needed. Download, double-click, add a folder in Settings, done.**

### Option 1 — GitHub Releases (recommended)

1. Go to **Releases** → https://github.com/TimAltmann/gitmanager/releases
2. Download `gitmanager.exe` (or `gitmanager-msvc.exe` for MSVC build)
3. Double-click to run — portable, no installer, no admin rights.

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

After building: double-click `gitmanager.exe`. On first launch go to `⚙ Settings` → add a path like `C:\Dev` → Save. The default profile `.NET` (scans `*.sln`) is pre-selected.

### Requirements

- **Runtime:** Windows 10/11 (the `.exe` runs anywhere; built via cross-compile).
- **Build only:** Docker + Docker Compose *or* a local Rust toolchain (`rustup target add x86_64-pc-windows-gnu`).
- **Merge Requests (optional):** GitLab CLI `glab` ≥ 1.111 — see [Merge Requests](#-merge-requests).

---

## ✨ Features

| Area | What it does |
|------|--------------|
| **🔍 Fast scan** | Scans configurable root paths (1–10 depth) for Git repos. `WalkDir + rayon` → ~500 repos in <1s. |
| **🌿 Branch management** | Dropdown with search + `↻` refresh (local + remote `origin/*`). `git fetch --all` via button. Switch only when clean; if dirty: dialog `Stash & Switch` / `Force Discard`; if in merge/rebase: error only. Switching to a remote branch fast-forwards a local branch that is behind and never resets one with own commits. |
| **🔎 Search & worktrees** | Search field above the list (`Ctrl+F`, `Esc` clears) filters by name, branch, path and — for worktrees — the main repository; several words must all match. The list is split into *Repositories* and *Worktrees* (linked worktrees, labelled *worktree of {repo}*), both collapsible. `+ New worktree` (toolbar, or `⋯ → New worktree …` on a repository card) creates a worktree from an existing local or remote branch (`origin/x` → local `x` with upstream) or from a new branch based on any branch; branches already checked out in a worktree are greyed out. The folder is suggested as `{default folder}\{repo}-{branch}` — default folder in `Settings → General → Default folder for new worktrees`, empty = next to the repository — and can be edited or picked with `Browse …`. |
| **🔄 Fetch & behind indicator** | Background fetch of all repos every 10 min (`Settings → General → Auto-fetch interval`, 0 = off); worktrees of the same repository are fetched once. The `↓n` chip on the card shows *n commit(s) behind*. SSH uses the ssh-agent / Pageant or your keys in `%USERPROFILE%\.ssh`, HTTPS the Git credential manager; if that fails, the system `git` takes over. |
| **🔀 Merge Requests** | Second view next to the repo list (switch in the top bar, badge = reviews waiting for you): *My merge requests* (most approvals first, open or merged) and *From others* (chips `Reviewer` / `Mentioned` / `All open`) with approval bar, pipeline (click opens it in the browser), threads and review state, plus a search per column. Data comes from the GitLab CLI `glab`. Check out a MR branch into a new worktree, a new clone or an existing clone, then open an agent, shell, Explorer or IDE. See [Merge Requests](#-merge-requests). |
| **🖥 Tray popup** | Left-click the tray icon: compact popup with your repos (most recently used first, `Settings → Tray Icons → Max repos`), branch dropdown with filter, fetch button and the IDE / agent / shell / Explorer icons. Footer: `Main window` · `Merge Requests` (with badge) · `Quit`. Icon order and visibility in `Settings → Tray Icons`, tray icon for dark or light taskbars, optional `Minimize to tray on close`. |
| **🏷 Repo card & status chips** | Each card shows ☆ favorite, name (*worktree of {repo}* for linked worktrees), branch and solution dropdowns, then status chips: `✓ clean` / `• n changed` (staged, unstaged, untracked — respects `.gitignore`) / `Conflict` / `Merge in progress` (also rebase, cherry-pick, revert), `↑n` unpushed commits, `↓n` behind (click = fast-forward), the merge request checked out in this folder (`!iid · approvals · pipeline`, click jumps to it in the Merge Requests view) and separate tags for open Claude and Codex sessions: `{agent} waiting` (needs your answer), `{agent} working`, `{agent} ready` (turn finished) or `{agent} open` (no status yet, or the turn was aborted); on Windows a click brings the session's terminal to the front. Below: subject, author and age of the last commit. |
| **⬇ Pull (fast-forward only)** | Click the `↓n` chip: fetches the upstream and fast-forwards the branch when the working tree is clean and there are no own commits. Otherwise nothing is changed and a message says why (*local changes – commit or stash first*, *branch has diverged (↑a ↓b)*, *no upstream branch configured*). Never merges, rebases or resets. |
| **🧹 Clean up & remove worktree** | `⋯ → Remove worktree …` on a worktree card: a clean worktree is removed after a confirmation; uncommitted changes or unpushed commits are listed and need `Remove anyway`. `Delete local branch` is only offered when the branch is fully pushed or merged into the default branch; branches whose MR was merged (e.g. squash merges) are recognised by `Clean up …`. `Clean up …` in the toolbar runs `fetch --prune` and lists worktrees whose MR was merged (the local branch tip is part of the merged MR) or whose remote branch was deleted, plus local branches whose upstream is gone — each with reason and checkbox; dirty or unpushed entries and worktrees with an open MR or an open Claude or Codex session are pre-deselected and marked (`Remove worktree …` warns as well); results per entry. |
| **⭐ Favorites** | ☆/★ on repo and worktree cards and on AI session cards. Favorites are pinned to the top of their section (*Repositories*, *Worktrees*, sessions) and keep the chosen sort order among themselves. Stored in `config.json` (`favorite_repos`, `favorite_sessions`). |
| **📄 Project files** | Per-repo solution/project files (e.g. `.sln` for .NET, `Cargo.toml` for Rust) — dropdown with search, depth 3, cap 20, per-repo profile override possible. |
| **🚀 Open in IDE** | One-click open via official brand icons: **Visual Studio** (`devenv` via `vswhere`), **VS Code** (`code`), **Rider** (`rider`). The card shows one IDE (the profile's default, or the one last picked); the others are in the card's `⋯` menu under *Open in*. Fully configurable per language profile (`program` + `args` with `{file}` `{dir}` `{repo}` placeholders). |
| **AI Sessions** | Select Claude Code, Codex or both in the AI agent menu to show **New Claude session** and **New Codex session** in the repository toolbar. Both use the default folder and file templates from Settings and launch with the selected agent’s terminal profile. Search Claude Code and Codex sessions in your repositories and worktrees. Enable **Full paths** in the AI Sessions toolbar to show repository and worktree paths on open and history cards. Repository cards show separate clickable status tags for Claude and Codex. Filter by provider or favorites, click a title to preview messages, or resume in the original folder with the matching agent profile. Claude Code reports live status and supports terminal focus. Codex appears under Open while its writer lock is held, even when the working folder is outside a repository, such as the parent folder of your worktrees. GitManager reads task events for activity and blocking `request_user_input` questions. Codex does not write command or patch approval requests to its rollout, so a Codex session waiting for an approval shows as *working*. Codex live status needs Windows or Linux; elsewhere Codex sessions appear only in history. Click an open session card to bring its terminal forward (Windows; on other platforms the click opens the preview), or the arrow to preview it. For Codex on Windows, GitManager focuses the terminal only when Windows Restart Manager identifies a single Codex process using the locked file and its PID and start time match. History only lists sessions associated with a known repository or worktree. Refresh to rescan `~/.claude/projects` and `~/.codex/sessions` (respects `CLAUDE_CONFIG_DIR` and `CODEX_HOME`). |
| **Work week** | Browse weeks and pick a day to see Claude and Codex sessions for your repositories. Sessions with the same ticket on a given day are grouped across repositories and providers. Expand the ticket to see individual sessions and their durations. Each session spans its first to last recorded activity that day in local time, including breaks. The ticket total counts overlapping time once and excludes gaps between sessions. Select a row to jump to other days for the same ticket or session. **Sat / Sun** includes weekends. Under **Settings → Work week**, preview a ticket regex (default `\b[A-Z][A-Z0-9]+-\d+\b`). The first match in the session name takes priority over the branch; look-alikes of standards and versions such as `UTF-8`, `SHA-256`, `ISO-8601` or `GPT-4` are skipped. Without a match, the journal uses the session name. An empty pattern disables ticket detection. |
| **🤖 AI agents** | Launch any CLI agent in a terminal (`wt` → `powershell` → `cmd` auto-detected, `cmd /K` keeps window open). Presets: Claude, Codex, Gemini, Copilot, Cursor, Aider — add your own. |
| **📂 Explorer** | Icon button (`explorer` / `xdg-open`). |
| **🔧 Config dropdowns** | Per-profile XML `key=value` switching (`App.config` `<add key="Database" value="...">`) – define `file`, `key`, options in `Settings → Languages/Profiles`, shown as dropdown per repo row. |
| **⚙ Profiles** | Language profiles (e.g. `.NET` → `*.sln`, `Rust` → `Cargo.toml`) + agents + terminal preference; per-repo override in the card's `⋯` menu (*Profile*). Stored as `config.json` v15. |
| **↕ Sorting** | Repo list sorted by last used (default) or by name — menu next to `Refresh` or `Settings → General → Sorting`. |
| **🎨 Theming** | 5 themes: Light, Dark, Nord, Dracula, Solarized Light. Instant preview. |
| **⏻ Autostart & updates** | Optional start with Windows (`Settings → General`, Registry Run key) and optional update check against GitHub Releases on startup (can be turned off for offline / corporate networks). |
| **🌐 Languages** | App UI in **English** and **German** — switch in the top bar (`Language`) or `Settings → Language`. |
| **🪶 Portable** | Single `.exe` ~15 MB (with icon + SVGs), no installer, config in `%APPDATA%\gitmanager\config\config.json` (atomic write, auto-migration from legacy `repomanager`). |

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
  "config_version": 15,
  "roots": ["C:\\Dev"],
  "max_depth": 2,
  "active_profile_id": "dotnet",
  "language": "en",
  "profiles": [
    {
      "id": "dotnet",
      "display_name": ".NET",
      "file_extension": ".sln",
      "file_pattern": "*.sln",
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
    {"id":"claude","display_name":"Claude Code","program":"claude","args":[],"launch_mode":"Terminal"}
  ],
  "active_agent_ids": ["claude"],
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
  config.rs     # AppConfig v15 (roots, profiles, agents, terminal, theme, language, repo_state, merge_requests) + migration
  git/          # mod.rs (RepoInfo, branches), fetch.rs, checkout.rs (safe/force/stash), worktree.rs,
                #   cleanup.rs, launch.rs (IDE/agent/shell/explorer), ide_discovery.rs
  scanner.rs    # WalkDir + rayon, scan_repos + scan_solutions_for_repo (depth 3, cap 20)
  gitlab/       # Merge Requests without UI: remotes/hosts, glab runner, GraphQL, model, service, checkout menu
  cleanup.rs    # Clean-up candidates (merged MR, upstream gone) without UI
  app/          # MyApp parts: Merge Requests view wiring, checkout, settings workers; pull.rs (fast-forward),
                #   remove_worktree.rs, cleanup.rs (dialog + workers), repo_badges.rs (MR chip per folder)
  tray.rs / tray_service.rs  # Windows tray icon, menu and popup service
  autostart.rs  # Windows autostart (Registry Run key)
  updater.rs    # Update check against GitHub Releases
  ui/
    merge_requests.rs  # Merge Requests view (two columns, chips, checkout menu)
    settings/     # One file per settings tab (general, profiles, agents, icons, tray_icons, merge_requests)
    repo_list.rs  # Repo card: ☆ + name + branch combo (search+refresh) + solution combo, last commit, Explorer/shell/IDE/agent icons, ⋯ menu
    repo_card_chips.rs  # Status chips (state, ↑/↓, MR, Claude), favorite star, ⋯ menu
    settings.rs   # Tabbed settings window + state; tabs Terminal, Appearance, Language
    icons.rs      # All embedded SVG icon constants
    widgets.rs    # Small shared widgets
    tray_popup.rs # Tray popup (repo cards, branch filter, footer buttons)
    theme.rs      # Light/Dark/Nord/Dracula/Solarized themes
assets/
  icon.ico/icon.png (6 sizes, winres)
  media/ (README screenshots & videos, generated by scripts/demo/run.sh)
  icons/*.svg (Simple Icons CC0 + Phosphor MIT)
scripts/
  build.sh / build.ps1 (Docker → gitmanager.exe)
  demo/ (demo repos, fake glab, recording → assets/media)
```

### Screenshots & videos

`scripts/demo/run.sh` regenerates everything in `assets/media/` (needs Docker, run from the repo root; optional scene names `shots`, `repos`, `mrs`, e.g. `scripts/demo/run.sh "shots repos"`):

- builds the Linux release in the dev container and runs it on a virtual display (Xvfb) in a container **without network**;
- creates invented demo repos (`make-demo-repos.sh`: clones, worktrees, ahead/behind, changes, a merge conflict, deleted remote branches), starts with the demo config `config.json` (dark theme, two favorites) and answers GitManager's `glab` calls with invented merge requests (`fake-glab.py`);
- drives the UI with `xdotool` (`record.sh`, one function per scene) and records with `ffmpeg` — PNG screenshots, MP4 videos and GIF loops for this README.

---

## 📦 Releases & Cross-compile Details

- **GNU (`x86_64-pc-windows-gnu`):** `mingw-w64` + `windres` symlink, simple, works everywhere. `strip=true` + `whole-archive` for `.rsrc`.
- **MSVC (`x86_64-pc-windows-msvc`):** `cargo-xwin` (fetches Windows SDK), smaller, preferred for Store/AV.
- **Release profile:** `opt-level="z"`, `lto=true`, `strip=true`, `panic="abort"` → ~15 MB (GNU, with icon+SVGs).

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

**Dependencies:** all crates.io dependencies use permissive licenses (MIT / Apache-2.0 / ISC / CC0) compatible with this project's MIT license. See `LICENSE` (project) and `THIRD_PARTY_LICENSES.md` (dependency notices). Run `cargo deny` / `cargo license` locally to audit.

---

## ❓ FAQ

**Q: Branch dropdown shows only the current branch?**  
A: It lists local + remote (`origin/*`) via `list_branches`. Use `↻` next to the branch dropdown for `git fetch --all` to pull new remote branches. Type in the dropdown to filter.

**Q: Branch switch fails?**  
A: If dirty → dialog (Stash & Switch / Force Discard / Cancel). If merge/rebase in progress → error only. Check `git status`, commit or stash manually.

**Q: VS / Rider button does nothing?**  
A: Program must be in `PATH`. For VS, `vswhere` at `C:\Program Files (x86)\...\vswhere.exe` is used; for Rider `rider`/`rider64.exe` or Toolbox shim. In Settings → Languages/Profile → IDE, set `program` to full path (e.g. `C:\...\devenv.exe`) if not found. Test with `where devenv`.

**Q: Claude/agent doesn't start?**  
A: `claude` must be in `PATH` (`where claude`). Check Settings → Terminal (Auto/Wt/Cmd/Powershell). `wt` (Windows Terminal) is preferred, fallback `cmd /K`.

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
A: The selector reads `<add key="Database" value="...">` from `App.config` (or your configured `file_path`/`key`). Check `Settings → Languages/Profiles → Config dropdowns` – the file must exist in the repo root and contain the key. The dropdown tooltip shows `file:key = value` or the error (e.g. `Key 'Database' not found`). Switching the value rewrites the file atomically and rescans.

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
