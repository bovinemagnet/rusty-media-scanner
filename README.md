# Rusty Media Scanner

Planned Rust port of **MyMediaScanner**, using **GPUI** for the desktop interface.

Status: **Phase 0 (feasibility) in progress.** The repository contains the product requirements, the implementation plans and an early GPUI prototype that uses synthetic demo data only. It cannot open, import or change a real MyMediaScanner database yet. See [STATUS.md](STATUS.md) for current progress.

## Running the prototype

The Rust toolchain is pinned in `rust-toolchain.toml`.

```sh
cargo run                                                # desktop prototype with 10,000 synthetic items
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
