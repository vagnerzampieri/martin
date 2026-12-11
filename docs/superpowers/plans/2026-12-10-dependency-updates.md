# Dependency Updates Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Bring Rust and npm dependencies current so `cargo audit` and `npm audit` report nothing that has a fix, with no behavior change.

**Architecture:** One branch, one commit per step, full suite green after each. Code changes only where an updated API forces them.

**Tech Stack:** Rust (stable ≥ 1.94), Tauri 2.13, rusqlite 0.44, reqwest 0.12/0.13, SvelteKit 3, Vite 8, Svelte 5, TypeScript 6, Vitest.

**Spec:** docs/superpowers/specs/2026-12-10-dependency-updates-design.md

## Global Constraints

- Suite after every task (call it SUITE): `npm test && npm run check && cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check`.
- No behavior or UI change; no audit ignore lists except for advisories with no fixed version, listed in the PR.
- TypeScript stays below 7 (`svelte-check` accepts `^5 || ^6`).
- Commits in English, no Co-Authored-By line.

## Review Focus

1. SQLite data written by the old `rusqlite`/SQLite must still open and migrate: an existing `martin.db` must load with the new version (check against a copy of the real DB, never the original).
2. HTTPS to Ollama is plain HTTP on localhost, but the Claude CLI path and any HTTPS call must still work with `rustls` only after native-tls is removed.
3. Tauri 2.13 capability/permission names: a renamed permission makes a plugin call fail at runtime, not at build time (dialog open, notification, global shortcut, opener, log).
4. SvelteKit 3 static build: `npm run build` must still produce the static output Tauri loads (`frontendDist`), with SSR off as before.
5. Global shortcut and clipboard behavior after `tauri-plugin-global-shortcut`/`arboard` updates — manual release check.

---

### Task 1: Rust toolchain, Tauri 2.13 and plugins

**Files:** `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, `package.json`, `package-lock.json`, possibly `src-tauri/capabilities/default.json` and Rust call sites.

- [ ] Step 1: `rustup update stable`; Expected: `rustc --version` ≥ 1.94.
- [ ] Step 2: `tauri-plugin-log = "2.10"` in Cargo.toml; `cd src-tauri && cargo update`; Expected: tauri 2.13.x, tauri-plugin-log 2.10.x in the lock.
- [ ] Step 3: npm: `@tauri-apps/api@^2.13`, `@tauri-apps/cli@~2.13`, `@tauri-apps/plugin-log@^2.10`, `plugin-dialog@^2.9`, `plugin-opener@^2.7`; Expected: `npm ls` clean.
- [ ] Step 4: SUITE; fix compile/clippy breaks only. Expected: green.
- [ ] Step 5: 30 s launch of `target/debug/martin`; Expected: runs to the timeout, `martin.log` gets a `started` line.
- [ ] Step 6: Commit `chore: update Rust toolchain dependencies and Tauri to 2.13`.

### Task 2: Drop native-tls from reqwest

**Files:** `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`.

- [ ] Step 1: `reqwest` with `default-features = false` plus the features the code uses (keep `blocking`, `rustls-tls`; add any the build asks for).
- [ ] Step 2: `cargo tree -i openssl`; Expected: "did not match any packages" (or only a non-reqwest path, recorded as a ruling).
- [ ] Step 3: SUITE; Expected: green. Ignored real-Ollama test run if Ollama is up: `cargo test -- --ignored ollama`.
- [ ] Step 4: Commit `chore: build reqwest with rustls only`.

### Task 3: rusqlite 0.44

**Files:** `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, `src-tauri/src/db/**` as the API requires.

- [ ] Step 1: `rusqlite = { version = "0.44", features = ["bundled"] }`; build; adapt call sites to API changes.
- [ ] Step 2: SUITE; Expected: green (store tests cover migrations from an empty DB).
- [ ] Step 3: Copy the real `~/.local/share/com.nuuvem.martin/martin.db` to the scratchpad and open it through `Store::new` in an ignored test or a one-off run; Expected: opens, migrations no-op, row counts unchanged.
- [ ] Step 4: Commit `chore: update rusqlite to 0.44`.

### Task 4: Frontend majors

**Files:** `package.json`, `package-lock.json`, `svelte.config.js`, `vite.config.js`, `tsconfig.json`/`jsconfig.json`, Svelte sources only where the new versions require.

- [ ] Step 1: Install together: `@sveltejs/kit@^3`, `@sveltejs/adapter-static@^4`, `@sveltejs/vite-plugin-svelte@^7`, `vite@^8`, `svelte@latest`, `typescript@^6`, `svelte-check@latest`, `vitest@<version compatible with vite 8>`; Expected: no peer-dependency errors.
- [ ] Step 2: Read the SvelteKit 3 migration notes and apply what touches this project (config, `$app/*` imports, prerender/SSR settings).
- [ ] Step 3: `npm run build`; Expected: static output in the directory `tauri.conf.json` `frontendDist` points to.
- [ ] Step 4: SUITE; Expected: green.
- [ ] Step 5: 30 s launch with `cargo tauri dev` or the built binary; Expected: window renders, `martin.log` gets `started` and no frontend errors.
- [ ] Step 6: Commit `chore: update SvelteKit to 3, Vite to 8 and TypeScript to 6`.

### Task 5: Remaining compatible updates and audit

- [ ] Step 1: `npm update && npm audit fix` (no `--force`); `cd src-tauri && cargo update`.
- [ ] Step 2: `npm audit` and `cargo audit`; Expected: nothing with a fix available. Record what remains (id, crate, why no fix) for the PR.
- [ ] Step 3: SUITE; Expected: green. Commit `chore: apply remaining compatible updates` if anything changed.
