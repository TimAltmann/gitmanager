# Third-Party Licenses & Notices

GitManager is licensed under the **MIT License** (see `LICENSE`). The table lists direct dependencies for Linux and Windows, including build and test dependencies. Versions come from `Cargo.lock` and license identifiers from each crate’s manifest.

> To generate a full up-to-date list locally, run:
> ```bash
> cargo install cargo-license
> cargo license --direct-deps-only --json > licenses.json
> # or
> cargo deny check licenses
> ```

## Direct Rust Crates (Cargo)

| Crate | Locked version | License | Notes |
|-------|----------------------|---------|-------|
| `eframe` | 0.38.1 | MIT OR Apache-2.0 | egui framework with the glow backend |
| `egui` | 0.38.1 | MIT OR Apache-2.0 | Immediate-mode GUI |
| `egui_extras` | 0.38.1 | MIT OR Apache-2.0 | SVG, file and image loaders |
| `ring` | 0.17.14 | Apache-2.0 AND ISC | SHA-256 verification for updates |
| `git2` | 0.22.0 | MIT OR Apache-2.0 | Safe bindings to libgit2 |
| `serde` | 1.0.230 | MIT OR Apache-2.0 | Serialization |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | JSON |
| `chrono` | 0.4.46 | MIT OR Apache-2.0 | Local dates and ISO weeks |
| `regex` | 1.13.2 | MIT OR Apache-2.0 | Ticket matching |
| `zstd` | 0.14.5 | BSD-3-Clause | Compressed Codex rollouts |
| `libc` | 0.2.192 | MIT OR Apache-2.0 | Linux device numbers for lock inspection |
| `directories` | 6.0.0 | MIT OR Apache-2.0 | Platform configuration directories |
| `rfd` | 0.18.0 | MIT | Native file dialogs |
| `walkdir` | 3.1.1 | Unlicense OR MIT | Directory walking |
| `rayon` | 1.12.0 | MIT OR Apache-2.0 | Parallel iterators |
| `anyhow` | 1.0.105 | MIT OR Apache-2.0 | Error handling |
| `roxmltree` | 0.21.3 | MIT OR Apache-2.0 | XML configuration parsing |
| `image` | 0.25.10 | MIT OR Apache-2.0 | ICO, PNG and JPEG decoding |
| `resvg` | 0.51.0 | Apache-2.0 OR MIT | SVG rendering for notification artwork |
| `ureq` | 3.6.0 | MIT OR Apache-2.0 | HTTP client for update checks |
| `semver` | 1.0.28 | MIT OR Apache-2.0 | Release version comparison |
| `tray-icon` | 0.28.0 | MIT OR Apache-2.0 | Windows notification area icon |
| `winreg` | 0.56.0 | MIT | Windows registry access |
| `windows` | 0.101.0 | MIT OR Apache-2.0 | Windows toast notifications |
| `windows-sys` | 0.101.0 | MIT OR Apache-2.0 | Win32 API bindings |
| `raw-window-handle` | 0.6.2 | MIT OR Apache-2.0 OR Zlib | Native window handles for DPI scaling |
| `winres` (build) | 0.1.12 | MIT | Windows resource embedding (icon and manifest) |
| `tempfile` | 3.27.0 | MIT OR Apache-2.0 | Atomic configuration saves, icon imports and tests |

### Selected transitive dependencies

- `libgit2-sys` (MIT OR Apache-2.0) bundles libgit2 (GPL-2.0 with a [linking exception](https://github.com/libgit2/libgit2/blob/main/COPYING)).
- `libz-sys` (MIT OR Apache-2.0) provides bindings to zlib (Zlib).
- `openssl-sys` (MIT) provides bindings to OpenSSL (Apache-2.0) with the `vendored-openssl` feature enabled.
- `epaint_default_fonts` supplies egui’s built-in fonts, including Hack, Noto Emoji and Ubuntu Light. Its manifest lists `(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0`.

For a complete transitive closure, see `Cargo.lock` and run `cargo tree`.

## Zstandard notices

### Rust bindings (`zstd`, `zstd-safe`, `zstd-sys`)

```text
BSD 3-Clause License

Copyright (c) 2026, Alexandre Bury

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### Zstandard and generated bindings

```text
BSD License

For Zstandard software

Copyright (c) Meta Platforms, Inc. and affiliates. All rights reserved.

Redistribution and use in source and binary forms, with or without modification,
are permitted provided that the following conditions are met:

 * Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

 * Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

 * Neither the name Facebook, nor Meta, nor the names of its contributors may
   be used to endorse or promote products derived from this software without
   specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR
ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON
ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## Icon Assets (`assets/icons/`)

| Asset | Source | License | Trademark |
|-------|--------|---------|-----------|
| `folder.svg` | [Phosphor Icons](https://github.com/phosphor-icons/core) | **MIT** | — |
| `mr/*.svg` (Merge Requests): `arrow-square-out`, `arrow-u-up-left`, `chat-circle`, `chat-circle-check`, `chat-circle-dots`, `check`, `check-circle`, `circle-notch`, `clock`, `code`, `copy`, `dots-three`, `download-simple`, `folder`, `folder-plus`, `git-branch`, `git-pull-request`, `lock-simple`, `minus-circle`, `play-circle`, `prohibit`, `skip-forward-circle`, `sort-descending`, `sparkle`, `terminal-window`, `user`, `warning-circle`, `x-circle` | [Phosphor Icons](https://github.com/phosphor-icons/core) (Regular) | **MIT** | — |
| `star.svg`, `dots-three.svg`, `arrow-up.svg`, `arrow-down.svg` (Regular), `star-fill.svg` (Fill) — Repo-Karte | [Phosphor Icons](https://github.com/phosphor-icons/core) | **MIT** | — |
| `mr/folder-arrow.svg` | Phosphor `folder` (Regular) with an added arrow | **MIT** | — |
| `vscode.svg`, `visualstudio.svg`, `rider.svg`, `claude.svg`, `codex.svg`, `gemini.svg`, `copilot.svg`, `cursor.svg`, `aider.svg` | [Simple Icons](https://github.com/simple-icons/simple-icons) | **CC0 1.0 Universal** (collection) | Individual icons are trademarks: VS Code / Visual Studio (Microsoft), Rider (JetBrains), Claude (Anthropic), Codex (OpenAI), Gemini (Google), Copilot (GitHub/Microsoft), Cursor (Cursor Inc.), Aider (Paul Gauthier). Use under **nominative fair use** — see `assets/icons/LICENSE.txt`. |

Trademark guidelines:
- VS Code: https://code.visualstudio.com/brand
- Visual Studio: https://visualstudio.microsoft.com/license-terms/
- JetBrains: https://www.jetbrains.com/company/brand/
- Anthropic: https://www.anthropic.com/brand

## External Programs (not bundled)

- **GitLab CLI `glab`** (MIT, https://gitlab.com/gitlab-org/cli) — used by the Merge Requests view as a separate process. It is installed by the user (`winget install GLab.GLab`) and not redistributed with the `.exe`.

## Windows SDK / Toolchain (CI only)

- `mingw-w64`, `clang`, `lld`, `cargo-xwin` are used only at build time in Docker/CI. They are not redistributed with the `.exe`. The resulting binary statically links `libgit2` + `libssl` via vendored features and contains the embedded Windows manifest + icon (produced by `winres`).

## Distribution notices

If you distribute a fork, please retain:
- `LICENSE` (MIT)
- `assets/icons/LICENSE.txt`
- This file (`THIRD_PARTY_LICENSES.md`) or an equivalent notice
- And respect the trademark guidelines linked above.
