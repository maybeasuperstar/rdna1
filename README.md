# VIctory on an RX 5600 XT (RDNA1)

A fork of [VIctory](https://github.com/Marvisak/VIctory), a compatibility layer
that runs an Xbox Series title natively on Windows from files the user supplies.
This branch (`rdna1`) is the work to make that title playable on **RDNA1 cards**
(Radeon RX 5600 XT / 5700 series, `gfx1010`) with 6 GB of VRAM and 16 GB of RAM,
hardware the upstream tree was never tuned for.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's developer
or publisher.

## The goal

A playable frame rate on a mid-range 2019 GPU with no hardware mesh shaders, no
`SV_Barycentrics`, no Resizable BAR and a small amount of RAM. The way there is
**porting, not emulating**: patching the title's renderer so it behaves the way a
PC renderer does, instead of watching and copying the console's shared memory
every frame. Shaders are translated ahead of time into a versioned store that is
kept between builds.

## Where it stands (2026-12-07)

Measured on one Windows 11 PC with a Ryzen 5 5500, 16 GB of RAM and a Radeon
RX 5600 XT (6 GB), at 1280x720, Series S profile, release build, ray tracing off.

| | |
|---|---|
| World frame, base `v8` (harbour scene) | about 7.4 fps / 135 ms (it was 6.7 fps / 149 ms before the translator and indirect-batch work) |
| Peak in the same scene | about 8.9 fps / 113 ms |
| Latest base (`1B` pool classes, quota floors, deferred output-merge state, mesh batch K=16) | CPU-only frame time down about 33%, blend/stencil state changes in a mesh batch at 0 |

Things that are known to limit it, none of them on the GPU's shader side:

- **Physical RAM**: 16 GB is tight; hard faults on a SATA SSD show up as stutter.
- **VRAM** sits at the DXGI budget with the texture pool on (this does not limit fps).
- An intermittent access violation in the title's interpreter after a few minutes.
- Texture pop-in, vegetation that disappears and cutscenes come after the frame rate.

## What is different on this branch

The reasons and the measurements are in [docs/findings.md](docs/findings.md); the
commit history is the changelog.

- **Mesh-shader fallback on compute** (`mesh-compute-fallback`), with batched
  indirect passes in one command list (`VICTORY_MESH_BATCH`), a GPU-built
  converter, and deferred output-merge/topology state (`VICTORY_MESH_BATCH_DEFER_OM`, opt-in).
- **Barycentric emulation** for GPUs without `SV_Barycentrics` (`bary_emul.rs`).
- **`dot4` through exact float FMA**: the native packed `dot4` gives wrong results
  on `gfx1010` with constant weights.
- **Shader translation**: a DXC optimizer recipe over the emitted DXIL
  (`emit/dxc_opt.rs`), dead `INT64` removal, `TRANSLATOR_VERSION` bumped whenever
  output changes.
- **VRAM and RAM management** (`vram/`): budget and ledger, texture and staging
  pools, per-slot data rings, reclaim paths under memory pressure.
- **Cheaper copy-back and write guards**: AVX2 compares, write-combined shader
  writes kept off the CPU side, fewer lock hand-offs on the submit thread.
- **Diagnostics** (`--features diagnostics`, `--features ab`): per-method timers,
  mesh stage timings, A/B switches by phase.

Everything above is controlled by `VICTORY_...` environment switches, each
described in a comment where it is read.

## How to run it

You need Windows 10/11 x64, a CPU with AVX2, a Direct3D 12 GPU with shader
model 6.6, Rust (the toolchain is pinned), the MSVC build tools, and your own
dump of the title.

```powershell
git clone <this repository>
cd <this repository>
copy victory.example.toml victory.toml      # then set your paths, outside this folder
cargo build --release -p victory --features ab
```

Translate the shaders once, ahead of time, with the same cache and display
settings you will run with. The shaders are in your game dump: the archive is
`shaders.rpf`, in the root folder next to the title's executable. Point the
command at that file, or at the whole dump folder (it scans it):

```powershell
target\release\victory.exe shaders <path of your dump>\shaders.rpf
```

Then run (the full environment used for the numbers above, for an RX 5600 XT;
set your own paths; do not clear other `VICTORY_*` variables):

```powershell
$env:VICTORY_DATA_DIR = "<your data dir>"
$env:VICTORY_CACHE_DIR = "<your cache dir>"
$env:VICTORY_PLANES = "1"
$env:VICTORY_DISPLAY_MODE = "1280x720"
$env:VICTORY_AMBIENT = "1"
$env:VICTORY_TEXTURE_POOL = "0"
$env:VICTORY_TEXTURE_BLOCKS = "1"
$env:VICTORY_STAGING_POOL = "1"
$env:VICTORY_MESH_FREE_MB = "64"
$env:VICTORY_PIPELINE_WAIT_MS = "1500"
$env:VICTORY_PIPELINE_WORKERS = "3"
$env:VICTORY_RELAY = "2"
$env:VICTORY_LATE_WAIT_LISTS = "48"
$env:VICTORY_CARD_STEPS = "1"
$env:VICTORY_WIDE_SPIN = "100"
$env:VICTORY_CARD_BUFFERS_MB = "640"
$env:VICTORY_CARD_BUFFERS_MIN_MB = "1"
$env:VICTORY_WC_NO_BACK = "1"
$env:VICTORY_WC_NO_BACK_MIN_KB = "1024"
$env:VICTORY_WC_NO_BACK_HOST = "1"
$env:VICTORY_PORT_CONSTANTS = "1"
$env:VICTORY_INDIRECT_BATCH = "2"
$env:VICTORY_PORT_CBV = "1"
$env:VICTORY_PORT_GUARD = "1"
$env:VICTORY_REFRESH_FRONT = "1"
$env:VICTORY_SWEEP_NO_SETTLE = "1"
$env:VICTORY_LET_GO_FAST = "1"
$env:VICTORY_POOL_CLASSES = "1"
$env:VICTORY_POOL_MEDIUM = "1"
$env:VICTORY_QUOTA_FLOORS = "1"
$env:VICTORY_MESH_INDIRECT_MB = "32"
$env:VICTORY_MESH_BATCH = "16"
Remove-Item env:VICTORY_MESH_BATCH_DEFER_OM -ErrorAction SilentlyContinue
Remove-Item env:VICTORY_AB -ErrorAction SilentlyContinue
.\target\release\victory.exe run <path of your copy's executable> --execute --console series-s
```

`scripts\play.ps1` wraps the common cases; `-Safe` leaves out the newest, faster
paths, so try it first when something is wrong. Commands, debugging switches and
upstream's own description: [docs/README-fxceless.md](docs/README-fxceless.md).

Contributor and agent notes (workflow rules, pitfalls proven on this GPU) are in
[AGENTS.md](AGENTS.md).

## Credits

This is a tree of other people's work with more on top. The history is kept, and
commits taken from elsewhere name the commit and its author.

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its
  contributors: the loader, the runtime services, the Direct3D 12 back end and
  the shader recompiler.
- **[fxceless/victory-fork](https://github.com/fxceless/victory-fork)**: the fork
  the upstream line of this one started from, and the people whose pull requests
  it carries.
- **[Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD)**:
  the direct base of this branch (ambient light, pipeline workers, and work by
  romainhedouin).
- **[DexNom/VIctory](https://github.com/DexNom/VIctory)**: ray tracing fixes,
  cube gradients, sparse textures, the FidelityFX bridge.
- **[FQY55kai/ZJOU-VICTORY](https://github.com/FQY55kai/ZJOU-VICTORY)**.
- **[myokex/victory-amd](https://github.com/myokex/victory-amd)**: the guard over
  every view of a page (with Spexivus, joroyt and tightfall), and Joshua Odom's
  reads into title memory.
- **Geckomacabre** and **cxy0072019-sketch**: the texture read-back.
- **[XCL](https://github.com/ivall/xcl)** (GPL-2.0-only) was read for how the same
  title behaves under another layer; no code of it is here.
- The RDNA1 changes were made with [Claude Code](https://claude.com/claude-code).

## License

GPL-3.0-or-later, as VIctory. See [LICENSE](LICENSE); the one file that is not
covered is named in [docs/asset-policy.md](docs/asset-policy.md).
