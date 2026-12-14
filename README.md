<p align="center"><img src="packaging/icon/gleipnir-256.png" width="112" alt="Gleipnir's icon"></p>

<h1 align="center">Gleipnir</h1>

<p align="center"><b>A native IDE that debugs your tests in Rust, Odin and TypeScript.</b><br>
IntelliJ's way of working — Search Everywhere, Ctrl+B, breakpoints in the gutter, a test tree, a
Commit window — in an app written in Rust on <a href="https://gpui.rs">GPUI</a>.</p>

<p align="center">
  <a href="https://github.com/Setekh/gleipnir/releases/latest">Download</a> ·
  <a href="https://setekh.github.io/gleipnir/">Website</a> ·
  <a href="https://setekh.github.io/gleipnir/docs.html">Guide</a> ·
  <a href="https://setekh.github.io/gleipnir/docs.html#shortcuts">Shortcuts</a>
</p>

<p align="center">
  <a href="https://github.com/Setekh/gleipnir/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/Setekh/gleipnir?color=e0b65c&label=release"></a>
  <img alt="Linux and macOS" src="https://img.shields.io/badge/platforms-Linux%20%7C%20macOS-82b6ee">
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-e3a65d">
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-a8cb7f"></a>
</p>

![A Rust test stopped at a breakpoint in the code it calls, with values beside each line, the call stack and the variables](site/images/debug-rust.png)

An IDE written in Rust on [GPUI](https://gpui.rs), for TypeScript, JavaScript, Odin, Rust, Go and
C#, with Markdown, JSON, HTML and CSS, and Unity projects (see [docs/UNITY.md](docs/UNITY.md)).
It runs on Linux (Arch, Omarchy) and macOS on Apple silicon.

## Highlights

### Debug a test, not just a program

Put the caret in a test and press Ctrl+Shift+F9: only that test runs, under lldb-dap for Rust and
Odin, js-debug for TypeScript or delve for Go, and stops at your breakpoints with values beside the
code, the frames and a variables tree. Breakpoints take conditions, hit counts and log messages.

| Odin, through lldb-dap | TypeScript and vitest, through js-debug |
| --- | --- |
| ![An Odin test stopped inside the procedure it calls](site/images/debug-odin.png) | ![A vitest test stopped in the TypeScript it calls](site/images/debug-ts.png) |

### Every test in a tree

cargo, `odin test`, vitest, jest and `go test`, from the caret, a module, a file or the whole
project. Results fill in live, each failure keeps its own output, the gutter marks what passed, and
Rerun Failed runs only what broke.

![Rust tests in a tree, one failed, with its assertion's output](site/images/tests-rust.png)

### Code insight from real language servers

rust-analyzer, ols, the TypeScript server, gopls and csharp-ls, installed the first time they're
needed: completion, documentation, go to declaration and implementations, usages, rename, quick
fixes, reformatting and Problems, on IntelliJ's keys. Double Shift searches files, classes, symbols
and actions at once.

| Completion | Search Everywhere |
| --- | --- |
| ![Completion in Rust](site/images/completion-rust.png) | ![Search Everywhere](site/images/search.png) |

### Git as IntelliJ has it

Changes in the gutter as you type, the Commit window, a log with its branch graph, blame, side by
side diffs, three-way merges and interactive rebase, all on your own `git`.

![The Git log's branch graph](site/images/git-log.png)

### AI: coding agents, wired into the IDE

Ctrl+Esc opens your own Claude Code in the Agents window, signed in by you; Codex is a click away.
Gleipnir holds no API keys and never sees what they send. Claude Code's tabs resume their
conversations when the project opens again, and Ctrl+Alt+K sends the selection to the agent.

Every window is also an **MCP server** for its project, and agents started from it are connected
automatically: they read your open files with their unsaved edits, your selection and Problems,
find definitions and usages through the language server, run tests and programs through
Gleipnir's runner, and edit open files as one undoable step — or **propose an edit** for you to
review change by change:

![An edit proposed by an agent over MCP, shown as a diff to accept or reject change by change](site/images/review.png)

Any MCP client can connect with `gleipnir mcp`. And as you type, grey suggestions come from a small
code model (Qwen2.5-Coder) that Gleipnir runs on your machine with llama.cpp; nothing leaves it.

### And

Multi-cursor editing, split panes, smart indentation, auto-save, themes as TOML files, a terminal, per-project SDKs with managed tool installs, New Project and
Manage Projects, and updates that install themselves. The [guide](https://setekh.github.io/gleipnir/docs.html)
covers it all.

## Everything it does

Gleipnir is a project-based editor with a file tree, tabs, split panes, image and SVG previews,
multi-cursor editing, IntelliJ-style Search Everywhere, per-project SDKs with managed tool installs,
and code intelligence from language servers: completion, documentation, go to declaration and
implementations, usages, problems, rename, quick fixes and reformatting. Programs run and debug from
the IDE in TypeScript, JavaScript, Odin, Rust and Go, IntelliJ style: breakpoints in the gutter
(conditions, hit counts, logpoints), stepping, frames, a variables tree with watches, values shown
beside the code, and a console. Git works as in IntelliJ too: changes in the gutter, the Commit
window, a log with its branch graph, blame, merges and interactive rebase. See
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the design and [docs/ROADMAP.md](docs/ROADMAP.md)
for the plan.

## Screenshots

| | |
| --- | --- |
| ![Odin tests, all passed](site/images/tests-odin.png) | ![Vitest tests grouped under their describe](site/images/tests-ts.png) |
| Odin's `@(test)` procedures with `odin test` | vitest in TypeScript, grouped under `describe` |
| ![Documentation on hover in TypeScript](site/images/hover-ts.png) | ![A type error underlined and listed in Problems](site/images/problems-ts.png) |
| Documentation on hover | Problems from the language server |
| ![The Commit window](site/images/commit.png) | ![The welcome screen with recent projects](site/images/welcome.png) |
| The Commit window, with the change in the gutter | The welcome screen: open, rename or remove projects |
| ![Languages and Tools](site/images/languages.png) | ![Settings](site/images/settings.png) |
| Languages & Tools: SDKs found and tools installed | Settings, applied at once |

## Building

Requires [rustup](https://rustup.rs); `rust-toolchain.toml` selects the compiler version. On macOS you
also need Xcode. On Arch or Omarchy, `sudo script/linux-deps` installs the system packages. C#
needs the .NET SDK.

    cargo run -p gleipnir -- path/to/project   # a folder, or a file in one; the first build takes minutes
    cargo test --workspace

## Installing

Releases on GitHub have a disk image for macOS (Apple silicon) and an archive for Arch and Omarchy.

- **macOS**: open `Gleipnir-<version>-macos-arm64.dmg` and drag Gleipnir into Applications. Until
  releases are signed with a Developer ID, macOS blocks the first launch: open it once from
  System Settings → Privacy & Security → Open Anyway, or run
  `xattr -dr com.apple.quarantine /Applications/Gleipnir.app`. To open projects from a terminal,
  link the program onto your `PATH`:
  `ln -s /Applications/Gleipnir.app/Contents/MacOS/gleipnir /usr/local/bin/gleipnir`.
- **Linux**: unpack `gleipnir-<version>-linux-x86_64.tar.gz` and run `./install.sh`, which puts the
  program, its launcher and icons in `~/.local` (`PREFIX=/usr/local` for everyone;
  `./install.sh --uninstall` takes them out). It's built on Arch, so it needs as new a glibc, and
  it uses the desktop's libxcb, libxkbcommon and Vulkan driver, which Omarchy has.

An installed Gleipnir keeps itself current: it looks for a newer release now and then, downloads
it, checks it against the release's checksum and puts it in place, and the status bar offers
"Restart to update". It never restarts by itself. Gleipnir → Check for Updates looks at once, and
Settings → Appearance turns the automatic check off. One built from source isn't updated.

`script/bundle` builds the installer for the machine it runs on into `target/dist`;
`script/linux-check bundle` builds the Linux one in Docker from any machine.

## Releasing

    script/release 0.2.0           # on a clean main: sets the version, runs script/check, commits, tags v0.2.0
    git push public main v0.2.0    # GitHub builds both installers and publishes the release

Releases are published from the public repository, the `public` remote here, which is where
installed copies look for updates.

The Release workflow can also be run by hand from the Actions tab, which builds the installers
without publishing them. A version with a dash, like `0.2.0-rc.1`, is published as a pre-release.
macOS releases are signed ad hoc unless the repository has these secrets: `MACOS_CERTIFICATE` (a
Developer ID Application certificate exported as .p12, base64-encoded),
`MACOS_CERTIFICATE_PASSWORD` and `APPLE_SIGNING_IDENTITY` (the certificate's name) to sign, and
`APPLE_ID`, `APPLE_TEAM_ID` and `APPLE_APP_PASSWORD` (an app-specific password) to notarize too.
The icon is `packaging/icon/gleipnir.svg`; its PNGs are rendered from it (with `resvg`, for one).

## Testing

    script/check                # formatting, lints and all tests: run before committing
    cargo test --workspace      # unit, property and headless UI tests
    script/e2e                  # drives the real app; needs a display
    PROFILE=release script/e2e perf
    script/e2e code             # real language servers, installed into target/e2e-tools as needed
    script/e2e languages        # likewise for Markdown, JSON, HTML, CSS and C#
    script/e2e debug            # real debuggers, likewise; E2E_TOOLS=<folder> uses another folder
    script/e2e tests            # the test runner, with cargo, go, odin and npm on the PATH
    GLEIPNIR_TOOLS=~/path/to/state/tools cargo test -p gleipnir-dap --test adapters   # headless
    script/linux-check          # builds and tests on Arch in Docker, from any machine

Property tests run 256 cases by default. `PROPTEST_CASES=20000 cargo test -p gleipnir-text --release`
searches much harder, and has found real bugs that the default run missed.

## Layout

- `crates/gleipnir`: the application, and the end-to-end test driver.
- `crates/workspace`: the window: panes, tabs, docks, status bar, saved layouts, the keymap file.
- `crates/project_panel`: the project tree.
- `crates/search`: Search Everywhere, its tabs, and the double-Shift gesture.
- `crates/settings_ui`: Languages & SDKs, for choosing SDKs and installing tools.
- `crates/code_nav`: code intelligence from language servers: the editor's completion and
  documentation, navigation, the Find and Problems panels, rename, intentions and reformatting.
- `crates/debugger_ui`: running and debugging: the Run and Debug panels, the run widget in the
  status bar, breakpoints and values in the editor, the breakpoint and Evaluate popups, and test
  results.
- `crates/dap`: the debug adapter client: stdio and TCP adapters, child connections for js-debug,
  the launch handshake and session state.
- `crates/lsp`: the language server client: framing, requests with cancellation, and the
  capabilities we advertise.
- `crates/packages`: language manifests (in `builtin/`), SDK detection, tool resolution and
  installation, and each language's run and debug adapter.
- `crates/editor`: the editor view: rendering, input, mouse and key bindings.
- `crates/ui`: theme, icons, text input, context menu and list navigation.
- `crates/core`: open buffers, file loading and saving, external change detection, the project
  (its files, symbol index and git status, kept current by watching it), and the language servers:
  starting and restarting them, document sync, diagnostics and requests, and the debugger: run
  targets, builds, launches, debug sessions and the project's breakpoints.
- `crates/git_ui`: the Commit window, the Git log with its branch graph, diffs and merges, blame
  in the gutter, and interactive rebase.
- `crates/suggest`: inline suggestions, from the file and from a local model run by llama.cpp.
- `crates/agent`: Gleipnir's MCP server, which gives coding agents the IDE's tools, and
  `gleipnir mcp`, which connects an agent to it.
- `crates/updater`: updates from GitHub releases: the check, the download and its checksum, and
  replacing the installed app or program.
- `crates/terminal`: the terminal panel on alacritty_terminal, and coding agents' tabs in it.
- `crates/index`: the file tree model, file list, fuzzy matching and search, gitignore rules, git
  status, file watching and file operations.
- `crates/syntax`: languages, background parsing, highlighting, structural selection and symbol
  extraction.
- `crates/text`: rope buffer, undo, selections, and every editing command as a pure function.
- `crates/test_support`: helpers shared by the UI tests.
- `site`: the website and its screenshots, the demo projects they're taken of, and the scenes
  `script/screenshots` plays.
- `packaging`: the app icon; for macOS the `Info.plist` and the disk image window (`dmg.py` for
  dmgbuild, and its background); for Linux the launcher and `install.sh`.

## Configuration

Settings (`Cmd+,`, or the gear in the toolbar) has pages for appearance, the editor, code style,
the keymap, languages and tools, run and debug, and packages, with a search over all of them.
Changes take effect at once and are kept in `~/.config/gleipnir/settings.json`.
Gleipnir also reads `settings.json` again whenever it changes, so it can be edited by hand.

Themes are TOML files in `~/.config/gleipnir/themes`, which has a README with every key and full
examples of the built-in themes. A theme saved there, or changed, shows at once, so an AI agent can
make or tweak one by writing the file and switch to it in `settings.json`:

    name = "Midnight"
    appearance = "dark"     # the built-in theme anything left out comes from

    [colors]
    background = "#0b0e14"
    accent = "#7aa2f7"

    [syntax]
    keyword = "#bb9af7"

Grey suggestions appear after the cursor as you type, with how likely each is; Tab takes one,
Option+Right (Ctrl+Right on Linux) takes its next word, and Cmd+Right (End) its next line. On a
blank line, or after one that opens a block, a suggestion can run to several lines. Where only
closers follow the cursor, like the `)` that typing `(` brings, a suggestion takes their place.
They come
from the file itself, and from a small code model (Qwen2.5-Coder, 531 MB) that Gleipnir runs on
your machine with llama.cpp, downloaded the first time it's needed, shown related pieces of your
other open files too. Nothing is sent anywhere. Settings → Editor turns them off, picks the model,
or sets how sure they must be.

The terminal (Alt+F12) has tabs of shells in the project folder; Cmd+T opens another, Cmd+W
closes one, and Cmd-clicking a `path:line` in the output opens it. Its 16 colors are a theme's
`[terminal]` section. Coding agents have a tool window of their own on the right, Agents, with
tabs like the terminal's: Cmd+Esc opens Claude Code there, and its + menu Codex. Each is your own installed tool, started through your shell as typing its
name would start it, signed in by you; Gleipnir installs none, and handles no credentials.
Cmd+Alt+K types the editor's file and selected lines into the agent's tab, as
`@src/main.rs#L10-20`.

Coding agents such as Claude Code can work in the IDE through MCP. Each window serves tools on a
socket only you can open: the open files and the selection, problems, test results, Git status,
definitions and usages, running tests and programs, and edits made in open files (unsaved, one
undo step) or proposed for you to accept change by change. An agent connects by running
`gleipnir mcp`, with the window's socket in `GLEIPNIR_SOCKET`. Agents are your own installed
programs, signed in by you: Gleipnir never sees their credentials or what they send.

Indentation follows the project where it says: `.editorconfig`, and for the files Prettier formats,
Prettier's config (`.prettierrc` in JSON, JSON5, YAML or TOML, `prettier.config.js` and the like,
or `package.json`'s `prettier`), over the language's own and the Code Style settings.

Key bindings added in Settings, or by hand, are kept in `~/.config/gleipnir/keymap.conf`, one per
line:

    # keys = action, optionally `in` a context
    cmd-k = editor::DuplicateLine
    ctrl-j = editor::MoveDown in Editor

Mistakes are reported in the status bar, and don't stop the rest of the file from loading.

Tool windows dock on the left, the bottom or the right: drag a window's button on the side rail
to another group of buttons (the bottom dock's are the lower ones on the left rail), or onto
another button to go before it. Where they are is kept with each project's layout.

Languages & Tools (`Cmd+;`) shows each language's SDK and tools. Tools Gleipnir installs go into its
state folder, never system-wide, the first time they're needed, unless that's turned off in
Settings. Each project's layout is saved outside
the project, in `~/Library/Application Support/Gleipnir` on macOS
and `~/.local/state/gleipnir` on Linux.

The [guide](https://setekh.github.io/gleipnir/docs.html) explains each of these, with every shortcut.

## Website

The website is the static pages in `site/`: `index.html`, the guide in `docs.html`, and the
screenshots in `site/images`. `script/screenshots` takes the screenshots again from the real app, on
Linux under Hyprland: it makes demo projects in Rust, Odin and TypeScript (`site/demo`) and plays the
scenes in `site/scenes` against them, each window fullscreen on a virtual monitor of its own.
`script/publish-site` publishes the site to GitHub Pages, at https://setekh.github.io/gleipnir/, as
the public repository's `gh-pages` branch, which holds only the site.

## Build notes

- GPUI is pinned to one Zed commit in the root `Cargo.toml`. The crates.io release is far behind
  and GPUI's API changes often, so upgrade it deliberately.
- GPUI's `runtime_shaders` feature is on, so shaders compile at launch and the build doesn't need
  Apple's Metal Toolchain. For precompiled shaders, run
  `xcodebuild -downloadComponent MetalToolchain` and remove that feature.
