# Contributing to KwikPaste

English | [简体中文](./CONTRIBUTING.zh-CN.md)

Thank you for helping improve KwikPaste. This guide covers the project scope,
development setup, architecture boundaries, quality checks, and contribution
expectations for code and documentation changes.

## Project Status

KwikPaste has entered its stable release line. Future changes should evolve the
current app directly and include migrations or upgrade handling for released
user data when storage, settings, or database contracts change.

## Platform Scope

KwikPaste supports macOS and Windows only.

Linux is not supported, and new code, dependencies, builds, and documentation
should stay focused on macOS and Windows.

## Before You Change Code

Read the [AGENTS.md](../AGENTS.md) first. It is the source of truth for architecture,
platform scope, coding conventions, and quality expectations in this repository.

Respect the current working tree. Do not overwrite or roll back changes you did
not make.

Use single-line Conventional Commits for commit messages, such as `feat:`,
`fix:`, `refactor:`, or `docs:`.

## Architecture

KwikPaste 2.0 is native Rust + GPUI: no WebView, no Tauri runtime.

- `crates/kwikpaste-app` is the GPUI app: window and panel, list and preview,
  preferences, plus tray, shortcuts, keyboard and mouse hooks, drag-out and
  updates.
- `crates/kwikpaste-core` owns business and data contracts: clipboard capture and
  detection, SQLite repositories and FTS, settings, backups, LAN sync. It does not
  depend on gpui or on OS APIs.
- `crates/kwikpaste-os` holds only the integration that needs a native handle or
  an OS API.
- `crates/kwikpaste-ui` is the only crate that depends on gpui-component:
  theme tokens, shared controls, chrome.
- `crates/kwikpaste-updater` checks, downloads and swaps packages;
  `crates/kwikpaste-emoji` is the emoji picker; `crates/kwikpaste-ext-*` are the
  extension protocol and built-in extensions.

Packaging still uses the Tauri CLI's `tauri bundle` to produce installers (NSIS
and dmg), configured in `crates/kwikpaste-app/tauri.conf.json`. Tauri takes part
in packaging only; the runtime has nothing to do with it.

## Tech Stack

| Area       | Stack                                                    |
| ---------- | -------------------------------------------------------- |
| Desktop    | GPUI (the patched copy in `third_party/gpui/`)           |
| Data       | Rust, sqlx, SQLite                                       |
| Packaging  | `tauri bundle` from Tauri CLI 2.11.4                     |
| Build      | Cargo workspace; pnpm only for packaging scripts and lint |
| Quality    | rustfmt, clippy, cargo test, Biome                       |

## Getting Started

### Prerequisites

- macOS or Windows.
- Rust toolchain from `rust-toolchain.toml` (`1.96.0`, with `rustfmt` and
  `clippy`).
- Node.js 20 or newer and pnpm 10 or newer: only packaging and the check scripts
  need them.

### Install

Node dependencies are needed for packaging, releases and the guard scripts:

```bash
pnpm install
```

### Run in Development

```bash
cargo run -p kwikpaste-app
```

### Build

```bash
cargo build --release -p kwikpaste-app
```

Installers:

```bash
node scripts/release/package-native.mjs --target x86_64-pc-windows-msvc --out dist
```

## Quality Checks

Rust:

```bash
cargo fmt
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Script and configuration guards:

```bash
node scripts/ci/check-ui-boundaries.mjs
node scripts/ci/check-release-config.mjs
node scripts/ci/check-release-guards.mjs
node scripts/gpui/vendor.mjs gpui-pre --check
```

Format JS files with `pnpm format`.

## Repository Layout

```text
crates/kwikpaste-app     # GPUI app: window, panel, list, preferences, platform integration
crates/kwikpaste-ui      # gpui-component isolation layer, theme tokens, controls
crates/kwikpaste-core    # business and data contracts (no gpui)
crates/kwikpaste-os      # native handles and OS API integration
crates/kwikpaste-updater # update checks, downloads, handoff swap
crates/kwikpaste-emoji   # emoji picker
crates/kwikpaste-ext-*   # extension protocol and built-in extensions
extensions/              # external extension sources
third_party/gpui/        # patched GPUI and gpui-component
packaging/               # NSIS hooks, Info.plist, portable marker
scripts/                 # gpui vendoring, ci guards, packaging and release scripts
tools/                   # platform probes and local tools
```

## Contribution Checklist

- Keep business logic, native capabilities, database access, storage, settings
  persistence, and platform integration in Rust unless the existing layering
  clearly says otherwise.
- Draw the interface in GPUI: rendering, interaction, animation, selection state.
- Add migrations for released schema changes. Do not edit released migrations in
  place.
- Update both `zh-CN` and `en-US` for user-facing text.
- Use each crate's i18n / texts module for short user-visible native strings such
  as tray labels, native menus and toasts.
- Take colors from `theme::semantic(cx)` / `theme::components(cx)`; never write an
  inline tint in a view.
- Run focused checks for the files you changed, and broaden validation when the
  change touches shared behavior or packaging configuration.
