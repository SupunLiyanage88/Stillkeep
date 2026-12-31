# Stillkeep app

This directory contains the Stillkeep desktop application.

Stillkeep is a Tauri 2 app with a vanilla TypeScript frontend and a Rust/SQLite vault backend. See the [repository README](../README.md) for features, architecture, security details, setup, testing, and build instructions.

## Quick start

```powershell
npm ci
npm run tauri dev
```

## Key checks

```powershell
npm run build
node --test tests/*.test.mjs
cargo test --manifest-path src-tauri/Cargo.toml
```
