# Dependency updates — design (issue #39)

## Intent

Martin's dependencies have not been updated since the project started. `cargo audit` reports 32 vulnerabilities in `Cargo.lock` and `npm audit` reports 9 (6 high). There is no Dependabot, Renovate or CI. This change brings both sides current so the audits are clean of anything that has a fix, without changing what the app does.

## Goals

- `cargo audit` and `npm audit` report nothing that has a fix available.
- Tauri, its plugins and the matching npm packages on the same current minor (2.13 line); `tauri-plugin-log` back on 2.10 on both sides.
- The whole suite stays green after every step: `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `npm test`, `npm run check`.

## Non-goals

- No behavior or UI change. Code changes only where an API changed.
- No CI or Dependabot (there are no CI tests for their PRs to run).
- TypeScript 7: `svelte-check` 4.7.9 accepts TypeScript `^5 || ^6` only.

## Anti-goals

- Silencing an advisory (`audit` ignore lists) instead of updating, unless no fixed version exists; those are listed in the PR, not hidden.

## Constraints

- Rust 1.94 or newer: `tauri-plugin-dialog` 2.9 and `tauri-plugin-fs` 2.8 require it. The machine has 1.93.1; the user approved `rustup update stable`.
- SvelteKit 3 requires `vite ^8.0.12`, `svelte ^5.57.1`, `typescript ^6`, `@sveltejs/vite-plugin-svelte ^7`, Node `>=22.17` (machine has 24.14.1). `@sveltejs/adapter-static` 4 requires SvelteKit 3. These move together.
- Martin uses SQLite through `rusqlite` with the `bundled` feature; the fix for RUSTSEC-2026-0459 needs `libsqlite3-sys >= 0.39`, i.e. a newer `rusqlite` (0.31 today, 0.44 latest).

## Approaches

1. **One PR, one commit per step, suite green after each (chosen).** Each step is reviewable and revertable on its own, and a break points at one step.
2. One PR per step. More ceremony for a single-person repo, and the steps are short.
3. Only the semver-compatible updates now, majors later. Leaves the SQLite and Tauri advisories open, which is most of the reason to do this.

## Steps

1. Rust toolchain update, `cargo update` (Tauri 2.13 and plugins), npm Tauri packages aligned (`@tauri-apps/api`, `cli`, `plugin-dialog`, `plugin-opener`, `plugin-log`), `tauri-plugin-log` pin moved to 2.10.
2. `reqwest` with `default-features = false`, keeping the features Martin uses (`blocking`, `json` if used, `rustls-tls`), so `native-tls`/`openssl` leave the tree.
3. `rusqlite` 0.31 to 0.44, adapting call sites to API changes.
4. Frontend majors together: SvelteKit 3, Vite 8, `vite-plugin-svelte` 7, `adapter-static` 4, TypeScript 6, and whatever `vitest`/`svelte-check` version the new Vite needs.
5. Re-run both audits; list what remains without a fix in the PR.

## Verification

After each step: the full suite, and a ~30 s launch of the dev binary to see it start (the user leaves the window open). Full manual testing (recording, dictation, global dictation, import, summary) goes to the release checklist.

## Left to the builder

Exact feature lists, how each API break is adapted, and whether any step needs splitting into two commits.
