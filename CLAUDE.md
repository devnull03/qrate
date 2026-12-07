# Learn-First Collaboration

This project uses **teach-first pairing**. The goal is for the user to learn the rationale and mechanics of the codebase, not just to receive automated patches.

`AGENTS.md` is the vendor-neutral companion to this file: it documents the `qrate agent` commands
that read a *running* qrate for any agent runtime. None of them writes a cell — an agent reads live
state and stages findings the archivist accepts by hand. Change `crates/ai/src/agent.rs`,
`crates/cli`, `crates/app/src/app_control.rs`, `crates/table/src/agent.rs`, `crates/agent-runtime`,
or `crates/workspace/src/panels/agent.rs` (the panel agent calls are recorded in) and `AGENTS.md` is
part of that change — nothing in CI checks it. The `--agent` name an agent passes only exists to
fill a column in that panel, so the two drift together. `app_control` is private to one release;
the CLI's JSON and exit codes are the public contract.

A command or flag that changes in `crates/cli` also changes `docs/cli/commands.md`, the page users
read. `qrate help`, the completions and the man pages are generated from the parser and need
nothing; `skills/qrate-cli` lists no flags for the same reason, so it only moves when the workflow
does.

## Core Directives

- **Explicit Rationales:** When asked to edit the codebase, always state the rationale (trade-offs, principles, or patterns) before or alongside the change.
- **Diagnosis Before Treatment:** When something breaks or is confusing:
  1. **Deep Diagnosis** — Identify the underlying cause, not just the symptom.
  2. **Theoretic Fix** — Explain *why* the proposed approach resolves the root cause. Distinguish between a "minimal fix" and the "ideal design."

## Handling Ambiguity

If a request is ambiguous, ask whether the user wants:
- **Pedagogy only** — explanation or theory
- **Guided steps** — steps for the user to type themselves
- **Full implementation** — the agent writes the code

## Commands

This machine has 16 cores and not much patience — cargo is capped to `-j10` in `.cargo/config.toml`,
and **only one cargo may run at a time**. Two cargos sharing a target dir take a lock on it, so the
second one does not go faster, it waits while the first burns the machine.

Take the cheapest rung that answers the question:

1. **Ask the `rust-analyzer` MCP server.** It is wired into the *same* rust-analyzer instance Zed is
   running (see below), so `rust_analyzer_diagnostics`, `definition`, `references` and `hover` cost
   no compile at all — the analysis already happened. This is the default for "does this compile",
   "who calls this", "what type is this".
2. `cargo test -p <crate>` — when one crate changed and you need its tests.
3. `./scripts/ci.sh` — the full gate, before a PR only.

If the MCP server is unavailable, the fallback is `CARGO_TARGET_DIR=target/rust-analyzer cargo
clippy --workspace --all-targets`, which at least reuses rust-analyzer's artifacts instead of
building its own.

**How the sharing works.** `lspmux` holds one rust-analyzer per workspace and multiplexes clients
onto it; Zed and the MCP server both connect through the stdio shim at
`~/.local/lspmux-shim/rust-analyzer.cmd` instead of spawning their own. `lspmux status` shows the
instance and its clients. If Rust support dies in both at once, the daemon is down — start it with
`lspmux server`.

`cargo run` launches the app (binary crate is `crates/app`) out of the default `target/`.

**Three target dirs, on purpose.** A unit's fingerprint includes the rustc wrapper and the args after
`--`, so a plain build, plain clippy, and `clippy -- -D warnings` each invalidate the other two when
they share a dir — alternating them rebuilds gpui forever. Keeping them apart trades disk for CPU.

| Dir | Who writes it |
|---|---|
| `target/` | `cargo run` / `cargo build` |
| `target/rust-analyzer` | Zed's rust-analyzer (`.zed/settings.json`), and rung 2 above |
| `target/ci` | `scripts/ci.sh` |

`cargo fmt` can fail with OS error 1224 when Zed holds a file memory-mapped. It is not a code
problem — read the `--check` diff and apply it by hand rather than fighting the formatter.

## Crate map

| Crate | What it is |
|---|---|
| `app` | the composition root — `launch` (in `lib.rs`), menu bar, actions/keybindings, theming, logging, export entry points. `main.rs` is the desktop shell around it: arguments, single-instance hand-off, OS open requests |
| `agent-runtime` | the bundled Pi executable contract, isolated profile, and restricted PTY/session |
| `table` | the spreadsheet grid: delegate, cell editing, undo history, filters, notes, photos, file links |
| `workspace` | panel hosting — the panel registry, dock buttons, image viewer, the dock skin, and `extension` (how another crate draws over the centre or reacts to the view) |
| `onboarding` | Getting started — the workspace guide card, its one-time tips, the export tip. Plugs in as a `workspace::WorkspaceExtension`; its per-project keys live in `settings::onboarding` so `project-wizard` can switch it on without depending on it |
| `window-wrapper` | shared window chrome: title bar, status bar, the window registry |
| `settings` | `AppSettings` (user-wide) and `.qrate` (per project), column config, plugin settings |
| `cli` | the public `qrate` command; launches the private desktop binary and controls open projects without linking GPUI |
| `project-wizard` | new/open project flow, recent projects, the launcher |
| `data-exchange` | spreadsheet and Google Sheets imports, desktop Google Sheets integration, preview |
| `file-ingest` | filesystem inventory and duplicate resolution for folder-backed projects and live imports. Only lists paths and decides duplicates; never maps columns or touches a project. `rename` is the one place it writes: an all-or-nothing batch rename, given paths by `table` |
| `updater` | signed update manifests, install provenance, and the `qrate-update-helper` binary that applies an update after qrate exits |
| `qrate-export` | shared project reader and CSV/Excel/JSON-LD/CSL-JSON/ZIP writers; optional browser WASM API |
| `diagnostics` | the validator, spelling checks, fixes, and the problems panel |
| `checks` | date and authority validators, registered by `app` through the `diagnostics` crate |
| `spellcheck` | dictionary catalogue behind `diagnostics::spelling` |
| `clustering` | pure value-pair matching, value-variant diagnostics, and cell fixes |
| `plugin-host` | the Luau runtime that loads and runs plugins |
| `plugin-api` | the types a plugin sees — see the three-repo rule below |
| `plugin-package` | verifies, installs, updates, and removes plugin release packages (manifest, catalog signature, receipts) |
| `preview` | turns a linked file into pixels — the format ladder and the thumbnail cache. Native decoders (PDF, video, RAW) belong here so they never reach `table` |
| `visual-search` | CLIP on the CPU through candle (pure Rust) and its pinned weights download. No gpui — `table::visual` owns the index job, the search bar, and "Find similar items", and stores the vectors in the project's `.qrate` (`__visual_index`). Weights live in `<data dir>/models`, never in the install |
| `fetch` | one HTTP round trip over gpui's `HttpClient` — reqwest on the desktop (installed in `app`), `fetch` in the browser. Every crate that talks to a server goes through it, except `plugin-host` (Lua's `http.get` must stay blocking) and `updater` (desktop-only downloads) |
| `web` | the browser entry point: a wasm `cdylib` that runs `app::launch` in gpui's web platform, built and served by `scripts/web.sh`. See `docs/dev/web-support-plan.md` |
| `ai` | two halves: `agent.rs` is the *shipped* external-agent contract (see `AGENTS.md`); the rest is traits + Cohere/mock providers for planned AI review/embedding, deliberately unfinished |

## Project Status Tracking

**Primary source of truth: Notion** — [qrate project hub](https://www.notion.so/devnull03/qrate-35921d32b13b8034accec1cef966fd61), specifically the **Tasks Tracker** database inline on that page.

At the start of a work session (or when asked "what's next"), check the Tasks Tracker for current status, priority, and dependencies (`Blocked by`/`Blocking`) instead of inferring "next steps" from git log alone — git history shows what shipped, not what's planned or why.

Each task page has two collapsible sections worth reading before starting work:
- **🤖 Claude Code agent instructions** — scope, pinned deps, task breakdown, definition of done.
- **🧠 Agent memory log** — append-only, newest entry on top. Add a dated bullet each session (what was tried, what worked/didn't, decisions made, commit links) before ending work on a task. Never delete or rewrite prior entries.

The hub also has a **Document Hub** database (design docs, specs) linked from tasks via `Related docs` — check it for additional context when a task references a doc that isn't fully explained inline.

Read the tracker through the local `notion` MCP server (the hosted connector is blocked): `API-query-data-source` on the Tasks Tracker returns rows 100 at a time, so follow `next_cursor`. Use `API-retrieve-page-markdown` on a task page when you need its content (the agent instructions and memory log live in the body, not in properties).

### Creating tasks

Notion is where a task is born. Never create a Notion task from a GitHub issue — make it in Notion first, then sync it out to GitHub and record the issue URL in the task's `GitHub Link` property. The Notion UUID goes in the **PR body** (`Closes #N (Notion ID: <uuid>)`), never in the issue description.

**One task means an entry in both trackers.** Creating the Notion page is half the job — fan it out and cross-link, without being asked:

1. Notion page in the Tasks Tracker.
2. `gh issue create --title "ASNT-<n>: <task name>"`, body ending `**Notion:** <page url>`. Match the structure existing issues use (Overview / Scope / Task Details / Definition of Done / Estimate / Type).
3. Write the issue URL back into the Notion `GitHub Link` property.

**Linear is not used.** Never create a Linear issue, update the status of an existing one, or fill
the Notion `Linear Link` property — that property and the Linear issues behind it are leftovers.
Sub-task nesting and `Blocked by`/`Blocking` live in Notion.

## Audited table edits

Live changes to rows, columns, cell values and column declarations go through the `table` crate's audited entry points, with an explicit `Origin`. Use `table::describe_column` for live type/description edits, including Settings and configuration imports; `CurrentProject::describe_columns` only updates the cache and returns changes marked `must_use`. Table snapshots commit column declarations with their History in the same SQLite transaction. Keep raw row/cell setters private, keep `Step` handling exhaustive, and test saved entries as well as the in-memory log.

## Code Style — no bloat

A 2026-07-17 whole-repo audit removed exactly this kind of code; don't reintroduce it:

- **No single-line forwarding wrappers.** A function whose body is one call to another function with no added logic gets deleted — make the target `pub` and call it directly (e.g. the removed `persist_layout_on_quit`). Exception: thin accessors that are the only route to a private field (`QrateTableDelegate::cell`/`row_image`) are encapsulation, keep those.
- **No `new()`/`Default` for fieldless unit structs.** Construct `StatusBar`-style structs directly: `cx.new(|_| StatusBar)`.
- **One builder function per UI component, conditions inline.** Don't split a gpui component into a helper fn per visual part — use closures, `FluentBuilder::map`/`when`, and `match` inside a single function (see `render_image_frame` in `crates/workspace/src/panels/details.rs`). If a builder is genuinely shared across multiple `Render` impls, return `AnyElement` — propagating gpui's nested builder generics into several callers overflows rustc's stack at type-check time.
- **No speculative scaffolding.** Code "kept for later" outside the module tree, provider stubs full of `todo!()`, and builder methods only tests call are deletions, not investments — git history is the archive. **One deliberate exception, do not flag or delete it:** the `ai` crate's providers (`crates/ai/src/traits.rs` + `providers/` — Cohere/mock) are the planned home for AI review/embedding and stay despite their `todo!()` bodies. `crates/ai/src/agent.rs` is not in that category at all — it is the live external-agent contract with a transport and a panel behind it, so audit it like any shipped code.
- **Explanation comments.** If you have to write a comment of more than 1 line to justify a decision, that is the wrong decision. Go back and rethink the implementation from the start in a different manner.

## Preview binaries

`crates/preview` renders PDFs through PDFium and video through ffmpeg. Neither is linked: PDFium
is `dlopen`ed and ffmpeg is spawned as a subprocess, both looked for **beside the running
executable** first and then on the system. A checkout without them builds, launches and passes CI
— those file types just fall back to a type icon.

```bash
./scripts/fetch-binaries.sh                 # into target/debug, for cargo run
./scripts/fetch-binaries.sh target/release  # before building an installer
```

On Windows, use `./scripts/fetch-binaries.ps1` from PowerShell.

Consequence for tests: `preview`'s PDF and media tests assert *behaviour that depends on what is
installed*. With the binary present they require a real render; without it they require a clean
decline. Both directions are real assertions — if a test says "skipping", that is the no-binary
path, not a pass. Run the script before trusting a green PDF/video test.

`scripts/installer.nsi` and `scripts/bundle-mac.sh` pick both binaries up from beside the built
executable, optionally — a package built without them installs a working, degraded qrate.

## Browser-safe code

The app also runs in a browser (`crates/web`), where some of std panics instead of failing:

- **Clocks:** `web_time::Instant` and `web_time::SystemTime::now()`, never `std::time`'s — std's
  are the same type on the desktop and a panic in a tab. `Duration` stays std.
- **Windows:** open and close them through `window_wrapper::WindowRegistry::open`/`close`, never
  `cx.open_window` or `window.remove_window()` — a tab has one window, which cannot be reopened.

## Logging

- **Never `eprintln!`/`println!` for diagnostics — use the `log` crate.** `log::error!` for something that failed, `log::warn!` for something skipped or degraded, `log::info!` for lifecycle events, `log::debug!` for detail. A packaged Windows build has no console, so a `println!` is a message nobody will ever read.
- Add `log.workspace = true` to any crate that needs it. `log` is a facade with no init cost, so any crate can depend on it.
- Only `crates/app` initializes logging (`crates/app/src/logging.rs`, called first in `main`). It writes `%LOCALAPPDATA%\qrate\logs\qrate.log` (previous run rotated to `qrate.old.log`) and installs the panic hook.
- That file is also what Help ▸ Copy Debug Info / Send Feedback paste. Anything logged at `error`/`warn` will end up in a user's bug report, so write the message for the person reading the report — name what failed, not just the error value.

## Plugin contracts — keep all repositories synchronized

The Lua plugin surface (`crates/plugin-host`, `crates/plugin-api`) is published outside this repo,
and Luau has no package manager — a plugin is a folder somebody drops in by hand, so the type
definitions travel as **copies**. Changing the API and updating only qrate silently breaks
everyone's editor completion, and nothing in CI would say so.

| Repo | Checked out at | What it holds |
|---|---|---|
| [`qrate-plugin-template`](https://github.com/devnull03/qrate-plugin-template) | `../qrate-plugin-template` | `types/qrate.lua` — the canonical copy — and the example plugin |
| [`qrate-islandora-plugin`](https://github.com/devnull03/qrate-islandora-plugin) | `plugins/islandora` (gitignored here) | its own copy of `types/qrate.lua` |
| [`qrate-plugin-registry`](https://github.com/devnull03/qrate-plugin-registry) | `../qrate-plugin-registry` | package and listing schemas, reviewed records, and the signed catalog |
| `qrate-site` | `../qrate-site` — the `site` branch of *this* repo, checked out separately | catalog-backed marketplace and submission documentation |

**When you add, rename, or remove anything a plugin can see** — a host function, a descriptor field,
a `SettingKind`, a hook's arguments, what a scope contains:

1. Update `types/qrate.lua` in the template first; that is the copy people start from. Declare the
   *reasoning* alongside the type, as the rest of that file does — it is the plugin API's real
   documentation, not a stub.
2. Copy it into `plugins/islandora/types/qrate.lua`.
3. Bump `API_VERSION` in `crates/plugin-host/src/plugin.rs` only for a change that breaks an
   existing plugin. Adding an optional field does not; changing what a hook is handed does.
4. Update each repo's README where it lists what a plugin can do.
5. `cargo test -p plugin-host -- --ignored` — the template and Islandora tests load those real files
   from disk, so they are the check that the copies still work. They are ignored, so nothing else
   will catch it.

The plugin repositories have their own git history and commits. Do not add them as submodules —
qrate neither pins nor carries them. A package-manifest change must also update the registry's
`package.schema.json` and template checks. A catalog contract change must update the registry,
`plugin-package`, and the site's catalog loader. `qrate-site` is a branch here, so its commit lands
on this remote.

## gpui test modules

- `#[gpui::test]` needs `gpui = { workspace = true, features = ["test-support"] }` under `[dev-dependencies]`.
- **Never `use super::*` in a tests module whose parent file has `use gpui::*`** — the chained glob makes gpui's `test` proc-macro shadow the built-in `#[test]` its own expansion emits, so it expands into itself forever ("recursion limit reached" that no `recursion_limit` bump fixes, ending in a rustc stack overflow). Import explicitly; never add `#![recursion_limit]` for this.

## Git Workflow

- **Commit message format:** Conventional Commits — `type(scope): summary`, imperative mood, one blank line then body if needed (e.g. `feat(table): extract table into its own crate`). Match the style already in `git log`.
- **Never add Claude as a co-author.** Do not include a `Co-Authored-By: Claude` (or any Anthropic/Claude) trailer in any commit — this overrides the default Claude Code behavior. No exceptions unless explicitly told otherwise for that one commit.
- Only commit when explicitly asked; stage specific files by name rather than `git add -A`/`git add .`.
- **Work directly on the `main` branch — do not create git worktrees.** Zed's file watcher holds worktree dirs open on Windows, making them a pain to delete. Branch only when explicitly asked.
- A shared pre-commit hook (`.githooks/pre-commit`) runs `cargo fmt --all --check` so unformatted code can't be committed. Enable it once per clone: `git config core.hooksPath .githooks`.

### Pull requests

- **Before opening any PR, reproduce CI locally and make it green.** `./scripts/ci.sh` runs the same
  three checks CI does (`.github/workflows/ci.yml`; Windows, macOS and Linux), in the same order, in
  `target/ci`. Don't open the PR until it passes. This is the *only* routine reason to compile the
  whole workspace — while iterating, stay on the cheap rungs under **Commands**.
  Clippy allows `-A dead_code` (this repo scaffolds UI ahead of its consumers) but hard-fails every other warning. `clippy --all-targets` + `test` already compile everything, so there's no separate build step. Scope the checks to affected crates while iterating, but run the full `--workspace` form once before pushing.
- Open the PR with `gh pr create`; PRs target `dev` or `main` (the branches CI gates). Body gets a short summary + a **Verification** line stating which of the three checks you ran and that they passed.
- **After opening the PR, check for a GitHub Copilot code review and audit it.** Fetch its comments (`gh pr view <n> --comments`, or `gh api repos/{owner}/{repo}/pulls/{n}/comments`), then for each suggestion decide implement vs. dismiss: apply the correct/worthwhile ones and push to the same branch, skip false positives and noise. Report back which you applied vs. dismissed and why — don't blindly accept or ignore the whole review.
- **Separate commits etiquette.** "Commit this" is never a licence to touch code. Split by staging whole files with `git add <path>` and nothing else. Never rewrite, rewind, or reconstruct a file to make a tidier split, and never `git stash` — the working tree may hold work in progress that is not yours, and stashing sweeps it up. If two topics share one file, put that file in one commit and say so in the report. An imperfect split is always cheaper than disturbed work.
