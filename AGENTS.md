# AGENTS.md — notes for contributors and coding agents

Branch `rdna1`: VIctory tuned for RDNA1 (RX 5600 XT, `gfx1010`). See
[README.md](README.md) for the goal and current numbers.

## Working rules

1. **Agree on the approach before editing code**; make one change at a time and
   measure it.
2. **Decide performance wins on `release` builds.** `diag` builds inflate counters
   and timestamps, and time a thread spends blocked is not the critical path.
3. **Run the game yourself.** An agent's shell may run on an isolated desktop;
   a person drives the game and records a log per run. Batch work offline and ask
   for one run per finished change.
4. **Never wipe `VICTORY_*` environment variables** wholesale: `VICTORY_DATA_DIR`
   points at the save the runs depend on.
5. **When `TRANSLATOR_VERSION` goes up**, run `victory.exe shaders <archives>`
   first, with the same `VICTORY_CACHE_DIR`, display mode and `VICTORY_PORT_CBV`
   you will run with; a cold start otherwise trips the boot watchdog.
6. **No game data in the repository**: no game files, shader or asset hashes,
   captures, textures or disassembly, in commits, issues or PRs. `cargo xtask
   policy` enforces it and caps files at 640 KiB (`emit/lower.rs` is near the cap:
   new code goes in a child module).
7. **No personal information** in commits, docs or logs you publish: no real
   names, e-mail addresses, machine names or absolute user paths. Use placeholders
   such as `<your data dir>`.
8. **Firewall**: block the built executable (inbound and outbound) before its first run.

## Pitfalls proven on `gfx1010`

- Native `dot4add_i8packed` gives **wrong results** with constant weights
  (bytes materialize unsigned). Keep the float-FMA `dot4` in `emit/dot.rs`.
- No hardware mesh shaders (the compute fallback is used), no `SV_Barycentrics`
  (`bary_emul.rs`), wave32 and wave64 both occur.
- Resizable BAR is unavailable (BAR 256 MB): upload-heap based ideas do not apply.
- Offline replay of a captured frame does not run on this GPU; use in-game
  GPU timing logs instead.
- Isolated `MESH_EB` (keeping `offset 0`) is neutral; async compute for mesh
  (`VICTORY_MESH_ASYNC`) caused device removal in three runs and is parked.
- Memory: 16 GB of RAM is the tight resource (hard faults on a SATA SSD); VRAM at
  the DXGI budget does not by itself limit fps.

## Commands

```powershell
cargo build --release -p victory --features ab
cargo build --profile diag -p victory --features diagnostics
cargo check --workspace --all-targets --features diagnostics
cargo test -p victory-shader --lib -- --test-threads=1
cargo test -p victory-gpu --lib -- --test-threads=1   # fails in parallel: global state
cargo clippy --workspace --all-targets
cargo xtask policy                                    # required before committing
```

Reference run environment (RX 5600 XT, 1280x720, Series S profile):
`VICTORY_DISPLAY_MODE=1280x720`, `VICTORY_PORT_CONSTANTS=1`, `VICTORY_PORT_CBV=1`,
`VICTORY_INDIRECT_BATCH=2`, `VICTORY_WC_NO_BACK=1`, `VICTORY_WC_NO_BACK_HOST=1`,
`VICTORY_LATE_WAIT_LISTS=48`, `VICTORY_WIDE_SPIN=100`, then
`victory.exe run <exe> --execute --console series-s`.

## Reading logs

Run logs are UTF-16LE with ANSI escapes. Convert before grepping:
`iconv -f UTF-16LE -t UTF-8 <log> | sed 's/\x1b\[[0-9;?]*[A-Za-z]//g'`.
Useful lines: `fps,` and `ERROR`.

## Changes on this branch (summary)

Mesh-shader compute fallback and batching, barycentric emulation, float `dot4`,
DXC optimizer recipe, `vram/` budget and pools, cheaper copy-back and write
guards, diagnostics. `git log` is the detailed changelog.

## State and next steps

- Validated base: 1B texture pool classes + medium pool + quota floors + data
  slots at 32 + mesh batch K=16 + deferred output-merge state.
- Async compute for mesh (`MESH_ASYNC`): parked after device removal in three runs.
- Out of scope until frame rate is better: texture pop-in, vegetation, cutscenes.
