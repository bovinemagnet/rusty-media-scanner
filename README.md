# Rusty Media Scanner

[![CI](https://github.com/bovinemagnet/rusty-media-scanner/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/bovinemagnet/rusty-media-scanner/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/Rust-1.100.1%20%C2%B7%202024-dea584?logo=rust&logoColor=white)](rust-toolchain.toml)
[![UI: GPUI](https://img.shields.io/badge/UI-GPUI-c4642d)](https://www.gpui.rs/)
[![Platform: macOS (Apple Silicon)](https://img.shields.io/badge/platform-macOS%20%28Apple%20Silicon%29-3b3b3b?logo=apple&logoColor=white)](docs/PRD.md)
[![Planned: Windows and Linux](https://img.shields.io/badge/planned-Windows%20%7C%20Linux-8b8b8b)](docs/IMPLEMENTATION_PLAN.md)
[![Licence: Apache-2.0](https://img.shields.io/badge/licence-Apache--2.0-2ea043)](LICENSE)
[![unsafe: forbidden](https://img.shields.io/badge/unsafe-forbidden-success)](Cargo.toml)
[![Companion: MyMediaScanner](https://img.shields.io/badge/companion-MyMediaScanner-02569b?logo=flutter&logoColor=white)](https://github.com/bovinemagnet/MyMediaScanner)

Planned Rust port of **MyMediaScanner**, using **GPUI** for the desktop interface.

Status: **Phase 3 (barcodes, metadata lookup and batches) is closed**, as are the feasibility, storage and offline collection phases; Phase 4 (organising, lending, and import and export) is in progress. The window opens your library, or synthetic demo data with `--demo`. It imports a backup made with MyMediaScanner's Backup & restore screen, never opens MyMediaScanner's own database for writing, and backs up and restores its own library. See [STATUS.md](STATUS.md) for current progress.

## Running the prototype

The Rust toolchain is pinned in `rust-toolchain.toml`.

```sh
cargo run -- --demo                                      # desktop prototype with 10,000 synthetic items
cargo run -- --data-dir /tmp/x                           # a library in a folder of your choice (a plain run opens your default library)
cargo test -p scanner-domain                             # domain unit tests
cargo test -p rusty-media-scanner --features ui-tests    # GPUI interaction tests
cargo clippy --workspace --all-targets
```

## Planning documents

1. [Product requirements](docs/PRD.md) — product scope, workflows, requirements, acceptance criteria, and release milestones.
2. [Source audit](docs/SOURCE_AUDIT.md) — the Flutter implementation baseline, feature inventory, and compatibility constraints.
3. [Architecture and migration plan](docs/ARCHITECTURE.md) — Rust workspace, GPUI interface, background work, storage, integrations, and safe migration.
4. [Phased implementation plan](docs/IMPLEMENTATION_PLAN.md) — ordered work packages, dependencies, validation, and phase exit gates.
5. [Decision records](docs/decisions/) — Phase 0 stack findings and decisions.

Rusty Media Scanner is an alternative desktop implementation and a side project. Flutter remains the mobile client. The platform order is macOS (current release, Apple Silicon only), then Windows, then Linux.

The first implementation milestone is a working GPUI feasibility prototype, followed by an offline catalogue that can import a copy of the Flutter database. Full desktop parity includes scanning, collection organisation, lending, metadata providers, PostgreSQL/TMDB sync, rip management, playback, and audio analysis.

Planning baseline: 2026-12-17, re-baselined 2026-12-18; Flutter source commit `456c25d7109b6e942a7149f61df3af2cb9e23705` (schema 27) in `/Volumes/mac_volume_1/gitHub/MyMediaScanner`.
