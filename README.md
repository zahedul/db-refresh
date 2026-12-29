<p align="center">
  <img src="icons/icon.png" width="112" alt="Decant icon">
</p>

<h1 align="center">Decant</h1>

<p align="center">
  A native macOS app that finds PostgreSQL dumps in Amazon S3, downloads them, and restores them into your databases — for any project, in one click.
</p>

<p align="center">
  Rust · Dioxus 0.7 · AWS SDK for Rust · macOS 13+ (Apple Silicon)
</p>

<p align="center">
  <img src="docs/images/database.png" width="800" alt="A database page: the newest backup with a Refresh from newest button, and the list of backups in S3">
</p>

---

## Contents

- [Why](#why)
- [Screenshots](#screenshots)
- [Features](#features)
- [How it works](#how-it-works)
- [Tech stack](#tech-stack)
- [Architecture](#architecture)
- [Data, storage and security](#data-storage-and-security)
- [Requirements](#requirements)
- [Development](#development)
- [Building and sharing a release](#building-and-sharing-a-release)
- [Testing](#testing)
- [Project structure](#project-structure)
- [Tunable constants](#tunable-constants)
- [Limitations and roadmap](#limitations-and-roadmap)

---

## Why

Refreshing a local database from production backups usually means: find the newest dump in S3, download a gigabyte, edit a restore script with the right file name and database, run it, and scroll through `pg_restore` output looking for errors. Decant turns that into one button, works for many databases and projects side by side, and keeps passwords in the macOS Keychain instead of shell scripts.

End-user documentation lives in [`docs/USER_GUIDE.md`](docs/USER_GUIDE.md) and in the app under **Help**.

Decant was called DB Refresh before. It reads the settings and passwords saved under that name.

---

## Screenshots

Before anything is replaced, Decant shows the dump, the destination and what will be lost. For a database on another machine you also type its name:

<p align="center">
  <img src="docs/images/restore-remote.png" width="800" alt="The restore dialog for a remote database, with its orange title bar and a field for typing the database name">
</p>

**Browse S3** looks through any bucket, and restores a dump into any database:

<p align="center">
  <img src="docs/images/browse-s3.png" width="800" alt="Browse S3 in dark mode: a search form, filter buttons per dump prefix, and dumps with the colour of the matching database">
</p>

The names and files shown are made-up examples.

---

## Features

### A page for each database
- **Refresh from newest** — searches S3 again, shows exactly what will happen, then downloads if needed and restores: one job, one progress view, one Cancel. If the folder is too large to list completely, it asks for a narrower one instead of guessing.
- **Backups in S3 and on this Mac** — age, size, **Download**, **Restore…**, or any dump file you choose.
- **Local and remote** — databases on other machines are always orange, and a restore into one needs its name typed.
- **Restore modes** (per database, under *Before restoring*):
  - **Drop the dump's schemas** (default) — reads the schemas from the dump's table of contents and runs `DROP SCHEMA … CASCADE` for each in **one transaction** (all or nothing), then restores. Other schemas are kept, no `CREATEDB` needed. `pg_dump` usually leaves the built-in `public` schema out of that list, so tables that exist only there stay.
  - **Recreate the database** — ends other sessions, `DROP DATABASE` + `CREATE DATABASE`, then restores. Checks `CREATEDB` first, so a database is never dropped without being re-created.
  - **Replace objects** — plain `pg_restore --clean`, for users who can do neither. Can leave old and new rows mixed.
- **Keychain and Touch ID** — optional; without a saved password it is asked for, or read from `~/.pgpass`.
- **Connection URL** — paste `postgres://user:pass@host:5432/db` to fill the form.

### Browse S3
- Profiles from `~/.aws`, including SSO, and a folder browser with breadcrumbs and a filter.
- Lists `.dump` files newest first; stops after 50,000 objects and says so.
- Filters per dump prefix (`prod_…`, `stg_…`), and **Restore into…** suggests the database with that prefix.

### Downloads
- **Parallel ranged downloads** — 8 MiB parts, 8 in flight, written straight to their offset in a pre-sized file.
- **Resilient** — each failed part is retried on its own (up to 3 attempts with back-off); every part is pinned to the object's **ETag** (`If-Match`), so a backup replaced mid-download fails clearly instead of producing a corrupt mix.
- **Safe files** — data goes to `<name>.part` and is renamed only after the size is verified; cancelling or failing deletes the partial file. Two jobs never write the same file.

### Activity
- Steps that follow the restore mode, elapsed time, Cancel, and a log with a *Problems* filter that opens by itself when something fails or is skipped.
- **Honest results** — tells *restored*, *restored with N skipped items*, *failed* and *cancelled* apart.
- **Real cancel** — the restore runs in its own process group, so Cancel also stops `pg_restore`'s parallel workers.

### Settings
- Download folder and the space it uses, the PostgreSQL tools, and the sign-in state of each AWS profile. Decant never runs a login or stores AWS keys.

---

## How it works

```
                 ┌────────────── Decant (one Rust process) ──────────────┐
  ~/.aws  ──────▶│ aws::profiles      list profiles                          │
                 │ aws::s3            list folders / search dumps ───────────┼──▶ Amazon S3
                 │ aws::download      HEAD + 8× ranged GET (If-Match ETag) ◀─┼─── (ListObjectsV2,
                 │        │                                                  │     HeadObject, GetObject)
                 │        ▼                                                  │
                 │  <download folder>/<name>.dump(.part)   (default ~/Downloads) │
                 │        │                                                  │
                 │ database::restore  bash -c <embedded restore script> ─────┼──▶ pg_restore / psql
  Keychain ─────▶│ database::credentials  PGPASSWORD (child env only)        │       │
                 │                                                           │       ▼
                 │ ui::*  Dioxus components, signals, AppContext             │  local PostgreSQL
                 └───────────────────────────────────────────────────────────┘
```

**Restore pipeline.** `scripts/restore-postgres.sh` is compiled into the binary with `include_str!` and run as `bash -c "<script>" restore-postgres <dump> <database>`. Connection details arrive as `PGHOST`/`PGPORT`/`PGUSER` (and `PGPASSWORD` when needed) in the child's environment only. The script validates the dump (`pg_restore -l`), tests the connection (`psql … SELECT current_database()`), then runs:

```
pg_restore -w -h $HOST -p $PORT -U $USER -d $DATABASE -j 4 \
  --verbose --no-owner --no-acl --clean --if-exists <dump>
```

The app passes the database's mode as `RESTORE_MODE` (`clean`, `drop-schemas` or `recreate`). In **drop-schemas** mode, the script lists the dump's schemas with `pg_restore -l`, then inside one transaction generates `format('DROP SCHEMA IF EXISTS %I CASCADE', …)` statements and runs them with `\gexec`; if any fails, the transaction rolls back and nothing is dropped. The restore then keeps `--clean --if-exists` for objects outside those schemas (e.g. extensions). In **recreate** mode the script instead connects to the `postgres` maintenance database, verifies the user has `CREATEDB` (so a database is never dropped without being re-created), terminates other sessions, runs `DROP DATABASE` and `CREATE DATABASE` (names quoted via psql variables), and restores without `--clean`.

`stderr` is merged into `stdout` (`exec 2>&1`) so the log keeps the real order; output is read line by line with lossy UTF-8 decoding so an odd byte can't abort a restore.

**Download pipeline.** `HeadObject` gives the size and ETag → the `.part` file is pre-sized with `set_len` → byte ranges are fetched by a `buffer_unordered(8)` stream inside one task → each part buffers ~1 MiB and writes with `pwrite` (`FileExt::write_all_at`) on `spawn_blocking` → `tokio::select!` interleaves part completion with a 200 ms progress ticker → total size is verified → rename.

---

## Tech stack

| Area | Choice | Version |
|---|---|---|
| Language | Rust (edition 2024) | rustc 1.100 |
| UI framework | [Dioxus](https://dioxuslabs.com) desktop — Rust components rendered in the system WebView (WKWebView); no JavaScript or TypeScript | 0.7.10 |
| Async runtime | Tokio (multi-threaded, provided by Dioxus desktop) | 1.54 |
| AWS | `aws-config` (profiles, SSO, credential chain) + `aws-sdk-s3` | 1.13 / 1.161 |
| Parallelism | `futures-util` (`stream::iter(..).buffer_unordered`) | 0.3 |
| Keychain | `security-framework` (generic passwords) | 3.7 |
| Touch ID | `objc2-local-authentication` + `block2` (LAContext, device-owner policy) | 0.3 / 0.6 |
| File picker | `rfd` (native macOS open panel) | 0.17 |
| Settings | `serde` + `serde_json` | 1.0 |
| Errors | `thiserror` (`AppError` with user-facing messages) | 2.0 |
| Markdown (Help page) | `pulldown-cmark` (tables enabled) | 0.13 |
| Restore engine | PostgreSQL client tools via Homebrew `libpq` (`pg_restore`, `psql`) | any recent |
| Packaging | Dioxus CLI `dx bundle` → `.app`; `hdiutil` → `.dmg`; `codesign` | dx 0.7.10 |

---

## Architecture

The crate is one binary split into **domain modules** (no UI code, unit-tested) and **UI modules** (Dioxus components).

### Domain modules

| Module | Responsibility |
|---|---|
| `aws::profiles` | Hand-written parser for `[default]` / `[profile name]` sections; picks the saved or default profile. |
| `aws::sign_in` | How a profile signs in, whether its login is still valid, and the command that renews it. |
| `aws::s3` | Builds a client per profile (resolving credentials up front for clear SSO errors), paginated search, folder listing, S3 error → `AppError` mapping. |
| `aws::s3_path` | Pure helpers for prefixes: breadcrumbs, display paths, folder names. |
| `aws::download` | Parallel ranged downloader, `PartialFile` (RAII: deletes itself unless finished), progress maths. |
| `database::target` | `DatabaseTarget` and `DumpSource` models, local or remote, colours, validation, prefix-based suggestion. |
| `database::tools` | Finds `pg_restore` and `psql`. |
| `database::credentials` | Keychain save / load / delete, all in one shared Keychain item; passwords saved by older versions as one item per database are moved into it on first use. |
| `database::owner_auth` | Touch ID prompt (`LAContext` device-owner policy) bridged to async with a oneshot channel. |
| `database::connection_url` | `postgres://` URL parser for the database form. |
| `database::restore` | Runs the embedded script, process-group cancel, `test_connection`, phase markers, ignored-error parsing. |
| `database::log_line` | Log-line classification (error / warning / success / info). |
| `dump_name` | Dump groups (`prod_…` → `prod`), prefixing, download-name validation. |
| `local_files`, `local_copies` | Download folder, local dump listing, which dump is already on this Mac, reveal in Finder. |
| `settings` | JSON settings with atomic writes (temp file + rename) and `#[serde(default)]` for forward compatibility. |
| `format`, `clipboard`, `error` | Human-readable sizes/durations/ages, `pbcopy`, the `AppError` enum. |

### UI modules

| Module | Responsibility |
|---|---|
| `lib.rs` | `run()`: logging and window configuration (`main.rs` only calls it). |
| `ui::app` | `App` root: shared state, settings autosave, the open page and dialog, the welcome page. |
| `ui::app_context` | `AppContext` — a `Copy` struct of signals shared with `use_context`. |
| `ui::sidebar`, `database_page`, `browse_page`, `settings_page`, `help` | The sidebar and one module per page. |
| `ui::backups` | Search results stored per S3 source, so a slow reply never shows under another database. |
| `ui::dump_table` | The table used by the database pages and Browse S3. |
| `ui::activity_bar`, `downloads` | The bar at the bottom, and the download jobs. |
| `ui::restore::*` | The restore dialog, its plan, the progress view, and `restore_runner` (the job state machine). |
| `ui::target_form`, `download_dialog`, `folder_browser` | The database form, the file name dialog and the folder popover. |
| `ui::modal`, `notices`, `icons`, `plain_text_input` | Shared building blocks. |

### Key design decisions

- **One process, no IPC.** Dioxus desktop runs Rust UI and logic together; components call domain functions directly. (Tauri was considered, but would have split the app into a frontend and a backend talking over IPC.)
- **Signals for state, context for sharing.** Local UI state lives in component signals; app-wide state (`settings`, restore job, selection) lives in `AppContext`. Settings are saved by a single effect whenever they change.
- **Background work outlives components.** Downloads and restores use `spawn_forever`, so opening another page never cancels them; their `Task` handles power Cancel.
- **Resource safety through `Drop`.** `PartialFile` removes unfinished downloads on cancel, error or panic — no cleanup code paths to forget.
- **One source of truth for the restore.** The shell script stays human-readable and runnable on its own, yet ships inside the binary.
- **Errors are values with advice.** Every failure becomes an `AppError` whose message tells the user what to do next (e.g. the exact `aws sso login` command).

---

## Data, storage and security

| Data | Location | Notes |
|---|---|---|
| Settings (profile, bucket, folder, database targets, download index) | `~/Library/Application Support/decant/settings.json` | No secrets. Written atomically. An unreadable file is kept as `settings.unreadable-<time>.json`, never overwritten. |
| Database passwords | macOS Keychain, service `dev.dbrefresh.app`, account = target id | Optional; encrypted by macOS. |
| Downloaded dumps | `~/Downloads` by default; another folder under **Settings** (saved as `custom_download_folder`) | Partial downloads end in `.part`. |
| AWS credentials | Your existing `~/.aws` files / SSO cache | Read via the AWS credential chain; never copied. |

- Passwords are passed to `psql`/`pg_restore` only through the **child process environment**, never on a command line (visible in `ps`).
- The app talks only to **S3** and the **configured databases**. No telemetry.
- The Help page renders HTML only from the bundled guide, never from user input.
- Saved passwords are gated by Touch ID (LocalAuthentication) unless switched off per database.
- Release builds are signed with a stable local certificate when one exists (`scripts/create-signing-certificate.sh`), so Keychain "Always Allow" survives updates; otherwise ad-hoc. Developer ID signing and notarization are supported too.

---

## Requirements

**To run the app**
- macOS 13 or later on Apple Silicon.
- AWS access configured in `~/.aws` (`aws configure` or `aws configure sso`).
- PostgreSQL client tools: `brew install libpq`. The app looks in `/opt/homebrew/opt/libpq/bin`, `/opt/homebrew/bin` and `/usr/local/bin`.

**To develop**
- Rust (stable; developed with 1.100) and Cargo.
- Dioxus CLI: `cargo install dioxus-cli --locked` (installs `dx` into `~/.cargo/bin`).
- Xcode Command Line Tools (for `codesign`, `hdiutil`, `iconutil`).

---

## Development

```bash
dx serve                         # run the app with hot reload (RSX and CSS changes apply live)
cargo test                       # unit tests
cargo clippy --all-targets -- -D warnings   # lint (warnings fail the build)
cargo fmt                        # format
```

Conventions used throughout the code:
- **Names:** functions start with a verb (`build_breadcrumbs`, `resolve_password`); booleans start with `is_`, `has_`, `can_` or `should_`; constants are `UPPER_SNAKE_CASE`. Simple getters on structs follow the Rust API guidelines and stay nouns (`dump.file_name()`, `settings.download_folder()`), like the standard library's `len()`.
- **Constants:** all of them live in `src/constants.rs` (tests keep their own fixtures).
- **Errors:** no `unwrap`/`expect` in application code; failures are `AppError` values with a message that says what to do.
- **Shape:** early returns over nesting; one responsibility per function; long components are split into smaller components, hooks and plain functions.
- **Comments** explain *why*, never *what*.
- **Tests:** unit tests sit at the bottom of the file they test; integration tests go in `tests/` and use only the public API.
- Domain logic stays out of components so it can be unit-tested.
- `docs/USER_GUIDE.md` uses the exact UI labels — update it when the UI changes.

---

## Building and sharing a release

```bash
scripts/build-release.sh
```

Produces in `dist/`:
- `Decant-<version>-arm64.dmg` — contains **Decant.app**, an **Applications** shortcut and **User Guide.md**.
- `Decant-<version>-arm64.dmg.sha256` — checksum.

The script builds with the optimised release profile (thin LTO, single codegen unit, stripped symbols), signs the bundle, verifies the signature, builds the DMG and prints a summary. Bump `version` in `Cargo.toml` for each release.

| Mode | How | Recipient experience |
|---|---|---|
| Local certificate (recommended without a Developer ID) | run `scripts/create-signing-certificate.sh` once, then `scripts/build-release.sh` | Same as ad-hoc on other Macs, but Keychain access (and "Always Allow") survives updates. |
| Ad-hoc (default) | `scripts/build-release.sh` | Allow once: **System Settings → Privacy & Security → Open Anyway** (or `xattr -dr com.apple.quarantine "/Applications/Decant.app"`). |
| Developer ID | `SIGNING_IDENTITY="Developer ID Application: Name (TEAMID)" scripts/build-release.sh` | One Gatekeeper prompt. |
| Developer ID + notarized | add `NOTARY_PROFILE=<profile>` (created with `xcrun notarytool store-credentials`) | Opens with no warnings. |

---

## Testing

Tests follow the Rust convention: **unit tests** live next to the code in `#[cfg(test)] mod tests` (so they can test private helpers), and **integration tests** live in `tests/` and use only the public library API.

`cargo test` runs **130 unit tests** and the integration tests in `tests/restore.rs`, covering the logic that is easy to get subtly wrong:

- AWS profile parsing (named profiles, SSO sessions, malformed headers).
- Search helpers: name filters, newest-first sorting, the newest dump, folder placeholders.
- Download maths: byte ranges cover every byte exactly once, out-of-order part writes, partial-file cleanup, retry policy.
- Restore: embedded script arguments and markers, phase detection, ignored-error parsing, result classification (`exit 1` + ignored errors = partial success), log trimming that keeps errors.
- A real run of the embedded script against a missing dump (verifies the bash wiring end to end).
- `tests/restore.rs`: runs the real restore script (always), plus PostgreSQL tests for drop-schemas and recreate mode that run on request against a throwaway server — see the instructions at the top of that file (`cargo test --test restore -- --ignored`).
- Connection-URL parsing (escaping, IPv6, rejection), target validation and suggestion, settings round-trip, defaults and unreadable files, file-name rules, formatting, and the user guide rendering without web links.

Network, Keychain and database operations are verified manually in the app (they need real AWS access and a PostgreSQL server).

---

## Project structure

```
.
├── Cargo.toml / Cargo.lock      Rust dependencies and release profile
├── Dioxus.toml                  App name, bundle id, icon, macOS settings
├── assets/main.css              All styles (palette as CSS variables, light/dark)
├── docs/USER_GUIDE.md           End-user manual (also the in-app Help page)
├── docs/images/                 README screenshots (made-up data only)
├── icons/                       icon.svg (source), icon.png, AppIcon.icns
├── scripts/
│   ├── restore-postgres.sh      Restore steps (compiled into the app)
│   ├── build-release.sh         Signed .app + .dmg + checksum
│   └── create-signing-certificate.sh   One-time local code-signing certificate
└── src/
    ├── main.rs                  Thin entry point: calls decant::run()
    ├── lib.rs                   The library: module list and run() (window setup)
    ├── constants.rs             Every constant of the app, grouped by area
    ├── aws/                     profiles, sign_in, s3, s3_path, download
    ├── database/                target, tools, credentials, connection_url, restore, log_line
    ├── ui/                      components (restore/ holds the restore dialog and progress)
    ├── settings.rs, local_files.rs, local_copies.rs, dump_name.rs, format.rs
    └── error.rs, clipboard.rs
tests/
└── restore.rs                   Integration tests (public API only)
```

---

## Tunable constants

All constants live in `src/constants.rs`; the most useful ones to tune:

| Setting | Constant | Value |
|---|---|---|
| Download part size / parallel parts | `DOWNLOAD_PART_SIZE_BYTES` / `MAX_PARALLEL_DOWNLOAD_PARTS` | 8 MiB / 8 |
| Attempts per part | `MAX_PART_ATTEMPTS`, `PART_RETRY_BASE_DELAY` | 3, 500 ms × attempt |
| Progress update interval | `DOWNLOAD_PROGRESS_INTERVAL` | 200 ms |
| Max objects scanned per search | `MAX_SCANNED_OBJECTS` | 50,000 |
| Results per page | `DUMP_FILES_PER_PAGE` | 10 |
| `pg_restore` parallel jobs | `RESTORE_PARALLEL_JOBS` | 4 |
| Log lines kept / shown | `MAX_KEPT_LOG_LINES` / `MAX_VISIBLE_LOG_LINES` | 5,000 / 1,000 |
| Window size / minimum | `WINDOW_SIZE` / `MIN_WINDOW_SIZE` | 1200×800 / 960×640 |

---

## Limitations and roadmap

**Current limitations**
- Apple Silicon only (a universal build needs `rustup` targets).
- PostgreSQL custom-format dumps (`pg_dump -Fc`); plain SQL dumps are not supported.
- Restores into one database at a time.
- Downloads don't resume after quitting the app.

**Ideas**
- Universal (Intel + Apple Silicon) builds and a GitHub Actions release workflow.
- Restore history (when, which dump, result).
- Clean-up of old dumps.
- Resumable downloads.
