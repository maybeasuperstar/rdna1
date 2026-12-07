# Documentação completa — rodar o título Xbox Series na RX 5600 XT

> **Atualizado em:** `2026-11-25` (noite), depois do commit `d5fed3c` de `D:\victory-rdna1` + commit `fb5b9a7` com B1/B2 (composição dos planos do Present: menus e loadings do Series S funcionando, `run-compose-ss.log`).
> **Para que serve:** registrar como se chegou até aqui (todas as frentes, runs, decisões e o que foi descartado), as ferramentas, os comandos e as armadilhas.
> As instruções curtas para agentes estão em [`AGENTS.md`](AGENTS.md); este arquivo guarda o histórico e os detalhes.
> **Registro de erros investigados** (um `ERR-NNN` por erro: status, causa, evidência, correção, medição): [`ERROS.md`](ERROS.md), criado em `2026-11-26`. Todas as sessões o consultam antes de investigar e o atualizam ao concluir.

## Índice

1. [Objetivo e contexto](#1-objetivo-e-contexto)
2. [Hardware e ambiente](#2-hardware-e-ambiente)
3. [Mapa das pastas em `D:\`](#3-mapa-das-pastas-em-d)
4. [Linha do tempo resumida](#4-linha-do-tempo-resumida)
5. [Fase 1: `victory-mesh` sobre `4cdbb15` (patches 1A, 2A-1, 2B, S1, G1)](#5-fase-1-victory-mesh-sobre-4cdbb15)
6. [Fase 2: merge `3a6c7d0` em `victory-mesh`](#6-fase-2-merge-3a6c7d0-em-victory-mesh)
7. [Fase 3: Rota 2 em `victory-fx-mesh` (`5463c96`)](#7-fase-3-rota-2-em-victory-fx-mesh)
8. [Fase 4: `victory-rdna1` (`d5fed3c`) — frente ativa](#8-fase-4-victory-rdna1--frente-ativa)
9. [Análise de 2026-11-25 à tarde e mudança não commitada](#9-análise-de-2026-11-25-à-tarde) (§9.1 PR #211, §9.2 planos do Present: layout, B1/B2 e resultado)
10. [Próximos passos e plano](#10-próximos-passos-e-plano)
11. [Frentes paralelas: `xcl` e `the title`](#11-frentes-paralelas-xcl-e-the title)
12. [O que foi descartado e por quê](#12-o-que-foi-descartado-e-por-quê)
13. [Ferramentas, toolchain e perfis de build](#13-ferramentas-toolchain-e-perfis-de-build)
14. [Variáveis de ambiente `VICTORY_*`](#14-variáveis-de-ambiente-victory_)
15. [Compilar e testar (com armadilhas)](#15-compilar-e-testar)
16. [Rodar o jogo](#16-rodar-o-jogo)
17. [Analisar logs e capturas](#17-analisar-logs-e-capturas)
18. [Firewall e caminhos de executáveis](#18-firewall-e-caminhos-de-executáveis)
19. [Glossário](#19-glossário)

---

## 1. Objetivo e contexto

Fazer o título de Xbox Series (pacote em `<game dir>`) rodar no PC do usuário, que tem uma **RX 5600 XT (RDNA1, 6 GB, sem mesh shaders em hardware)**. A base é o **VIctory** (camada Rust/D3D12 que roda o código x86-64 do título nativamente e recompila os shaders RDNA2 para DXIL). Como a placa não tem mesh shaders, todas as frentes dependem do **`mesh-compute-fallback`** (mesh shaders traduzidos e executados como compute).

Regras de trabalho com o usuário (detalhes em `AGENTS.md`): consultar antes de editar e avançar um passo por vez; o usuário roda `--execute` no próprio PowerShell; zero dados do jogo nos repositórios; avisar sobre firewall ao gerar exe em caminho novo.

---

## 2. Hardware e ambiente

| Item | Valor |
|---|---|
| SO | Windows 11 Pro, build 26200 |
| CPU / RAM | Ryzen 5 5500, 16 GB RAM; `D:\pagefile.sys` ~19 GB |
| GPU | AMD Radeon RX 5600 XT — RDNA1, 6 GB VRAM, `wave64` nativo, **sem mesh shaders em hardware**; driver `32.0.21045.29003` (Adrenalin 26.11.2) |
| Toolchain | Rust `1.98.1` (fixado em `rust-toolchain.toml`), Windows SDK `10.0.26100.0` (DXC 1.9) |
| Disco `D:\` | ~239 GB livres em `2026-11-24` |
| Python | **não instalado** para o the title (`python`/`python3` são aliases da Microsoft Store; há apenas o launcher `py.exe` em `AppData\Local\Programs\Python\Launcher\py.exe`, sem runtime) |
| Shells | PowerShell 5.1 (principal) e Git Bash (`iconv`, `grep` disponíveis) |

Variáveis **globais do sistema** já definidas (sobrescrevem o `victory.toml` se não forem redefinidas na sessão):
`VICTORY_CACHE_DIR=D:\victory-data\cache`, `VICTORY_GAME_DIR=<game dir>`, `VICTORY_DATA_DIR=D:\victory-data\data`.
Para `victory-rdna1`, sempre redefinir `$env:VICTORY_CACHE_DIR = "D:\victory-data\cache-rdna1"` antes de rodar.

---

## 3. Mapa das pastas em `D:\`

| Caminho | Tecnologia / remotes | Estado (`2026-11-25`) | Papel |
|---|---|---|---|
| `<game dir>` | pacote do jogo (Xbox Series), 46 itens | somente leitura | `game_dir` de todos os ports; nunca alterar nem copiar para repos |
| `D:\victory` | VIctory; `origin` `<owner>/victory`, `upstream` `Marvisak/VIctory` | `main` em `f3578e3` (sync externo; antes `67e8ae1` / `940d32f`) | **Manter limpo, não editar** |
| `D:\victory-mesh` | worktree de `D:\victory`, branch `pr/mesh-compute-fallback` | `3a6c7d0` (`[ahead 29]`); untracked `NOTAS-SESSAO.md`; `target\release\victory.exe` (7.241.216 B) | Referência / plano B (Rota 1) |
| `D:\victory-mesh-backup` | cópia completa sobre `4cdbb15` | patches `1A + 2A-1 + 2B + S1` + `target\` | Backup pré-G1 |
| `D:\victory-mesh-backup-g1` | snapshot sobre `4cdbb15` | `tree\`, `dirty-vs-4cdbb15.patch`, `texture_budget.rs`, `victory.toml` | Backup com G1 e telemetria 2B |
| `D:\victory-fx-mesh` | clone de `fxceless/victory-fork`; remotes `edubertozzi`, `upstream` | branch `pr/fx-mesh-compute-fallback` em `5463c96`; `victory.toml` com `cache_dir = D:\victory-data\cache-fx`; exe 7.920.640 B | Rota 2 (encerrada, substituída por `victory-rdna1`) |
| `D:\victory-rdna1` | `origin` `<owner>/victory-rdna1` (privado); remotes `fxceless`, `edubertozzi`, `abdellah`, `belobug`, `upstream` | branch `rdna1` em `072a5ce` + mudanças locais M3 | **Arquivada / referência histórica** (`2026-11-27`) |
| `D:\victory-belobug` | clone de `Belobug/VIctory-Belobug-AMD` (`a-publier` @ `4eb6cfd`, 607 commits à frente de `0b0074e`) | branch `rdna1` em **`8082e90`** (5 commits locais sem push); `release` e `diag` compilados | **Frente ativa** (desde `2026-11-27`) |
| `D:\victory-data` | — | `cache\`, `cache-fx\`, `cache-rdna1\`, `cache-belobug\`, `capture-rdna1\`, `data\`, logs `run*.log` | Caches, saves, logs e capturas, fora dos repos |
| `D:\xcl` | Rust/D3D12 (XCL); `origin` `<owner>/xcl`, `upstream` `ivall/xcl` (upstream oficial mudou para `xcl-dev/xcl`) | `main` em `e1d84b7` (`2026-11-25`, antes `0829441`); `D:\xcl-data` vazio; sem `.toml` nem exe | Linha alternativa, não testada aqui |
| `D:\the title\the title` | C/C++ + Python (port Vulkan); `origin` `<owner>/the title`, `upstream` `<project>/the title` (`AGENTS.md` cita `ItsNotRexed/the title`) | `main` em `2d53a8055`; `.gitignore` local modificado (ignora `pc_specs.md`) | Linha alternativa; precisa de Python |
| `D:\projeto-contexto` | fora de qualquer repo | `AGENTS.md` + este arquivo + `ERROS.md` | Contexto entre sessões e registro de erros |

---

## 4. Linha do tempo resumida

| Quando | Onde | O que aconteceu |
|---|---|---|
| até `2026-11-24` | `victory-mesh` sobre `4cdbb15` | Patches locais 1A, 2A-1, 2B, S1, G1; runs `run.log` … `run-x-tex2g.log`; G1 provou ser má ideia |
| `2026-11-24` | `victory-mesh` → `3a6c7d0` | Merge de `70564ae` (Marvisak) com `31568ce` (EduBertozzi); `run-merged.log`: 0 recusas de shader, mas OOM por 8,5 GB de texturas antecipadas |
| `2026-11-24` noite | `victory-fx-mesh` → `5463c96` | Rota 2: `fxceless/victory-fork` (texturas lazy + eviction) + 5 PRs + mesh fallback |
| `2026-11-25` madrugada | `victory-fx-mesh` | 3 runs: `run-fx-mesh.log`, `run-fx-mesh-optB.log`, `run-fx-mesh-ss.log`; OOM de 32 MiB por `mesh_scratch`; FSR4 derrubou o device no S |
| `2026-11-25` manhã | `victory-rdna1` → `d5fed3c` | Nova base `fxceless 0b0074e` + mesh fallback + PR #3 do Abdellah + Lotes A/B + 2B + S1 |
| `2026-11-25` ~11h–12h | `victory-rdna1` | Runs `run-rdna1-x.log`, `run-rdna1-ss.log`, `run-rdna1-ss-capture.log` (diag) |
| `2026-11-25` tarde | análise | FSPX = principal causa da tela preta; hipótese do 2º plano de Present no S; log dos planos escrito (`queue.rs`, `resource.rs`, não commitado) |
| `2026-11-25` noite | `victory-rdna1` | `run-planes-ss.log`: confirmou `planes=2` no Series S (`1920x1080 f28` + 2º plano), crash final `0xc0000005` (`+0x23cf683`); novo run no **Series X** (loading ok 30 fps → branco → `"Nine Months Later"` + legendas → preto + áudio travando → prólogo → crash por OOM; log ainda não analisado) |
| `2026-11-26`–`27` | `victory-rdna1` → `072a5ce` | E1–E15b + M1 (`d61dcad` F1+F2, `d41d14c` F3, `mesh_chunks` ~509 MiB) + M2 (`bb74b83` ERR-018, `590146f` `VICTORY_DUMP_AROUND`) + M3 (`072a5ce` + E17/ERR-023–027): cena 720p/HDR saiu do preto para cinza uniforme |
| `2026-11-27` tarde | **`victory-belobug` → `92f5ef2`** | **Fase 5 (nova frente ativa):** port desacoplado RDNA1 em 3 commits (`e5d1179`, `c6bff4d`, `92f5ef2`) sobre `Belobug/a-publier` (`4eb6cfd`); **`run-belobug-rdna1-ss-2.log` obteve a primeira imagem 3D real in-game na RX 5600 XT** (ver §9.8) |
| `2026-11-27` noite | **`victory-belobug` → `8082e90`** | **B2a (Barycentrics) + triagem RAM/VRAM:** commits `9f48026` e `8082e90` reduziram recusas `265–301 → 39` (`3+36`) e PS únicos `207 → 28`; `VICTORY_AMBIENT=1` clareou paredes da cela; prioridade reordenada para **1º RAM/VRAM (B3) → 2º completude de shaders/D3D12/visual (B2b) → 3º FPS (B4)** |

---

## 5. Fase 1: `victory-mesh` sobre `4cdbb15`

**Base:** branch `EduBertozzi/VIctory` `pr/mesh-compute-fallback` em `4cdbb15` (sobre `ffe310e`).

**Baseline verificado:**
- `cargo test --workspace`: 357 passed, 0 failed, 6 ignored.
- `cargo test -p victory-shader mesh_compute_tests -- --nocapture`: 4 passed (fallback batendo com WARP na RX 5600 XT).
- Censo/tradução offline do pacote: 9282 mesh programs (128 threads, wave64); 8726 traduzidos como mesh e como compute; 12231/12231 VS+PS e 1441/1441 CS criaram pipeline no driver.

**Patches locais** (guardados em `D:\victory-mesh-backup-g1\dirty-vs-4cdbb15.patch`, 15 arquivos + `texture_budget.rs`):
- **1A** — duas root signatures no `MeshFallback`: `host root signature refused` caiu de 22 para 0 e as pipelines `mesh + pixel` passaram a ser criadas via compute fallback.
- **2A-1** — pool compartilhado de `MeshScratch` no `Host` (devolução do buffer no `reset()` + reuso no offset 0 dentro da mesma lista; sem log próprio isolado antes da G1, acabou retendo muitos buffers livres nos runs posteriores até limitar/podar).
- **2B** — telemetria no OOM: `IDXGIAdapter3::QueryVideoMemoryInfo`, `K32GetProcessMemoryInfo`, `GlobalMemoryStatusEx` e uso por pool (`textures`, `mesh_scratch`, `list_scratch`, `loose`, `shadow`).
- **S1** — formato `67` (`R9G9B9E5`) promovido a `R16G16B16A16_FLOAT` em texturas graváveis: `0` `no host texture` no Series S.
- **G1** — `crates/victory-gpu/src/texture_budget.rs` com orçamento fixo (config `[gpu] texture_budget_mib`, `commit_reserve_mib`; env `VICTORY_TEXTURE_BUDGET_MIB`, `VICTORY_COMMIT_RESERVE_MIB`).

**Runs (logs em `D:\victory-data\`):**
- `run.log` — primeiro teste base pré-correções (`0x8007000E` no mundo + `22× host root signature refused` em `mesh + pixel` que motivaram 1A, 2A-1 e 2B).
- `run-series-s.log` — o menu inicial espera o botão **A**; apertando A entra no mundo. Series S recusava **290 shaders** (62 no Series X); 30 fps no loading, 0 OOM.
- `run-fix.log`, `run-x-warm.log`, `run-x-tex2g.log` — **0 TDR/driver hang**. Com cache quente (`hits=939`, `misses=0`, fila `being made` zerada) ainda se descartavam ~1.000–2.800 draws por intervalo pelos ~60 shaders recusados: **cache frio não era a causa da tela preta**.

**Lição da G1 (descartada):** recusar texturas novas ao bater um teto fixo (2 GB em `run-x-tex2g.log`) apagou até a arte do loading, e sem podar os outros pools o OOM continuou: `mesh_scratch` chegou a 148 buffers / 2,5 GB, `list_scratch` 1,6 GB e `loose` 2,1 GB, com `E_OUTOFMEMORY` em `list.Close()` após 2–4,5 min no mundo.

---

## 6. Fase 2: merge `3a6c7d0` em `victory-mesh`

**Entradas do merge (`2026-11-24`):**
- `EduBertozzi` `pr/mesh-compute-fallback` em **`31568ce`**: `4e73e71` (spaces 8/9 no compute fallback), `9398d08` (`mesh_scratch` com teto/reuso 1→64 MiB), `48e4b88`/`3e58839`/`13d3718` (inicialização completa dos primitive records), `31568ce` (skip da comparação mesh).
- `Marvisak/VIctory` `main` em **`70564ae`**: `bindless.rs`, `memory.rs`, `twin.rs`, `texture::Staging`, `resource::MEMORY`, `Prebuild`, `shader_cache` com `VSHE`/`VMFE` e centenas de correções de shader.

**Ajustes de compatibilidade no merge:**
- `victory-shader/src/emit/shader.rs`: `MESH_OUT_SPACE = 3` (evita colisão com `MEMORY_SPACE = 2`); `root_uav_handle`, `memory_handle`, `view_addresses_handle`, `memory_dirty_handle` com `+ self.space_shift()`.
- `victory-shader/src/emit/host.rs` e `victory-gpu/src/pipeline/host.rs`: parâmetros de `MEMORY_SPACE` deslocados por `shift`; `rectangles: false` no `HostPipeline` do fallback.
- `victory-gpu/src/draw.rs`: `roots` → `root_memories` em `bind_as`; fallback gráfico com `&p.stages[1..]`; `dispatch_mesh` com `dropped(list, self.pipeline, "mesh")`.
- `victory-shader/src/emit/mod.rs`: `translate_mesh_as_compute` com `crate::range::build` e fallback `FourCC::ACCC`.
- `victory-gpu/src/shader_cache.rs`: `MESH_FALLBACK` com `(Result<MeshFallback, String>, bool)` e cache de recusas (`VMFE`).

**Verificações:** `cargo check --workspace --all-targets` e `--features diagnostics` OK; `mesh_compute_tests` 6 passed / 1 ignored; `victory-gpu --lib mesh_indirect` 4 passed; `cargo test --workspace --no-fail-fast` 494 passed / 1 failed (`fspx_programs_run_with_the_hardwares_dot_products`, bug RDNA1 conhecido `#1782`) / 8 ignored; `cargo xtask policy` 179 files ok; `cargo build --release -p victory` OK.

**Run `run-merged.log`:** 271 mesh shaders traduzidos como compute; **0 recusas** de shader, mesh-as-compute, root signature e pipeline; 0 draws descartados nos 29 intervalos; chegou a 16,7 fps (`frame=4127`, 11 draws/frame). **Crash OOM** (`0x8007000E` em `list.Close()`): `host textures: 3062 (8552 MB, 433 MB of them used by lists)` — mais de 8 GB de texturas criadas antecipadamente em `hand_out_resource` e nunca usadas; `459` `no host texture`, `11.410` `no shared buffer (size=4194304)`.

**Opção A (desenhada, não aplicada):** criação lazy em `Resource` (~20 pontos em `resource.rs`, `list.rs`, `draw.rs`, `host.rs`, `bindless.rs`, `texture.rs`, `queue.rs`, `external.rs`) + despejo LRU de texturas read-only. **Descartada** porque o `fxceless/victory-fork` já tinha isso pronto → Rota 2.

---

## 7. Fase 3: Rota 2 em `victory-fx-mesh`

**Por que:** em vez de reescrever lazy + LRU, unir o fork do `fxceless` (que já renderizava abertura e prólogo numa RTX 4070 12 GB a 2–4 fps) com o `mesh-compute-fallback`, que ele não tinha (`mesh_indirect` não existia lá e `pipeline/host.rs` exigia `host.mesh_shaders()`).

**Composição de `5463c96`:**
- `fxceless/victory-fork` `c96b4f2`: texturas lazy (`Hosted`, `lazy()`, `hosted()`, `host_waits()`), `let_go_idle` com timers sob pressão de memória (`3bff182`), `VICTORY_TEXTURE_ROOM_PERCENT`, `DepthBoundsTest` (#82), clamp AMD do descriptor heap (`31714de`: `probe_view_limit()`, slot nulo no fim do `HostHeap`, `v_permlane16_b32`/`v_permlanex16_b32`), re-verificação de texturas indexadas (`a803c87`), `VICTORY_RELAY=2` padrão, `VICTORY_WIDE_BACK`, `VICTORY_CARD_BUFFERS_MB=1024`, `VICTORY_LATE_WAIT_LISTS=256`, `VICTORY_EARLY_TEXTURES_MS=12`, deduplicação de `PLACED_TEXTURES`, prewarm `d279e69`.
- PRs cherry-picked: **#452** `fe12854` (AMD `getDimensions` com heap handles `nonUniformIndex`), **#502** `e677b78` (`placed_desc_key`, filler words), **#507** `9d640fe` (`VICTORY_TEXTURE_BUDGET_MB` dentro do budget DXGI), **#432** `cbc8c7b` (`evict_placed_in` no `watch.rs`), **#481** `1d8d823` (leak `Arc<Shadow>`, OOB table drops, `hit_window`).
- `edubertozzi/pr/mesh-compute-fallback` `31568ce`, ancestral comum `ffe310eb`; 9 arquivos em conflito resolvidos (`main.rs`, `draw.rs`, `host.rs`, `lib.rs`, `shader_cache.rs`, `emit/host.rs`, `lower.rs`, `emit/mod.rs`, `emit/shader.rs`). No fxceless `USER_DATA_SPACE = 0`, `SAMPLER_SPACE = 0`, `ROOT_CBV_SPACE = 1` (sem `MEMORY_SPACE`), então `MESH_OUT_SPACE = 2` + `MESH_COMPUTE_SPACES = 8` couberam sem colisão.

**Verificações:** `cargo xtask policy` 174 files ok; `cargo check` (normal e diagnostics) OK; `mesh_compute_tests` 6 passed / 1 ignored; `victory-gpu --lib -- --test-threads=1` 125 passed / 1 ignored; `victory.exe run` sem `--execute`: 0 imports faltando.

### Runs

**`run-fx-mesh.log` (Series X, 4K, cache frio, sem tuning):**
- Loading travando a 0,1–2,6 fps; `texture refreshes` de 584 ms até 2.389,9 ms num frame, parado em `waiting for title memory to hold still` (causa: `VICTORY_EARLY_TEXTURES_MS=12` bloqueando no lock `title_memory_reading`).
- 21.507 texturas (2.663 MB) no loading, 90 % do budget DXGI.
- Entrada na cena: tela preta (pipelines ainda sendo criadas, 7.761 e 1.410 draws descartados); ao começar o `indirect_mesh_fallback`, **598× `no shader-writable buffer size=33554432`** → crash `no host list for a state prelude (0x8007000E)`.

**`run-fx-mesh-optB.log` (Series X + “Opção B”):** `VICTORY_CACHE_DIR=D:\victory-data\cache-fx`, `VICTORY_DISPLAY_MODE=1920x1080`, `VICTORY_TEXTURE_NO_WAIT=1`, `VICTORY_EARLY_TEXTURES_MS=0`, `VICTORY_TEXTURE_BUDGET_MB=1536`, `VICTORY_TEXTURE_ROOM_PERCENT=80`, `VICTORY_CARD_BUFFERS_MB=512`, `VICTORY_LATE_WAIT_LISTS=64`.
- Loading destravado: **30 fps** cravados, 0 ms esperando `title_memory_reading`.
- Gameplay: `indirect mesh` 4.193 → 13.283 grupos/frame (maior dispatch único 832 grupos ≈ 25 MiB), 5.010 → 8.429 draws/frame, ~3 frames lentos **sem imagem** e crash com **1.384× `no shader-writable buffer size=33554432`** → `a host command list did not close`.
- Sem imagem porque ainda havia 443–760 pipelines sendo criadas e `textures picked by index` travou em 919 MB com o `mesh_scratch` ocupando a VRAM. Avisos: 1 `host mesh fallback pipeline refused (0x80070057)`, 1 `host pipeline refused`, 1 compute não traduzido (`16-bit wave sum`).

**`run-fx-mesh-ss.log` (`--console series-s`, sem as env vars da Opção B):** após recusar `amd_fidelityfx_upscaler_xbox.dll` por policy, `FFX FSR4 ACO: DeserializeComputePipelineStateX FAILED hr=0x80004001` nos passes do FSR4, compute shaders com `malformed shader: no DXIL part` e **`host GPU device removed (0x887A0001)`**.

### Diagnóstico do OOM de 32 MiB (`victory-fx-mesh`)
1. `mesh_indirect.rs:32` `BYTES = 32 << 20`: cada `indirect_mesh_fallback` (`draw.rs:2137`) pede ~32 MiB em `ScratchPool::Data`; `Pool::region` (`host.rs:1680-1694`) arredonda com `next_power_of_two()` → buffer `DEFAULT` privado de 33.554.432 B por `HostList` (ou 63 MiB).
2. `list.rs:225` retém até 128 `HostList`s em `IDLE` (`IDLE_MOST = (128, 256 << 20)` conta só o scratch de upload, **não** o `mesh_scratch`), além das listas em voo (`VICTORY_LATE_WAIT_LISTS`).
3. `HostList::reset` (`host.rs:4652-4657`) só zera `used` do `mesh_scratch`, nunca devolve os chunks (o scratch normal devolve via `give_chunks` para o `SPARE`, `SPARE_MOST = 128 MiB`).

Plano proposto na época: pool global `MESH_SPARE` + `VICTORY_MESH_INDIRECT_MB`. **Não aplicado:** a frente mudou para `victory-rdna1`, cuja base (PR #3 do Abdellah) já trazia `FREE_CHUNKS` / `VICTORY_MESH_FREE_MB`.

---

## 8. Fase 4: `victory-rdna1` (arquivada em `2026-11-27`)

**Repositório:** `D:\victory-rdna1`, `origin` `<owner>/victory-rdna1` (privado), branch `rdna1`.

**Commits (do mais novo):**
| Commit | Conteúdo |
|---|---|
| `d5fed3c` | Step 4: telemetria de memória instantânea no OOM (**2B**) e verificação da promoção `R9G9B9E5` (**S1**, formato `67 → 10`) |
| `5a010c7` | **Lote B**: helper lanes de pixel (quad/firstlane), `VICTORY_AMBIENT`, early depth, proteção contra o compilador AMD e sobrevivência a crashes |
| `24bb9ae` | **Lote A**: estabilidade, correção de blend inteiro, barriers estritas, FSR4 FSPX/ACCC, screen workers, placed heaps |
| `8145b66` | Merge do `mesh-compute-fallback` + PR #3 (`Abdellah-Khanani:fallback-rdna1-fixes`: scratch compartilhado RDNA1 + compute root, `VICTORY_MESH_FREE_MB=128`) sobre `fxceless` `0b0074e` |
| `0b0074e` … | base `fxceless/victory-fork` (cópias in-place, threads nos núcleos rápidos, draw windows, frame log, card meter, driver watch etc.) |

**Executáveis (firewall Inbound + Outbound bloqueado, confirmado em `2026-11-25`):**
- `D:\victory-rdna1\target\release\victory.exe` (8.506.880 B após rebuild de `2026-11-25 19:16`; antes 8.510.976 B)
- `D:\victory-rdna1\target\diag\victory.exe` (9.972.224 B)

`victory.toml`: `game_dir = <game dir>`, `cache_dir = D:\victory-data\cache-rdna1`, `data_dir = D:\victory-data\data`.

### Runs em `d5fed3c`

**Series X — `run-rdna1-x.log`:**
- ~2 min de gameplay (`14:24:45 → 14:26:43`), até 4.835 draws/frame, 314 mesh shaders como compute, 452 `host mesh pipeline`s.
- OOM com a telemetria 2B: `vram=8305.1/4666.8MiB … mesh_chunks=2800.0MiB ro_textures=1498.4MiB(7548) card_buffers=384.0MiB(32) sys_ram_avail=168.8/16275.4MiB`.
- Causa do `mesh_chunks`: `host.rs:1939` `RELEASE_DELAY = 128` resets na fila `RELEASING` + 48 MiB por lista (32 MiB Data + 16 MiB Commands), ~55 lotes mortos em VRAM mesmo com `VICTORY_MESH_FREE_MB=128`.
- **Tela preta** na gameplay 3D: 758 compute shaders falhando (371 `an FSPX resource of an unknown root type`, 167 `descriptor neither loaded nor built`, 135 `descriptor changed after loading`), 16.384+ chamadas a `slot=0x1c8`, 2 `host pipeline refused`, 3 `host mesh fallback pipeline refused`. Loadings, telas estáticas e legendas aparecem (confirmado pelo usuário).

**Series S — `run-rdna1-ss.log`:**
- `FFX FSR4 ACO: compute PSO created via ACO ('ACCC')` **eliminou o `device removed (0x887A0001)`** da Rota 2.
- ~12 min sem OOM (2,1–4,1 fps, 840–8.505 draws/frame, 0–14 grupos/frame de `indirect mesh`).
- No frame 4013–4014 apareceu “Nine Months Later...” e uma tela branca; na transição bateu `memory.load_percent=99` (6.828 MB VRAM, 6.302 MB shared, 109 MB livres) e o título fechou via Breakpad às `14:39:34`.
- 798 computes falhando (395 FSPX, 172 `neither loaded nor built`, 158 `changed after loading`); `frame=2048` com `dispatches=1023 dispatched=0`.

**Series S com captura (build `diag`) — `run-rdna1-ss-capture.log` + `D:\victory-data\capture-rdna1\`:**
- Passou por “NINE MONTHS AGO” (`frame-6358.png`, maxRGB 252), “PROLOGUE”, gameplay com áudio e 5.554–6.505 draws/frame, até `frame-7214.png` (`black_frames=497`).
- Caiu às `12:01:35 BRT` com `DXGI_ERROR_DEVICE_RESET (0x887A0007)` (`submissions started 51808 finished 51804`) após 35 avisos de OOM com `mesh_chunks` 3.024–3.088 MiB.
- `frame-6356-ops.txt` / `frame-6380-ops.txt`: G-buffer 1280x720 roda (2.020+ draws, 6.150 `indirect mesh`, 852 `mesh`, 1.279 `dispatch`); `frame-6380.png` (maxRGB 2,2,2) mostra só o dithering do blit final (`pixel <hash> → 1920x1080 f28`) sobre HDR preto.
- Computes mais dropados: `<hash>` (153–180×/frame, FSPX), `<hash>` (58,5×, `s_pack_ll_b32_b16`), `<hash>`, `<hash>`, `<hash>`, `<hash>`, `<hash>` (FSPX), `<hash>` (22,5×, `s_pack_ll_b32_b16`), `<hash>` (18,5×, `address with two computed terms`).

> Observação de política: hashes de shader e números de captura ficam **só aqui e nos logs**, nunca em arquivos versionados.

---

## 9. Análise de 2026-11-25 à tarde

### Achados
1. **Leitura de logs:** os logs são UTF-16LE; no Git Bash usar `iconv -f UTF-16LE -t UTF-8`. Sem Python, a análise de PNG foi feita com PowerShell + `System.Drawing`. Nos `-ops.txt` das capturas aparecem linhas `DROPPED compute <hash>`; cruzando com `hash=`/`error=` do log, **todas as 1023 falhas foram mapeadas**.
2. **Frame 6380 (Series S), dispatches perdidos por causa:**
   | Causa | Dispatches/frame | Shaders |
   |---|---|---|
   | FSPX `unknown root type` | 1220 | 176 (512 únicos no run) |
   | `descriptor changed after loading` | 352 | 147 |
   | `descriptor neither loaded nor built` | 326 | 154 |
   | `address with two computed terms` | 124 | — |
   | `s_pack_ll_b32_b16` | 9 | — |

   Nenhum compute bem-sucedido escreve num alvo 1920x1080 → o upscale 720p→1080p e/ou a iluminação estão entre os dropados. FSPX = partes ACCC compiladas pelo ACO, usadas pelo título em muitos computes (não só no FSR4). `fspx_program` (`crates/victory-shader/src/native.rs:535-541`) rejeita `Constants(0)`, `ResourceHeap(5)` e `SamplerHeap(6)`. **Correção da prioridade anterior:** `s_pack_ll_b32_b16` pesa pouco; FSPX é o principal.
3. **Series X:** tela preta também na gameplay 3D, mas loadings, telas estáticas e legendas aparecem. Log do X: 371 FSPX, 758 não traduzidos, nenhuma linha ACCC. Conclusão: a tela preta 3D é da cadeia de compute nos dois perfis, não do perfil de console.
4. **Series S, menus/loadings pretos** (capturas 1–6355 todas pretas, depois flashes brancos/cinza). Hipótese não confirmada: `present_now` (`queue.rs`) mostra só `planes[0].resources[0]`; no S a swapchain é 1920x1080 e a UI do menu é desenhada num alvo 3840x2160 f28 separado (`0x1f3650d9ce0`) que ninguém lê — provavelmente um 2º plano de Present ignorado. No X a swapchain já é 3840x2160.
5. **`mesh_chunks`** ≈ 60 listas × 48 MiB (32 MiB Data + 16 MiB Commands por `indirect_mesh_fallback`). Listas em voo (`VICTORY_LATE_WAIT_LISTS=32`) seguram os chunks até a submissão terminar, e `RELEASING` segura 128 resets. Plano: `VICTORY_MESH_INDIRECT_MB` (testar 8), chunk de 4 MiB para Commands, liberação marcada pela fence (em vez de `RELEASE_DELAY`), `Drop` do `MeshScratch` pela mesma fila e telemetria separada. Teste rápido sem código: `VICTORY_LATE_WAIT_LISTS=8`.
6. **`slot=0x1c8`** é criação de PSO gráfico (não compute): não é o que zera o HDR.

### Mudança não commitada (log dos planos do Present)
- `crates/victory-gpu/src/queue.rs`: nova `fn log_planes`, chamada no início de `present_now`. Loga `planes`, `count`, endereço/tamanho/formato dos recursos do primeiro plano e 32 palavras brutas de `plane_parameters` (lidas com `read_into`). Loga nos 8 primeiros frames e quando o conteúdo muda, até 256 linhas. Mensagem: `present planes (only the first plane's first resource is shown)`.
- `crates/victory-gpu/src/resource.rs`: nova `title_size()` (largura, altura, formato do recurso do título, sem criar nada no host).
- Verificado: `cargo check` (release e `--features diagnostics`) OK; clippy sem avisos novos; 194 testes de `victory-gpu --lib` passaram (uma 1ª execução teve falha que não se repetiu).
- **Runs já feitos sobre essa mudança (`2026-11-25` noite):**
  - **Series S (`run-planes-ss.log`, `2026-11-25 19:25`, 41.473 linhas):** capturou **8 linhas `present planes`**, **confirmando `planes=2`** (`count=1`, `resources=["0x20106b61120 1920x1080 f28"]`; no `raw` aparecem dois blocos de 9 `u64`s repetidos, com o 2º plano apontando para `7fff040e0df8`). Terminou com `0xc0000005` (`+0x23cf683`, `memory.load_percent: 97`).
  - **Series X (novo run visual observado pelo usuário, `2026-11-25 19:39`; log ainda não analisado):** loadings com personagens e imagens normais a 30 fps → ao entrar no mundo aparece tela branca que vai acinzentando, exibe `"Nine Months Later"` e legendas (diferente do S) → fica preta só com legendas e áudio dando travadas → chega a carregar o prólogo e pouco depois crasha por OOM.

### 9.1. PR #211 do VIctory (compor planos do `PresentX`) vs. a `rdna1` (`2026-11-25` noite)

**Fonte:** `Marvisak/VIctory` PR `#211` "GPU: composite multiple PresentX planes (fixes Series S black UI/menus)" — `closed`, **não mergeado**; funcionamento confirmado no issue `Marvisak#904` (RTX 5060 Laptop, Series S: com o #211 menus e loading saem corretos, antes eram PNGs 100% pretos; o mundo continua preto por outras causas). Diff salvo em `D:\victory-data\pr211.diff` (741 linhas, só `host.rs` e `queue.rs`). GPL-3.0, mesma família do `victory-rdna1`; código D3D12 puro, sem dados do jogo.

**O que o PR faz:**
- `queue.rs`: `Plane` com `_rest: [u64; 6]` (stride `0x48`, `assert!` de tamanho); `present` percorre até 8 planos e chama `host.present(&[(tex, state)], frame)`; restaura o estado de cada recurso.
- `host.rs`: `present(planes: &[(&ID3D12Resource, u32)], frame)` + `present_with_compositor(...)`; 1 plano = `CopyResource` de antes; ≥2 = swapchain no maior `(w,h)` + `Compositor` (HLSL `vs_5_1`/`ps_5_1` via `D3DCompile`, root signature com 1 SRV + sampler estático linear, 2 PSOs: opaco e overlay `ONE`/`INV_SRC_ALPHA`, heaps RTV/SRV com 8 slots); `Presenter.compositor: Option<Compositor>`; testes `present_compositor_builds_both_pipeline_states` e `present_plane_tests` (pixel esperado `[127,0,128,255]`).

**Comparação com a `rdna1` (`d5fed3c` + mudança não commitada):**

| Ponto | PR #211 (base: `main` do VIctory) | `rdna1` |
|---|---|---|
| `Plane` | 72 B (`0x48`), `_rest: [u64; 6]` | **24 B** (`queue.rs:849`: `token`, `count`, `resources`) → `plane_parameters[1]` apontaria para o lugar errado; `log_planes` já usa `STRIDE = 72` à mão |
| Fn `present` do host | `present(&[(tex,state)], frame)` → `present_with_compositor` | `Host::present(&self, texture, state, frame)` (`host.rs:7937`) → `present_now` (`host.rs:7944`) com `framelog::add(PresentShowUs)` |
| Estrutura `Presenter` | sem `ahead` | tem `ahead: Vec<(HostList, u64)>` (apresentações enviadas à frente, `late_free_present`), `settle_now(WHY_SYNC)` no `ResizeBuffers`, `execute_own`, `read_now` (captura/lista) |
| Chamadores de `host.present` | 1 (`present`) | **2**: `queue.rs:1216` (`present`) e `queue.rs:635` (`Held::Present(texture, state, frame)`, via `present_behind`/`send_behind`, `queue.rs:46-145`, `1128`) |
| `D3DCompile`/`Fxc` | adiciona a feature | já há `Fxc` no `Cargo.toml:33` e `D3DCompile` em `host.rs:1010/4041/4099` |
| `capture` / `blinks` | lê o backbuffer composto | `capture::read_back(&device, list, texture)`, `probe`, `blinks(frame, resource, state, shown)` leem o recurso do **plano 0** |
| `host.rs` | ~2450 linhas | **9227 linhas** |

**Conclusão:** o diff **não aplica por `git apply`** (offsets de linhas ~+5.500 em `host.rs`, assinatura de `present` mudada, 2 chamadores, `Held::Present` guarda uma tupla `(ID3D12Resource, u32, u64)` de **um** plano). É um **porte manual**. Reaproveitar do PR: o `Compositor` (autocontido), a lógica de swapchain no maior tamanho, o blend, o assert e os testes. Adaptar: `present_now` (barreiras, slot `ahead`, `read_now`), `Held::Present` (precisaria carregar a lista de planos), e `capture`/`blinks`.

**Riscos:** (1) `Held::Present` com múltiplos planos; (2) `ResizeBuffers` ao mudar o maior tamanho (1080p → 4K) com apresentações à frente; (3) falha do compositor deve manter o caminho de plano único funcionando (o PR testa isso); (4) o compositor só cobre menus/loadings do Series S, **não** a tela preta 3D (FSPX).

### 9.2. Planos do Present: layout medido, B1 + B2 e resultado (`2026-11-25` noite)

**Layout medido** (`run-planes2-ss.log`, `log_planes` lendo todos os planos a cada 72 bytes):

| Campo (`struct Plane`, 0x48 B) | Series S, plano 0 | Series S, plano 1 |
|---|---|---|
| `token` (u64) | número do frame | igual |
| `count` (u32) | 1 | 1 |
| `resources` → `resources[0]` | 1920x1080 f28 (alterna entre 2 buffers) | **3840x2160 f28 (UI)** (alterna entre 2) |
| `rects` (ponteiro, u32s) | origem `[0,0,1920,1080]` → destino `[0,0,3840,2160]` | origem `[0,0,3840,2160]` |
| `output` (ponteiro, igual nos dois) | floats `1.0, 1.0`, …, `1920, 1080` | igual |
| `_rest` (4 × u64) | zeros | zeros |

No Series X o título manda **1 plano** 3840x2160 (o jogo junta UI e cena sozinho). Por isso, antes da composição, o X mostrava loadings, telas estáticas e legendas, e o S ficava todo preto. Saída correta do S = 4K: o jogo esticado e a UI por cima com alpha.

**B1 (feito nesta sessão):** `struct Plane` com 0x48 bytes + `const _: () = assert!(size_of::<Plane>() == 0x48)`, com os campos `rects` e `output` documentados; `log_planes` lê pela struct (`plane_parameters.wrapping_add(i)`, via `read_into` do kernel).

**B2 (feito por uma sessão paralela, Opus/high, escolhido pela skill `escolha-modelo-effort`):** porte manual do PR #211.
- `queue.rs`: `shown_planes()` junta até 8 planos (`resources[0]` de cada, sem repetir); estado COPY_SOURCE com 1 plano e PIXEL_SHADER_RESOURCE com vários; `present_now`/`send_behind` usam essa função; `Held::Present(Vec<(ID3D12Resource, u32)>, u64)`.
- `host.rs`: `Host::present(&[(&ID3D12Resource, u32)], frame)`. Com 1 plano, o caminho é idêntico ao anterior. Com ≥2: swapchain no maior `(w,h)` e `Compositor` (triângulo de tela cheia, `vs_5_1`/`ps_5_1` pela `compile()` do crate, plano 0 opaco esticado + demais com blend premultiplicado, direto no back buffer). Funciona com `ahead`/`execute_own`: os descritores SRV ficam num anel de 64 apresentações × 8 planos.
- Segurança: `VICTORY_COMPOSE_PLANES=0` desliga; se o compositor falhar ao ser criado, avisa uma vez (`no compositor for presents of several planes…`) e mostra só o plano 0; plano que não pode ser composto (formato/amostras) fica de fora com aviso.
- Captura/probe (diagnostics): lê o back buffer composto com mais de 1 plano.
- Desvios do PR: root signature dentro do shader (como o `PlanePass` do repo); RTV do anel `Host::rtv`; falha do compositor não é tentada de novo a cada frame; retângulos do título ignorados (tudo esticado para a saída inteira); testes do PR com janela/swapchain não portados. Teste novo: `compositor_blends_later_planes_over_the_first_stretched` (pixel ≈ `[127,0,128,255]`, passou na RX 5600 XT).
- Validação: clippy sem avisos novos, 195 testes de `victory-gpu --lib -- --test-threads=1` (o `indirect::tests::warp_budget_saturates_without_wraparound_and_preserves_draw_fields` é **instável e já falhava antes**: confirmado com `git stash`), `cargo build --release -p victory`, `cargo xtask policy` (186 arquivos OK). **Commitado em `fb5b9a7`** na branch `rdna1` (só local, sem push).

**Resultado (`run-compose-ss.log`, Series S, `2026-11-25 20:44`):**
- Log: `a compositor for presents of several planes format=28` → `composed into one back buffer … frame=1 planes=["1920x1080 f28", "3840x2160 f28"] width=3840 height=2160` → `presenting to a window width=3840 height=2160`. **Nenhum** `made again for another size` (a swapchain nunca alternou de tamanho), 0 OOM, 0 device removed, 30 fps, até `frame=8192`.
- Tela: ✅ **menu de pausa (VI, Mapa/Jogo/Loja/Ajuda/Estúdio de fotos/Configurações, "PRÓLOGO"), loadings e legendas aparecem**. ❌ A gameplay 3D continua preta (515 FSPX `unknown root type`, 1018 shaders não traduzidos neste run).

### 9.3. Etapa (c): quem deveria escrever o HDR 1080p (`2026-11-25` noite)

**Análise prévia sem código (captura antiga `capture-rdna1\frame-6380-ops.txt`):** cadeia de pós do fim para o começo: blit final `<hash>` ← 1080p f24 ← tonemap `<hash>` ← 1080p f24 ← composição (pixel `<hash>`; no run novo `<hash>`), que lê o **HDR `1920x1080 f10` em `s1+304`**, bloom 960x540/480x270 f26, exposição `5x1 f2` (escrita por UAV pelo compute `<hash>`, que traduz), LUTs 33x33 f10, depth/720p etc. O HDR só recebia 2 draws (`<hash>`, a partir do depth com constantes zeradas, e o indireto `<hash>`) e **nenhuma escrita por UAV** de dispatch bem-sucedido. Os dropados só listavam os endereços das tabelas (`its roots`).

**Mudança (não commitada, só `diagnostics`):** `crates/victory-gpu/src/draw.rs`, nova `list_dropped_views()`, chamada no fim de `list_dropped_roots`: para cada `Root::Table`, percorre 64 slots de 32 B (passo dos `s1+0/+8/+16`), confere `texture::committed(handle, 12)` antes de ler (para no primeiro não-commitado), decodifica com `describe(descriptor::view(..))` e pula os vazios; emite `  its views: <slot>+<dwords>: <desc>; …`. Validação: clippy só com os 3 avisos antigos (o de `draw.rs` mudou de 2708 para 2744), build `diag` OK (`target\diag\victory.exe` 10.024.960 B, mesmo caminho do firewall), 194 passados / 1 falha (o instável `warp_budget_saturates…`), `cargo xtask policy` 186 arquivos OK.

**Runs:** 1º `run-views-ss.log` sem captura — a pasta `capture-views` não existia e a captura **não cria a pasta** (221× `frame not saved … os error 3`); parou no frame 3309 antes da gameplay. 2º run (`2026-11-25 21:19–21:27`, até `frame=5788`): 419 arquivos em `D:\victory-data\capture-views\`, frames do mundo 5054/5058/5082/5132.

**Resultado (frames 5054 e 5082):** HDR = `1920x1080 f10 of 0x1b0b3c65150`. Nas linhas `its views`, ele aparece como **UAV** só em um dispatch; muitos outros o têm como SRV (heap compartilhado).
| Compute dropado | Grupos | Escreve (UAV) | Lê | Erro (log) |
|---|---|---|---|---|
| `<hash>` | 1x1x1 | 1080p f10 `…4d40` + buffer 21 MB | 720p f34 (vetores de movimento?), 720p f19, 720p f10 `…d0b0` (cor), 1080p f10 `…58a0` (histórico), 1080p f28 `…42b0` | `GFX10 code at 0x1698: a descriptor neither loaded nor built` |
| `<hash>` | **60x34x1** | **HDR `…5150`**, histórico `…58a0`, 1080p f28 `…42b0`, buffer | 720p f10 `…d0b0`, `…4d40` | `GFX10 code at 0x170: a descriptor changed after loading` |
- Ambos aparecem 1× por frame em 5054/5058/5082 (não em 5132). `…4d40`, `…58a0` e `…42b0` **não têm nenhum outro escritor** no frame. A cor 720p f10 `…d0b0` é escrita por ~210 draws (G-buffer/iluminação gráfica).
- **Conclusão:** a resolução/upscale 720p→1080p (TAA ou parecido) está nesses dois computes, que caem por **erros de descriptor**, não pelo FSPX. Para a gameplay aparecer, (e) tem prioridade sobre (d). O FSPX (`<hash>`, 6×/frame, etc.) não está nessa cadeia.
- **Armadilha:** as linhas de drop (`list 0x0`) de threads diferentes se intercalam (ex.: em 5082, `DROPPED 64ad8e…` = op 3275, `its roots (60x34x1)` = 3278, `its views` = 3279, com o drop de outro shader em 3276/3277). Parear pelos números de op; se for preciso, pôr o hash na mesma linha.

### 9.4. Etapa (e): erros de descriptor (`2026-11-25` noite)

**Perguntas do usuário antes da etapa (respondidas):**
- `indirect::tests::warp_budget_saturates_without_wraparound_and_preserves_draw_fields` **falha sempre** (6/6 sozinho), não é instável: o shader de clamp do indirect reserva o orçamento (2^27) por grupo de 64 com CAS; entre os 2 grupos a ordem não é garantida e, no WARP desta máquina, o 2º grupo ganha. A asserção de saturação (`indirect.rs:1528`) passa; a que exige `i == 1 || i == 2` (`:1539`) é estrita demais. Erro do teste, não do shader; sem relação com a tela preta. Correção possível: aceitar quaisquer 2 registros mantidos.
- Peso dos não traduzidos (frames 5054/5082 do `capture-views`): 143/258 dispatches compute rodam vs **1174/1024 dropados** (80–97%); FSPX 731/582, `changed` 165/163, `neither` 160/157, `two terms` 41/31, outros 77/91; +127 do construtor de RT (desligado). Os 1.047 não traduzidos do run são todos compute.
- Cache/pré-carregamento funciona (`loaded=2504 made=8`, `0 being made` na gameplay) mas não ajuda: falha de tradução é determinística. Buffers/orçamentos afetam OOM (3 OOM, `mesh_chunks` ~2,7 GB), não a tela preta. 1–3 fps na gameplay do `diag` com captura.

**Shaders salvos:** run release `run-shader-save-ss.log` com `VICTORY_SHADER_SAVE=D:\victory-data\shader-save` → 4.897 `.cdxil` (129 MB). O `shaders.rpf` não é legível offline (0 containers). Os dois do HDR são **ACCC/FSPX** (`DXBC`→`ACCC`→`FSPX`): o FSPX deles passa; caem no `resource::track`. O `victory translate` só lê a parte DXIL ("no DXIL part"), então foi feita uma ferramenta **fora do repo** (`scratchpad\shaderdump`, depende de `victory-shader` por path): desmontagem com valores SSA, `--census` (assinatura das instruções que fazem o descriptor) e `--full` (mesmo pipeline do `translate`: build → track → io::raise → structure → emit).

**Origem dos erros:** `classify` (`resource.rs` ~1123–1205): descriptor aceito se for constante, `Loaded` inteiro de um `s_load_*`, `Built`, `Select`/`Phi` ou cópia por lane; senão `changed after loading` (alguma palavra de `s_load_*`) ou `neither loaded nor built`.

**Censo (todos os shaders salvos):**
- `neither` (199): **≥194** = sampler S# de `image_sample*`/`image_gather4*` montado com `s_movk_i32 0x92` + `s_bfm_b32 2,22` + `s_mov_b64 <literal>` (ou `s_bfm_b64` + `s_mov_b64`); `copy_source` não dobrava `s_bfm_*` nem `s_mov_b64` com literal.
- `changed` (180): **180** = V# carregado e convertido structured→raw: `w1 & 0xc000ffff` (zera stride), `w2 * max(bfe(w1,16,14),1)` (elementos→bytes), `(w3 & 0xcfffffff) | 0x30000000` (`OOB_SELECT`=raw); base intacta; acessos `offen` sem `idxen`. O emissor já usa views raw do host (`lower.rs:10454`).

**Linha de base offline (`--full`):** 2.973 arquivos com DXIL/ACCC, 2.427 programas, **1.924 emitidos**; **compute 565, 62 emitidos**; falhas: 546 FSPX, 199 `neither`, 180 `changed`, 37 `two computed terms`, 22 `image store of some channels`, 11 `typed buffer store…`, 9 `special operand`, 9 `structured buffer of unknown stride`, …

**E1 (não commitado):** `copy_source` em `crates/victory-shader/src/resource.rs`: `s_bfm_b32`/`s_bfm_b64` com operandos constantes (literal ou inteiro inline) viram constante; `s_mov_b64` com literal = (literal, 0), zero-extend como o emissor (`lower.rs:7828`). Testes novos: `samplers_built_from_bit_field_masks_and_wide_literals_are_constant`, `a_64_bit_bit_field_mask_gives_both_dwords` (helper `built_sampler`).
- Offline depois: **1.968 emitidos; compute 106 (antes 62)**; `neither` **199 → 0**. Para onde foram os 199: 44 OK, 39 `two computed terms`, 34 `s_pack_ll_b32_b16`, 26 `changed after loading`, 24 `image store of some channels`, 9 `special operand`, resto ≤5 cada (`s_bfm_b64` no emit: 2).
- `<hash>` agora: `address with two computed terms` em `0x37bc` (`s_load_dwordx8` com base de tabela spilled em VGPR lane + soffset = índice de `s_buffer_load` `<< 5`: bindless). `<hash>`: ainda `changed` (E2).
- Validação: `cargo test -p victory-shader --lib -- --test-threads=1` **229 OK / 4 ignorados**; em paralelo caiu 2 de 3 vezes com `0xc0000005` (testes de GPU; a mudança é só lógica, mas não foi comparado com a base); `cargo clippy -p victory-shader` limpo; `cargo xtask policy` 186 OK.

**E2 (não commitado):** `Tracer::raw_view()` em `crates/victory-shader/src/resource.rs`, chamado no fim de `descriptor()` só quando `classify` devolve `changed after loading` e a instrução é `Fields::Buffer { idxen: false, .. }`. Exige: dword 0 = carga (`loaded`); dword 1 = `s_and_b32(carga.1, m)` com `m & 0xFFFF == 0xFFFF` e `m & 0x3FFF0000 == 0`; dword 2 = `s_mul_i32` com `carga.2` num dos operandos; dword 3 = `s_or_b32(s_and_b32(carga.3, m3), k)` mexendo só nos bits 28–29 (`OOB_SELECT`). Devolve `Source::Loaded` da carga original. Testes: `a_structured_buffer_made_raw_is_the_loaded_buffer`, `a_raw_descriptor_with_another_address_or_an_index_still_fails` (helper `made_raw`).
- Offline depois: **2.038 emitidos; compute 176 (E1: 106; base: 62)**; `changed` 209 → **7**. Dos que saíram: 70 OK, 31 `two computed terms`, 27 `special operand`, 14 `typed buffer store…`, 12 `structured buffer of unknown stride`, 6 cada `v_dot4c_i32_i8` / `image store of some channels` / `whole-wave section step` / `lane mask read as data` / `lane mask holding lanes elsewhere`, resto ≤4.
- Falhas restantes (programas): 546 FSPX, **107 `two computed terms`**, 52 `image store of some channels`, **45 `special operand`**, 41 `s_pack_ll_b32_b16`, 26 `typed buffer store…`, 23 `structured buffer of unknown stride`, 15/13 lane masks, 11 `thread-group info SGPR`, 10 `whole-wave section step`, 10 `s_pack_hh_b32_b16`, 7 `changed after loading`, 6 `v_dot4c_i32_i8`, …
- **`<hash>`** (escreve o HDR): agora `emit: a special operand (vccz, execz, scc, lds_direct)` (erro reportado em `0x2434`; o bloco usa `s_mov_b32 s99, scc`, `s_and_b32 s99, s99, scc`, `s_mov_b32 s100, scc`, operando `0xfd`). `Lowerer::operand()` (`emit/lower.rs:3243`) só aceita constantes inline; já existe `scc_in()` (`lower.rs:5579`).
- **`<hash>`**: `address with two computed terms` em `0x37bc`.
- Validação: `cargo test -p victory-shader --lib -- --test-threads=1` **231 OK / 4 ignorados**; `cargo clippy -p victory-shader` limpo; policy 186 OK; `cargo build --release -p victory` OK (o release atual já tem E1+E2).

**Run com E1+E2 (`run-e1e2-ss.log`, release, Series S, `2026-11-25 22:17–22:24`):**
- **935 shaders não traduzidos** (run anterior: 1.047), divisão **idêntica à medição offline** (546 FSPX, 107 `two computed terms`, 52 `image store…`, 45 `special operand`, 41 `s_pack_ll`, …, 7 `changed`) → o laço offline com `shaderdump --full` prevê o jogo.
- Nenhum erro novo: os mesmos 8 `pipeline refused` (3 gráficos + 5 mesh fallback, `0x80070057`) de antes; 0 device removed; **0 OOM** neste run (o anterior teve 3).
- Gameplay: ainda **preta**; 1–4 fps no release, ~2.700 draws/frame e ~2.700 "dropped without a host pipeline" por linha de fps (`0 being made`).
- **Estudo do E3 (SCC como operando, não editado ainda):** os 45 programas com `emit: a special operand (vccz, execz, scc, lds_direct)` usam **só** `src_scc` (253) como operando: `s_mov_b32` (35), `s_add_u32` (15), `s_mul_i32` (14), `s_and_b32` (7), `s_or_b32` (6), `v_mov_b32` (3), `s_lshr_b32` (1) — censo feito com `FIELDS=1 shaderdump.exe <cdxil>` (imprime `Fields` de cada instrução) + grep `Const(25[1-4])`. O IR já põe `Reg::Scc` nas leituras de `Const(253)` (`ir.rs:1538`); o emissor só falha em `Lowerer::operand()` (`emit/lower.rs:3242-3243`, `inline(c)` → `None`). Correção proposta: `Operand::Const(253) => { let v = inst.read(Reg::Scc).ok_or("an unread SCC")?; self.i32_of(v) }` (o `i32_of` faz `ZExt` de `Val::Bit`, `lower.rs:2647`). O caminho de 64 bits (`half`, `lower.rs:5139-5150`) não aparece nesses programas. Teste planejado no estilo de `valu_div_f32_sequence_executes_on_gpu` (`emit/mod.rs:1566`). Ferramenta: `shaderdump` ganhou `WITH_OFFSET=1` no `--full` (offset do erro de emissão) e `FIELDS=1` na desmontagem.
- **E3 feito (`2026-11-25` noite, ainda não rodado no jogo):** aplicado como planejado em `Lowerer::operand()` (`emit/lower.rs`), antes do caso genérico de `Operand::Const`. O teste novo `emit::tests::scc_read_as_an_operand_is_zero_or_one_on_gpu` (`emit/mod.rs`) faz `s_cmp_eq_u32` e `s_cmp_lg_u32`, seguidos de `s_mov_b32 s16, scc`, `s_add_u32 s17, scc, 2` e `v_mov_b32 v3, scc`, e grava o resultado com `buffer_store_dwordx3`. Com s0 = 7 espera [1, 2, 1]; com s0 = 5, [0, 3, 0]. Passa na GPU. Offline, com `shaderdump --full` e `WITH_OFFSET=1` (comparando `e2o-list.txt` com `e3-list.txt`): `special operand` caiu de 45 para 0, e os programas OK foram de 2.038 para 2.047. Os outros 36 programas caem no próximo erro: 12 `image store of some channels`, 11 `lane mask read as data`, 3 `s_pack_hh_b32_b16`, 2 `whole-wave section step`, 2 `typed buffer store`, 2 `structured buffer of unknown stride`, e 1 de cada um destes: `v_ldexp_f32`, `v_dot4c_i32_i8`, `s_pack_ll_b32_b16`, `hardware SGPR input`. **O `64ad8e…` (único escritor do HDR) agora para em `v_dot4c_i32_i8` @0x2a70**, instrução VALU que o emissor ainda não implementa. Verificações: testes `victory-shader --lib -- --test-threads=1` com 232 ok e 4 ignorados; clippy sem avisos novos; `cargo xtask policy` ok.
- **Run do E3 (`2026-11-26`, `run-e3-ss.log`, release Series S):** 380 erros do conversor; os mais comuns são `two computed terms` (107), `image store of some channels` (64) e `s_pack_ll_b32_b16` (42); `v_dot4c_i32_i8` tem 7. Os mesmos 8 `pipeline refused`, até 29 fps, sem erro novo; gameplay ainda preta. (Contar "oom" no log engana: casa com "room" das mensagens de textura.)
- **E4 feito (`2026-11-26`, ainda não rodado no jogo):** `v_dot4c_i32_i8` (VOP2 0x0D; acumula no destino) e `v_dot4_i32_i8` (VOP3P 0x16; acumula em src2). Nenhuma das duas existia no emissor. 11 programas compute as usam: centenas a milhares de `v_dot4c` (944 no `64ad8e…`) e entre 64 e 272 `v_dot4`. Os pesos são literais, o que sugere uma rede int8, talvez o upscale. Nenhum uso tem `neg`, `clamp`, `sdwa` ou `dpp`; algumas `v_dot4` usam `op_sel` = 2 com `op_sel_hi` = 5 (troca as metades de 16 bits do src1) ou `op_sel_hi` = 5 sozinho (repete a metade baixa), lidos como seleção de meia palavra, igual às `v_pk_*`; essa leitura não tem confirmação da AMD. Implementação: `Lower::dot4_i8` no módulo filho novo `emit/dot.rs` (declarado em `lower.rs` com `#[path = "dot.rs"] mod dot;`), com shift, multiplicação e soma, em 32 bits com estouro circular. Não usa a operação dot4 do DXIL porque a RX 5600 XT (gfx1010) não tem dot4 em hardware. Teste `emit::valu_tests::integer_dot4_adds_signed_byte_products_with_wraparound`, com quatro formas e cinco casos cada, comparados a uma referência em Rust na GPU e no WARP: passa. Offline (`e3-list.txt` → `e4-list.txt`): OK 2.047 → 2.054, sem regressão; **o `64ad8e…` (único escritor do HDR) traduz por completo**; 7 dos 11 programas com dot4 traduzem, e os outros 4 param em `lane mask read as data`. **Limite de tamanho:** o `cargo xtask policy` recusa arquivo versionado acima de 512 KiB (524.288 bytes). Com o código inline, o `emit/lower.rs` chegou a 526.334 e o policy falhou; o código foi para `dot.rs`, e o comentário do E3 foi encurtado. O `lower.rs` está em 524.234 bytes, então qualquer código novo do emissor deve ir num módulo filho. Verificações: 233 ok e 4 ignorados, clippy limpo, policy ok, build release ok.
- **Run do E4 (`2026-11-26`, `run-e4-ss.log`, release Series S):** o `64ad8e…` foi traduzido, virou pipeline (`host pipeline shaders=[compute 64ad8e…]`) e entrou em uso no frame 3924. Mesmo assim a tela segue preta: o insumo dele vem do `b3592…`, ainda descartado (`its pipelines' draws are dropped`). 373 erros do conversor (eram 380), nenhum de `v_dot4`; os mesmos 8 `pipeline refused`; nenhum device removed. Gameplay entre 3,4 e 4,5 fps (no E3, entre 3 e 4,4). O usuário sentiu o jogo mais lento; os números quase não mudaram, mas pode ter havido soluços na compilação dos shaders novos, que são grandes, e o dot4 emulado custa cerca de mil produtos por pixel no `64ad8e…`.
- **Estudo do bindless / E5 (`2026-11-26`, NÃO aplicado; o usuário pediu para registrar e esperar):** a causa do `an address with two computed terms` (107 programas compute) é que o layout de compute do FSSM deste jogo não declara a raiz `ResourceHeap`. O SGPR de usuário que sobra depois das raízes (o `s6` em 102 dos 107) é a base de `ResourceDescriptorHeap[i]` (índice de `s_buffer_load`, `<< 5`, `s_load_dwordx8`). Nos estágios gráficos essa raiz existe, logo depois da última raiz. No `b3592…`, a base passa por uma lane (`v_writelane v123, s6, 16` → `v_readlane`). O emulador já trata `ResourceHeap` (`user()` = 0, `heap_index()` >> 5, raiz de compute indexável direto). A proposta é acrescentar a raiz em `native.rs` `programs()` (só CS), quando o `rsrc2` tem mais SGPRs de usuário do que o layout cobre. No experimento `INJECT_HEAP=1` do `shaderdump`, OK foi de 2.054 para 2.069, `two computed terms` de 107 para 1, com 0 regressões; o `b3592…` passa a parar em `a descriptor's address or format read as data`. Evidência completa e números por grupo em [`ERROS.md`](ERROS.md) ERR-001.
- **Estudo do ERR-008 e combinação, mais o levantamento do 7900XTX (`2026-11-26`, NÃO aplicado):**
  - **Causa do ERR-008 no `b3592…`:** está no `unspill` (`ir.rs` `parked()` só aceita SGPR de código < 105). O `v_writelane_b32 v123, s106 (VCC), 4` em 0x2fc tira o `v123` inteiro do unspill. Aí as lanes com a base da tabela 1 e o heap viram leitura de VGPR comum misturada com dwords de descritor `Missing`, e a cadeia chega ao desvio em 0x27b4.
  - **Experimentos** numa cópia instrumentada do crate (`vsdbg`, na scratchpad):
    - `PARK_VCC` (aceitar o VCC como origem de save): 33 dos 35 avançam;
    - `PACK` (`s_pack_ll/lh/hh_b32_b16`, ERR-010);
    - com E5 + `PARK_VCC` + `PACK`: **2.114 programas OK** (eram 2.054 no E4), compute 252, **0 regressões**, e **o `b3592…` e o `64ad8e…` traduzem**.
  - **Achado novo:** essa combinação dá **panic** `forward reference outside a phi` (`emit/bitcode.rs:844`) em 3 programas (ERR-011). Não há `catch_unwind` no runtime (ERR-012).
  - **O fork `avatarmanz/VIctory-7900XTX` não resolve** o FSPX, o `two computed terms` nem este caso do VCC: o `unspill` dele segue com `code < 105`. O dot4 dele usa o DXIL op 163, que só existe em RDNA3+. A lista de commits que valem portar fica em `ERROS.md`, na seção "Comparação".
  - Tudo em [`ERROS.md`](ERROS.md): ERR-008, ERR-010 a ERR-012 e a comparação.
- **2ª rodada (`2026-11-26`, NÃO aplicada):**
  - **Causa do panic (ERR-011):** o `structure.rs` `join()` trata a metade de um par-máscara que não tem phi como se ela existisse na entrada do bloco de junção, mesmo quando nasce dentro dele (`s68` = `s_lshl` em 0x1324, no laço do `7b2524…`). A máscara acaba referenciando um valor antes de ele existir.
  - **Correção proposta E8 (`JOIN_DOM`):** nesses casos, o `join()` devolve `None`. Sozinha: 0 regressões, e só 3 programas já traduzidos mudam de caminho. Com E5 + `PARK_VCC` + `PACK`: **2.117 OK**, 0 panics, 0 regressões.
  - **E5 refinado (regra 2):** a raiz `ResourceHeap` vai no **único** SGPR descoberto que o programa lê, e não sempre no primeiro, porque 4 programas usam o `s10`. Com isso, `two computed terms` chega a 0. O lugar é `emit/mod.rs` `translate()`, depois do `spill::build`.
  - **Runtime:** não precisa mudar para o E5. O heap é indexado direto, e o valor do SGPR é ignorado.
- **E5 aplicado (`2026-11-26`, não commitado, ainda não rodado no jogo):**
  - O método novo `NativeProgram::add_implicit_heap()` (`native.rs`) é chamado em `emit/mod.rs` `translate_plain()`, depois do `spill::build`, com os SGPRs de `p.inputs`. Ele põe uma raiz `ResourceHeap` (`slot: 0`) no único SGPR de usuário descoberto que o programa lê, e só em CS.
  - Teste: `native::tests::implicit_heap_goes_to_the_one_read_user_sgpr_past_the_roots`.
  - Verificações: 234 ok, 4 ignorados; clippy sem aviso novo; policy ok; release ok.
  - Offline (`shaderdump` com `REPO_HEAP=1`): OK 2.054 → 2.069, `two computed terms` 107 → 0, 0 regressões.
  - O `b3592…` agora para no ERR-008 (VCC), então ainda não deve haver imagem da gameplay.
- **E8 aplicado (`2026-11-26`, não commitado, ainda não rodado no jogo):**
  - Em `structure.rs` `Pass::join()`, a metade de um par-máscara sem phi no bloco de junção, se for definida nele ou depois dele, faz a função devolver `None`. A máscara vira um átomo opaco no uso.
  - Teste `structure::tests::a_mask_joined_with_a_dword_made_in_the_join_block_does_not_take_it_in`: falhava antes e passa depois.
  - Verificações: 235 ok, clippy sem aviso novo, policy ok, release ok.
  - Offline (E5 + E8): 2.069 OK, nenhum status mudou, 0 panics, 0 regressões.
  - A correção protege o próximo passo: com VCC e `s_pack`, os 3 programas que davam panic traduzem.
- **E9 aplicado (`2026-11-26`, ERR-008, não commitado, ainda não rodado no jogo):**
  - Em `ir.rs` `parked()`, um `v_writelane_b32` com origem no VCC (106/107) também conta como save de spill. O restore continua só para SGPR comum.
  - Teste `ir::tests::vcc_saved_in_a_lane_keeps_the_vgpr_a_store`: falhava antes e passa depois.
  - Verificações: 236 ok, clippy sem aviso novo, policy ok, release ok.
  - Offline (E5 + E8 + E9): 2.070 OK, 33 programas avançam, 0 regressões. O `b3592…` para em `s_pack_ll_b32_b16` (ERR-010).
- **E10 aplicado (`2026-11-26`, ERR-010, não commitado, ainda não rodado no jogo):**
  - `s_pack_ll/lh/hh_b32_b16` ficam em `emit/pack.rs` (`Lower::pack16`), chamado do braço `_ =>` dos SOP2 de 32 bits em `lower.rs`. O `lower.rs` ficou com 524.271 bytes, a 17 do limite do policy; qualquer código novo do emissor precisa ir em módulo filho.
  - Teste na GPU e no WARP: `emit::valu_tests::scalar_packs_take_the_named_halves_of_two_scalars`.
  - Verificações: 237 ok, clippy sem aviso novo, policy ok, release ok.
  - **Offline com as quatro correções: 2.117 OK** (era 2.054 no E4), 0 panics, 0 regressões. **O `b3592…` (insumo 1080p do HDR) e o `64ad8e…` traduzem.** O próximo passo é rodar no jogo.
- **Run E10 (`2026-11-26`, `run-e10-ss.log`):** sem mudança visual (gameplay preta) e áudio travando.
  - O `b3592…` agora roda (primeiro bind no frame 3615).
  - **856 shaders não traduzem, todos compute:** 546 FSPX e 310 DXIL. Nenhum gráfico falha; as 8 pipelines recusadas são as mesmas do E4.
  - Gameplay: cerca de 2.800 draws por frame, ~2.300 descartados e ~700 indirect descartados, entre 1,9 e 3,9 fps. Cerca de 320 ms/frame, dos quais ~140 ms em cópias de memória (~110 MB por frame) e ~177 ms em `heap buffers passes`; a GPU fica em ~50 ms.
  - **Conclusão: o FSPX (d) é o maior bloqueio restante** (64% dos compute que falham). A otimização fica para depois que a gameplay renderizar.
  - Detalhes em [`ERROS.md`](ERROS.md), ERR-009.
- **Estudo do FSPX (`2026-11-26`, etapa (d), NÃO aplicado):**
  - Os 546 FSPX que falham têm um registro de raiz **`Constants`** (CBV b500–b504) que o `fspx_program` recusa. O registro não diz o tamanho das constantes nem se há heaps.
  - Medido no código: os heaps SM 6.6 ficam **sempre** nos últimos SGPRs de usuário, com o de views em `users−2` e o de samplers em `users−1`. Com um só heap, ele fica em `users−1`.
  - Regra **E11**: aceitar `Constants` no `fspx_program` e, depois do `spill::build`, pôr os heaps onde o código os usa como base de `s_load`.
  - Offline: **2.186 OK** (era 2.117), 69 dos 546 FSPX traduzem, 0 regressões.
  - Os FSPX restantes param em erros de descriptor: `untracked high half` 164, `changed after loading` 118, `neither loaded nor built` 77.
  - **E11 aplicado (`2026-11-26`, não commitado, não rodado no jogo):** `native.rs` `fspx_program` aceita `Constants` (até o fim dos SGPRs de usuário) e `NativeProgram::add_fspx_heaps` põe os heaps; chamado em `emit/mod.rs` antes do `add_implicit_heap`. Offline com o repo: 2.186 OK, 0 panics, 0 regressões; 239 testes ok, clippy e policy ok.
  - **Run `run-e11-ss.log` (`2026-11-26 18:20`, Series S, release recompilado):** `unknown root type` 546 → 0; não traduzidos 856 → 787; no mundo, `dropped without a host pipeline` ~2.300 → ~1.480 por frame (com ~2.700 draws/frame); fps igual ao E10 (2,8–3,6); 0 OOM, sem crash. Os maiores erros agora: `untracked high half` 171, `changed after loading` 121, `image store of some channels` 110, `neither loaded nor built` 77, `lane mask read as data` 66. Detalhes em `ERROS.md` ERR-007.
  - **E12 aplicado (`2026-11-26`, não commitado, não rodado):** `untracked high half` (ERR-013). Em `resource.rs`, `high_half()` aceita o carry somado pelo SCC (`s_add_u32 hi, 0, scc`, `Tracer::scc_carry`) dos laços waterfall que indexam o heap do E11, e o `raw_view` do E2 vale também para `s_buffer_load` (SMEM). Offline: 2.186 → **2.188 OK**, `high half` 171 → 2, 0 regressões; 240 testes, clippy e policy ok. Os 169 programas passam a parar no emissor (`image store of some channels` 76, …). Próximo: estudar o `image store of some channels` (186) e rodar no jogo junto.
  - **E13 e E14 aplicados (`2026-11-26`, não commitados, não rodados):**
    - E13 (ERR-014): `image_store` com `dmask` parcial. Os canais do `dmask` vêm empacotados nos VGPRs; os outros recebem 0, ou 1 no alfa. Código no módulo filho novo `emit/store.rs`, porque o `lower.rs` estava no limite do policy.
    - E14 (ERR-015): `fspx_program` lê o stride em +16 do registro `0x41`, que antes era tomado como "dimensão da view" e ignorado. Com isso, 96 programas FSPX que já traduziam passam a receber o tamanho dos buffers structured em elementos, não em bytes.
    - Offline, do E11 ao E14: **2.186 → 2.300 OK**, compute 324 → 438, 0 regressões. 241 testes, clippy e policy ok.
    - Próximo: rebuild do release e run no jogo (`run-e14-ss.log`). Maiores erros restantes: `changed after loading` 157, `neither loaded nor built` 98, `lane mask read as data` 75, `opaque lane mask` 66.
  - **Run `run-e14-ss.log` (`2026-11-26 20:01–20:11`, Series S, release com E11–E14), contra `run-e11-ss.log`:**
    - Shaders não traduzidos: 787 → **673**. Pipelines compute criadas: 326 → **440**. Os erros restantes batem um a um com o offline (157, 98, 75, 66, 54, 45, …); `image store of some channels` e `unknown stride` somem.
    - **Nenhum erro novo de pipeline:** as 8 recusas `Parâmetro incorreto` (5 mesh fallback + 3 vertex/pixel) e os 16 avisos de `device` (`slot=0x1c8`) são os mesmos do E11.
    - No mundo: **~4.500 draws/frame** (eram ~2.700), ~1.390 dropados (eram ~1.480), ~775 indiretos; fps igual, 2,5–3,4.
    - **Fim do run: OOM e device removed.** VRAM em uso 7,0–7,4 GB num orçamento de ~4,4 GB (no E11, ~6,4 GB). Às 23:10:42 os draws sobem para 5.500–5.800. Às 23:10:57, primeiro `no unordered-access buffer` (`0x8007000E`, 32 MiB): **987** ao todo, mais 9 `no host texture`. Telemetria do OOM: `mesh_chunks=2720 MiB` (até 2.752), `ro_textures=1559 MiB`, `card_buffers=511 MiB`, `sys_ram_avail=522 MB`. Às 23:11:09, `host GPU device removed` (`0x887A0006`, GPU hung; "no breadcrumbs"), com o thread de submissão parado entre submissões.
    - **Leitura:** o E11 foi fechado pelo usuário depois de ~5 min no mundo, sem OOM; o E14 chegou ao OOM com ~6 min. O que estoura é o problema conhecido do passo (f) (`mesh_chunks`), agora com mais trabalho rodando por frame. **Não está provado** que o hang venha do OOM e não de um shader novo: o log não diz qual comando. `VICTORY_D3D12_DEBUG=1` num build `diag` diria.
    - Tela (relato do usuário): **gameplay 3D ainda preta**.
  - **E11–E14 commitados em `de5f227`** (`2026-11-26`, branch `rdna1`, sobre `8235172`, sem push). Antes do commit, o comentário do `scc_carry` deixou de citar registradores de um shader do jogo (regra 5).
  - **Pesquisa em outros forks (`2026-11-26`, arquivo do usuário `Downloads\achadi.txt`):** commits do `belobug` (`389db9e`, `d1f883e`, `e5841a0`, `027e367`, `4e3e065`, `1503444`, `2aad398`, `5d6bd84`, `e70e031`, `f63b4b1`) e do `upstream` Marvisak (`f3578e3`) existem depois de `git fetch belobug upstream`. Teste com `git merge-tree` sobre o HEAD `8235172`: só `4e3e065` e `f3578e3` aplicam sem conflito; os outros têm de 1 a 4 conflitos. Nenhum deles ataca os 3 maiores erros do run E11 (`untracked high half`, `changed after loading`, `neither loaded nor built`).
  - Ferramentas, fora do repo: `shaderdump --fspx` e `sd-dbg --heapuse`, com `FSPX_CONST` e `FSPX_RULE`. Detalhes em [`ERROS.md`](ERROS.md), ERR-007.
- **Novo na tela (print do usuário):** no menu de pausa, o fundo mostra **formas borradas** (verde e magenta sobre cinza) em vez de preto; ao sair da pausa a tela volta a ficar preta. Hipótese: o fundo da pausa é um blur da cena feito por computes que passaram a traduzir com E1/E2 e lê um buffer intermediário que tem conteúdo; a resolução 720p→1080p do HDR (`64ad8e…`, bloqueado por SCC como operando) continua sem rodar.

### 9.5. M1 — VRAM estável: OOM de `mesh_chunks` resolvido (`2026-11-26` noite)

Commits `d61dcad` (F1 + F2) e `d41d14c` (F3), branch `rdna1`, sem push. Detalhes e números em [`ERROS.md`](ERROS.md) ERR-016.

| Passo | O que mudou | Resultado medido |
|---|---|---|
| **F1** | Piso de chunk por pool: Commands 16 MiB → 256 KiB, Data 16 → 4 MiB. Telemetria `mesh_chunks(live, free, retiring, made)` sem locks e linha `memory:` a cada 10 s | `run-f1-ss.log`: 987 → **0** `no unordered-access buffer`, ~14 min sem OOM, `mesh_chunks` 2.752 → ~1.100 MiB estável. A telemetria mostrou `retiring` 200–530 MiB e churn de ~70 chunks/s |
| **F2** | Chunks além do teto do `FREE_CHUNKS` liberados por `retire()` (quando a GPU termina as submissões em voo) em vez de esperar 128 resets; `Drop` do `MeshScratch` pelo mesmo caminho | `run-f2-ss.log`: `retiring` → ~0, `mesh_chunks` → ~838 MiB, 0 page fault |
| **F3** | `VICTORY_MESH_INDIRECT_MB` (32 fixo → padrão 16) e contador na GPU de grupos descartados por falta de espaço | `run-f3-16-ss.log`: `live` 713 → 381, **`mesh_chunks` ~509 MiB**, 0 descartados (maior dispatch 299), VRAM 5,19 GB, RAM livre 0,8–1,1 GB, ~14 min com mesh, sem crash |
| F4 | `VICTORY_LATE_WAIT_LISTS` 16/8 | Não feito (desnecessário para o gate) |

- **Gate M1 atingido.** A tela 3D continua preta (ERR-009, M2).
- **Efeitos colaterais investigados:** `run-f3-ss.log` caiu uma vez com `a host command list did not close` (ERR-017). Não voltou em 13 min com a camada de debug nem em 19 min no release; a camada não acusou nada do F3. O run com debug achou **ERR-018** (8.932× root signature com heap de samplers indexado sem heap de samplers ligado) e **ERR-019** (barycentrics sem suporte → os 3 `host pipeline refused`).
- **Pendências:** churn de ~68 chunks/s (custo de CPU, M5/M6); VRAM ainda ~0,5 GB acima do budget, agora por texturas e `card_buffers` (M5).

### 9.6. M2 — diagnóstico da tela preta: concluído (`2026-11-27`)

> **Resumo do M2 (gate atingido):** a falha principal é **(B) compute/iluminação**. A geometria chega ao G-buffer (A descartada). Na cor 720p, o `<hash>` pinta o céu e logo depois o **`<hash>` apaga tudo** (69% → 0,001%); o `<hash>` escreve saturação/ruído no HDR 1080p. Três insumos do `b17da299…` têm escritores `DROPPED` (6 shaders, tabela abaixo) que são o alvo do **M3**. **A tela continua preta:** o M2 foi só diagnóstico. Ferramentas: ERR-018 commitado (`bb74b83`); `VICTORY_DUMP_AROUND` (dump por op) **commitado em `590146f`**. Teste `VICTORY_SKIP_PIPELINES=<hash>` (`run-skip-b17-ss.log`): **tela ainda preta, e o run caiu no ERR-017** (~4,5 min). **Inconclusivo:** o log não prova que o skip pegou (o resumo de descartes corta em 40 motivos ≥ 4/frame), e sem captura não dá para ver o HDR. Versão decisiva: skip + `VICTORY_DUMP_AROUND=<hash>,<hash>` + `VICTORY_CAPTURE_WORLD=1`.

Build `diag` com a correção do ERR-018 (`pipeline/host.rs`, `draw.rs`, `list.rs`; commitada depois em `bb74b83`, sem push), Series S. Detalhes em [`ERROS.md`](ERROS.md) ERR-018, ERR-009 e ERR-019.

| Run | Config | Resultado |
|---|---|---|
| `run-err018-m2-ss.log` | `VICTORY_D3D12_DEBUG=1`, ~9,5 min | **0× `id=1419`** (eram 8.932); severidade 1 só 8× `id=93` (ERR-019); 0 OOM / 0 `device removed`. Sem capturas: `capture-m2` não existia (726× `os error 3`) |
| `run-m2-capture-ss.log` | `VICTORY_CAPTURE=…\capture-m2`, `VICTORY_CAPTURE_WORLD=1`, `VICTORY_DUMP_TARGETS=1`, ~5 min, fechado à mão | 0 OOM / 0 `device removed`; `mesh_chunks` ~505 MiB (`live` 377, `retiring` 0); 3 `host pipeline refused`. **RAM no limite:** 16,5 GB privados, 218 MB livres e 1,5 GB de commit restante |

**Captura do frame 3325 (197 alvos, estado no fim do frame):**
- **G-buffer com geometria real:** `…-15-…-1280x720-f28.png` (fachada, janelas, grade, cadeira), `…-205-…-1280x720-f49.png` (farol/torre), profundidade 720p 99,99% não-zero. ⇒ geometria e mesh fallback funcionam.
- **Zerados:** cor 720p `f10` (`0x1d0842772a0`), HDR 1080p `f10` (`…79130`, `…81b00`), Present 3840×2160 `f19`, `frame-3325.png` (preto).
- Os escritores da cor 720p (UAV: `2bef0f4c…`, `b17da299…`, `eb163229…`; RTV: draws/mesh com blend) e o `64ad8e…` (HDR) **rodam**, nenhum `DROPPED`.
- **Leitura:** a imagem se perde entre o G-buffer e a cor iluminada → hipótese (B), computes de iluminação traduzidos que rodam mas produzem zero. **Ressalva:** o dump é do fim do frame; se a cor 720p for reutilizada depois, também sai zero. O gate do M2 ainda não está fechado.
- **Próximo:** dump de alvo logo após um dispatch escolhido (ex.: `2bef0f4c…`), com instrumentação nova no `diag` (pedir OK antes).

**Dump por op (`VICTORY_DUMP_AROUND`, aplicado `2026-11-27`; commitado em `590146f`, sem push):** `capture.rs` (`around()`, `note_uav()`, `snapshot()`, `save_around()` chamado no fim do `dump_targets`) + `draw.rs` (`note_uav` no ramo UAV de `readable()`; snapshot antes/depois do `Dispatch` em `dispatch()` e do `ExecuteIndirect` com `kind == DISPATCH`). Cada UAV 2D é levada a `COPY_SOURCE`, copiada para readback e devolvida a `UNORDERED_ACCESS` na mesma lista. A decisão de migrar para o Belobug (análise de outra sessão, conferida no GitHub) ficou para depois deste resultado. Verificações: 216 testes ok (+ `warp_budget…` pré-existente), teste novo `around_picks_pipelines_by_hash` (hashes fictícios), clippy sem avisos novos, policy ok (189), `diag` rebuildado.

**Run `run-m2-around-ss.log` (`capture-m2b`, `2026-11-27` 04:30–04:32 UTC): inválido.** Entrou no mundo no frame 2967; o frame 2969 gerou 16 snapshots (todos os 4 programas, antes e depois), **todos zerados**, inclusive o 1080p `f28` (PNG preto). ~0,4 s depois de salvar, **device removed** (`0x887A0006`, "preparing a submission… 1 submissions sent ahead (`VICTORY_RELAY=1`)"). **Causa (bug do próprio dump):** no present do frame, as listas dele ainda não tinham rodado (flights no ar e listas seguradas atrás de fences), então os buffers de readback foram lidos vazios e depois **soltos com as cópias ainda pendentes** → a GPU escreveu em memória liberada. **Correção (aplicada, não rodada):** `list.keep(&buffer)` em cada readback (vive até a lista ser resetada) e `save_around()` chamado em todo present (`queue.rs`), salvando só **16 presents depois** (`AROUND_DELAY`) após `settle_for_present()` + lista vazia executada. Testes 216 ok, clippy/policy ok, `diag` rebuildado. **Ressalva nova:** o `VICTORY_DUMP_TARGETS` assume que "toda submissão rodou" no present, o que pode não valer com relay/flights; o "fim do frame" do `run-m2-capture-ss.log` pode ser um estado intermediário.

**Run `run-m2-around2-ss.log` (`capture-m2c`, 04:37–04:41 UTC, ~4 min): válido.** 0 device removed, 0 OOM; 48 snapshots (frames 2749, 2753 e 2827 = +2, +6 e +80 da entrada no mundo); as leituras trazem dados reais (`f34` não-zero, 1080p 64000). Frames +2/+6: tudo zero (início do mundo). **Frame 2827, cor 720p `f10` (mesmo recurso nos três):**

| Dispatch (ordem de gravação) | Cor 720p antes → depois | Leitura |
|---|---|---|
| `eb163229…` (indireto) | 0,008% (máx. 12,9) → idêntico (mesmo PNG) | não escreve nada (provável 0 grupos) |
| `2bef0f4c…` (160×90) | 0,01% (máx. 33) → **69,3% (máx. 3564)** | escreve só o **céu** (gradiente azul); a geometria fica preta |
| `b17da299…` (160×90) | **69,3% (máx. 3564) → 0,001% (máx. 0,0001)** | **apaga a cor**, inclusive o céu ⇒ culpado direto |
| `64ad8e…` (HDR 1080p) | um 1080p `f10` fica zero (inalterado); o outro vai a 100% com 64000 (saturado); o 1080p `f28` vira ruído roxo/laranja | escreve lixo |

- ⇒ **Gate M2: classificação (B) compute/iluminação com evidência.** A geometria chega ao G-buffer, o céu é iluminado pelo `2bef0f4c…`, e o `<hash>` (provável iluminação deferred das superfícies, 160×90 tiles) sobrescreve a cor 720p com ~0. O `64ad8e…` produz saturação/ruído.
- **O que o `b17da299…` lê** (`frame-2827-ops.txt`, op 3907): G-buffer 1280×720 `f28`, profundidade 1280×720 `f19`, 80×46 `f24`/`f26` (provável grade de luzes em tiles), 480×272 `f24`/`f41` e um **placed 480×272 `f67` (`R9G9B9E5_SHAREDEXP`)**, buffers placed (448000, 960000, 2044, 2048 elementos), 3D 64×64 `f56`, CBVs. Ainda não verificado quem escreve cada um nem se algum vem de compute `DROPPED`.
- ~~Próximo: cruzar os escritores dos insumos com `DROPPED`~~ → feito (abaixo).

**Escritores dos insumos do `b17da299…` (`capture-m2c\frame-2827-ops.txt`, ops juntadas por registro; "escreve" = o recurso aparece como UAV ou render target):**

| Insumo | Escritores que rodam | Escritores `DROPPED` (erro de tradução no log) |
|---|---|---|
| 80×46 `f24` (`s0+304`) | `950887ff…`, `af9f4c1f…` | — |
| 80×46 `f26` (`s0+624`) | `af9f4c1f…`, `04035cdd…` | `<hash>` (`lane mask holding lanes elsewhere read as data` @0x168), `<hash>` (`typed buffer store of some channels or at an offset` @0x54) |
| 480×272 `f24` (`s1+24`) | `bf8e9c71…`, `1bd00355…` (indiretos) | `69ebf658…`, `57a768f6…` |
| 480×272 `f41` (`s1+32`) | `2872651a…` (60×34) | `<hash>` (`lane mask read as data` @0x994), `<hash>` (`hardware SGPR input` @0x258), `<hash>` (`typed buffer store…` @0x438), `<hash>` (`whole-wave section step…` @0x15c) |
| G-buffer 720p `f28`, profundidade `f19` | mesh/indirect mesh (geometria) | — |
| buffers placed (`0x3373a740`, `0x2d5e0000`, `0x2f282400`) | **nenhum** neste frame | só computes `DROPPED` que ligam um UAV de 174 MB cobrindo essas regiões (`11f7844b…` `v_mad_u32_u16`, `13cbfff7…` `descriptor built around a table`, +11), ambíguo |
| placed `f67` 480×272, 3D 64×64 `f56`, 1×1 | nenhum UAV neste frame | — |

- ⇒ **Bloqueadores diretos (para o M3):** os 6 computes `DROPPED` acima escrevem 3 dos insumos do `b17da299…`. As causas são itens já previstos no M4: **lane mask** (E15: `69ebf658…`, `f780f236…`), **typed buffer store parcial** (E17: `57a768f6…`, `f07734b5…`), **hardware SGPR input** (`379072d5…`) e **whole-wave section** (`1cfad156…`). Hipótese: com esses insumos incompletos (o 480×272 `f41` parece um AO/sombra em ¼ de resolução), a iluminação multiplica por ~0 e apaga a tela inteira, céu inclusive. Não provado: o shader pode também ter erro semântico próprio.
- Frame: 861 `DROPPED compute` (341 hashes únicos).

### 9.7. M3 — E15a + E15b e o run `run-m3a-ss.log` (`2026-11-27`)

**Código (commitado em `072a5ce` sobre `590146f`, sem push):**
- E15a (ERR-020): `structure.rs` `constant_lanes` + `sop()`; `emit/wave.rs` `simulate()`.
- E15b (ERR-021): novo `emit/scc.rs`; em `lower.rs`, `reads_mask_as_data`, `scc_in` e `operand(253)`.
- 4 testes novos (1 de GPU, que roda na RX 5600 XT).
- Offline: 2.300 → **2.359 OK**, 0 regressões.

**PR `Marvisak/VIctory#3393` avaliado:** o nosso `wave.rs` tem os dois bugs. Aplicado numa cópia, ele muda o DXIL de 0 dos 2.359 programas. Não portado (ver referências no `ROADMAP.md`).

**Run `run-m3a-ss.log`** (build `diag`, Series S, `capture-m3a`, 14:41–14:48 UTC, ~7 min, fechado à mão; `VICTORY_DUMP_AROUND=69ebf658…,1cfad156…,b17da299…,64ad8e…`, `VICTORY_MESH_INDIRECT_MB=16`):
- **Estabilidade:** 0 ERROR, 0 `device removed`, 0 OOM, 0 `did not close`, sem panic.
- **Tradução no jogo:** 620 shaders sem tradução, contra 680 no `run-m2-around2-ss.log`.
  - `69ebf658…` e `1cfad156…` rodam (0 `DROPPED`, 24 menções cada no `frame-3692-ops.txt`).
  - Os outros 4 seguem `DROPPED`; o `57a768f6…` tem 6 por frame.
  - Os dois novos escrevem por buffer: o dump por op mostra `0 targets`, porque só lê texturas 2D.
- **`b17da299…` continua apagando a cor 720p:**
  - frames 3642 e 3692 (+30 e +80): 67,6% (máx. 2.544) → **0,001%** (máx. 2.518; antes o máximo era 0,0001, agora sobram ~9 pixels altos);
  - frame 3618 (+6): 76,5% → 0,06%.
- **`64ad8e…` igual ao M2:** o 1080p `0x…fba60` e o `f28` vão de 97% para 100% com 64.000 (saturado); o outro 1080p fica 0.
- **Tela (o usuário viu "cinza em vez de preto"):** o PNG final é **cinza uniforme** com as barras de letterbox pretas da cutscene e a legenda.
  - Centro da tela por frame: estabiliza em **68** (no M2 estabilizava em **1**).
  - Flashes de 215–254 nos cortes (3600, 3618/3620, 3724), que voltam a 68 em poucos frames.
- **Leitura (hipótese forte, não provada):** a cadeia de **auto-exposure** agora funciona.
  - Indício: o `1cfad156…` faz `ds_add` num laço e depois soma de prefixo na LDS, a forma de um histograma de luminância.
  - Ela normaliza um HDR uniforme (o 1080p saturado em 64.000 pelo `64ad8e…`, com a cor 720p apagada pelo `b17da299…`) para um cinza médio. Antes, a exposição saía ~0 e a tela, preta.
  - Ou seja, o pós-processamento já reage; falta conteúdo no HDR.
- **Desempenho:** ~2 fps, igual (build `diag` com captura). O tempo na GPU subiu de ~120–140 ms para ~190–280 ms/frame (mais computes rodam). O usuário sentiu o áudio melhor e menos travamento; o log não mostra diferença clara no tempo de frame (mediana ~420–540 ms nos dois).
- **Próximo:**
  - E17 (`typed buffer store`): `57a768f6…` (insumos `f26`/`f24`), `f780f236…` e `f07734b5…` (`f41`);
  - depois o `379072d5…`;
  - investigar por que o `64ad8e…` satura em 64.000 (provável clamp de Inf/NaN de algum insumo).

---

### 9.8 — Fase 5 (`2026-11-27`): Port desacoplado em `victory-belobug` e primeira imagem 3D in-game

Com o `victory-rdna1` preso no pós-processamento (M3) e 607 commits atrás do upstream `Belobug/VIctory-Belobug-AMD` (`a-publier` @ `4eb6cfd`), portamos apenas a camada RDNA1 para `D:\victory-belobug` (branch local `rdna1`) em **5 commits locais desacoplados e sem push**:
1. **`e5d1179` (`rdna1/shader-compat`):** `emit/dot.rs` (`v_dot4*_i32_i8` manual incondicional para RDNA1, bug `#1782`), tradução `mesh-as-compute`, `emit/mesh_vs.rs` e `emit/mesh_compute_tests.rs`. (`victory-shader --lib -- --test-threads=1`: 311 ok, 0 falhas, 5 ignorados; clippy 0 avisos; policy 274 ok.)
2. **`c6bff4d` (`rdna1/gpu-fixes`):** `SamplerDescriptorHeap` condicional via bit `SFI0 0x400_0000` (ERR-018) e legalização de estados `before`/`after` + skip de no-op em barreiras (`list.rs`, `#449`). (`victory-gpu --lib -- --test-threads=1`: 398 ok, 0 falhas, 34 ignorados; clippy 0 avisos; policy 274 ok.)
3. **`92f5ef2` (`rdna1/mesh-fallback-m1`):** `mesh_scratch.rs` (`ScratchPool::{Data, Commands}`, `host::retire()` F1/F2), `mesh_indirect.rs` nas **words 5 e 6** (`BUDGET_WORDS = 7`, preservando `0..=4` do Belobug), cache `VMF2` separado, `pipeline/host.rs` (`MeshFallback`, `host_blend`, `bounded_root_srvs()`) e `draw.rs` (`bind_as`, fallback direto/indireto e `host_signature` movido para depois do fallback). (`victory-gpu --lib -- --test-threads=1`: 408 ok, 0 falhas, 34 ignorados — +10 novos testes ok; clippy workspace 0 avisos; `--features diagnostics` ok; `policy` 277 ok; `release` 11.692.032 B; `diag` 16.665.600 B.)
4. **`9f48026` (`rdna1/bary-old-values`):** `ir.rs` (`writes_whole_dwords`, `result_dwords_whole`), `io.rs` (`raise_structured` com `Structured::guards`), `emit/mod.rs` (5 chamadas de produção + testes, inclusive GPU) e `lib.rs` (`TRANSLATOR_VERSION` 2 → 3). Offline: `186/219` PS recusados ficam sem `Barycentrics`, 0 regressões em 4.897 shaders (`victory-shader`: 316 ok, `victory-gpu`: 408 ok, clippy/diagnostics/policy ok).
5. **`8082e90` (`rdna1/sdwa-whole-dword`):** `ir.rs` `writes_whole_dwords()` aceita SDWA com `dst_sel:DWORD` (só `dst_sel != 6` é parcial) + testes em `ir.rs`/`io.rs` e `TRANSLATOR_VERSION` 3 → 4 (`victory-shader`: 316 ok, clippy/diagnostics/policy ok).

- **Run 1 (`run-belobug-rdna1-ss.log`, Series S, cache frio `D:\victory-data\cache-belobug`, `17:22:21 → 17:26:45`, ~4 min 24 s, frame `2776`):**
  - Flags: `VICTORY_PLANES=1`, `VICTORY_DISPLAY_MODE=1920x1080`, `VICTORY_TEXTURE_BUDGET_MB=1536`, `VICTORY_CARD_BUFFERS_MB=512`, `VICTORY_LATE_WAIT_LISTS=32`, `VICTORY_PIPELINE_WAIT_MS=1500` (`8` workers padrão, relay padrão).
  - **`0` `"shader does not translate"`** (`846` shaders + `93` mesh-as-compute traduzidos); `89` mesh fallback aceitos e **`46` recusados (`0x80070057`)**; indirect mesh até `23.145` grupos/frame (`0` descartados); `mesh_chunks=686.0MiB(live=527.8, free=78.2, retiring=80.0, made=185)`.
  - Tela in-game ainda preta com **`914 being made`** (compilação fria 6–9,5 s/compute); legendas e 2 planos ativos (`compositing two planes (overlay active)`). Caiu com `DXGI_ERROR_DEVICE_RESET (0x887A0007)` com VRAM em `5949 / 6103 MB` (`budget` caiu de `5335` para `4433–4428 MB`, `6588 MB` shared RAM) e `29 lists` no relay.
- **Run 2 (`run-belobug-rdna1-ss-2.log`, Series S, cache parcial do Run 1, `17:39:00 → 17:49:36`, ~10 min 36 s):**
  - Flags: `VICTORY_TEXTURE_BUDGET_MB=1024`, `VICTORY_CARD_BUFFERS_MB=256`, `VICTORY_MESH_FREE_MB=64`, `VICTORY_PIPELINE_WORKERS=3`, `VICTORY_RELAY=0`, `VICTORY_PLANES=1`, `VICTORY_DISPLAY_MODE=1920x1080`, `VICTORY_LATE_WAIT_LISTS=32`, `VICTORY_PIPELINE_WAIT_MS=1500`.
  - **`2586` shaders traduzidos, `0` falhas de tradução**, `341` mesh-as-compute, `332` `host mesh pipeline, run as compute`, **`179` `host mesh fallback pipeline refused (0x80070057)`** (ERR-028), `1429` pipelines gráficos/compute aceitos, `28` recusados. `being made` caiu para `83`.
  - **Primeira imagem 3D real in-game na RX 5600 XT:** captura do usuário mostra a character na cela com luz, volumetria, beliche, janela com cenário externo e guarda atrás da porta (`4140 draws/frame`, `~0.4–0.6 fps`).
  - Encerrou com **ERR-017** (`a host command list did not close (0x80004005)` às `17:49:36`); `mesh_chunks=1232.8MiB(live=591.8, free=24.2, retiring=616.8, made=2119)` (pelo cap `VICTORY_MESH_FREE_MB=64`), VRAM reportada `6411–6507 MB` (budget `4445–4767 MB`), `6161–6162 MB` shared RAM.
- **Run 3 — Fase B1 (`run-belobug-diag-debug-ss.log`, Series S, build `diag` + `VICTORY_D3D12_DEBUG=1`, `18:07:11 → 18:16:25`, ~9 min 14 s, andando na cela):**
  - Flags: igual ao Run 2, porém com `VICTORY_MESH_FREE_MB=128` e `VICTORY_D3D12_DEBUG=1`.
  - **0 `ERROR`s fatais** (`0× ERR-017`, `0× device removed`, `0× OOM`); **`0` erros de barreira, `0× id=1419` (SamplerDescriptorHeap), `0` erros em `mesh_scratch`/`mesh_indirect`/`ExecuteIndirect`**.
  - **Diagnóstico definitivo de `ERR-028` = `ERR-019`:** das 775 linhas do D3D12 Debug Layer, o **único** erro `severity=1` foi **`271× id=93`** (`CreatePixelShader: Shader uses Barycentrics, but the device does not support this`). **100%** dos `235` `host mesh fallback pipeline refused` (`180` PS únicos) + `30` `host pipeline refused` (`27` PS únicos) = **`207` PS únicos** caem nisso (descartada a hipótese anterior de `vertex_output_interpolation` em `mesh_vs.rs`). Avisos `severity=2` benignos: `78× id=1378` (viewport 1920×1080 em RT 1280×720), `2× id=820` (clear value), `2× id=970` (pipeline já na library).
  - **`2845` shaders traduzidos (`0` falhas)**, `397` mesh fallback aceitos, `1459` pipelines não-mesh aceitos; `being made` chegou a **`0`**.
  - Frames finais (`18:16:06–18:16:21`): **`1.5–1.7 fps` (`586–688 ms/frame`, ~111–218 ms preparing, ~370–390 ms GPU, ~88–106 ms copy-back)**, `2686–2884 draws/frame`, `390–430` dropped sem host pipeline (`0 being made`) por conta dos `207` PS com `Barycentrics`.
  - `mesh_chunks=713.8–858.2MiB(live=438–470, free=128, retiring=116–280, made=5809)`; VRAM `6200–6220 MB` in use (budget `4399–4710 MB`), shared `6053 MB`.
- **Run 4 (`run-belobug-release-warm-ss.log`, `release`, sem Debug Layer, `VICTORY_RELAY=0`, cache quente `hits=2818 misses=0`, `18:31:58 → 18:35:20`):**
  - Menu/carregamento estável a `30 fps`; apenas **~65 s no mundo** a `0,2–2,6 fps` (mediana ~`0,9`, igual ao 1º min do Run 3) — FPS de regime não medido.
  - Caiu com **ERR-017** (4ª ocorrência, 4/4 sem Debug Layer) logo após pipeline mesh novo; `85` shaders novos vs Run 3, `263+30` recusas (ERR-019, ~`202` PS únicos), VRAM `in use 5,2–5,8 GB` vs budget `4,5–4,8 GB`, `mesh_chunks` até `635 MiB` (`retiring` até `314`).
  - Frame dominado por GPU (`156–410 ms`) + cópias CPU→GPU (`40–685 ms`, `120–220 MB/frame`) + cópia de volta (`26–216 ms`).
- **Run 5 (`run-belobug-diag-debug-ss-2.log`, `diag` + `VICTORY_D3D12_DEBUG=1`, `18:44:17 → 18:50:36`, ~4 min 20 s no mundo, fechado à mão):**
  - Passou pela área do Run 4 (`79/85` shaders novos) **sem ERR-017** (`0 ERROR`; 0 em 4 runs com Debug Layer).
  - Regime a partir de ~`18:48:20`: `1,3–1,5 fps` (`670–890 ms`), `~4260 draws/frame`, `~800` dropados/frame (ERR-019: `323× id=93`, `271+30` recusas, `206` PS únicos); GPU `400–500 ms`, cópias `125–150 MB/frame` (`25–85 ms`), cópia de volta `120–230 ms`.
  - VRAM `in use 6,3–6,6 GB` vs budget `4,9 GB`; **RAM do processo `8,1 GB`**, PC com `~270 MB` livres e `~950 MB` de commit sobrando; `mesh_chunks` até `1,2 GiB` (`retiring` até `321`).
  - **Novo:** **ERR-029** (`71× id=538`, root SRV de compute em recurso `COPY_DEST`, sempre o mesmo recurso/lista).
- **Run 6 — B2a (`run-belobug-b2-diag.log`, `9f48026`, `diag` + Debug Layer + `VICTORY_D3D12_DRED=faults`, `19:41:55 → 20:05:31`, 23,6 min, cache frio `hits=0 misses=3093`, fechado à mão):**
  - B2a confirmado no jogo: `id=93` caiu de `271–323` para `48` e recusas de `265–301` para `46` (`34` mesh fallback + `12` host, **`37` PS únicos** — `33` exatamente os previstos offline), `0 ERROR`, 0× ERR-017.
  - Regime (~últimos 2 min): `1,7 fps` (`~560 ms/frame` = CPU preparando `~110 ms` + GPU `~335 ms` + cópia de volta `~105 ms` em série com `VICTORY_RELAY=0`, GPU ~58% ocupada), `~2950 draws`, `~300` dropados/frame, ~`724` barreiras globais/frame, `15–24 mil` grupos mesh-as-compute, VRAM acima do budget (`6,26 GB` em uso vs `4,86 GB` livre/budget).
  - **ERR-029 nomeado (`216× id=538`):** `'title buffer 0x98920df00+0x17ebf00 on the card'` (cópia `shadow` em `COPY_DEST` ligada como root SRV de compute).
- **Captura (`run-belobug-capture.log`, `diag` sem Debug Layer, `D:\victory-data\capture-b2`, frames `3276/3304/3354/3424/3554`):**
  - Escuridão melhorou um pouco, mas personagens aparecem **sem cabelo** (frame `3354`) e com **manchas pretas** (frame `3554`). Todos os draws recusados nesses frames são dos `33` PS do ERR-019 (maior: `1df91ec8…+2d0cace6…`, `10–35/frame`); caem também `130–4400` draws/frame do construtor de RT (desligado).
  - Investigação (`docs/fork-ray-tracing.md` do repo): a luz indireta e sombras de lâmpadas/sol são traçadas por raio em compute; sem o construtor de BVH (`VICTORY_BVH_BUILDER=1`), áreas sem sol direto ficam pretas. Alternativa sem código: `VICTORY_AMBIENT=1` (`crates/victory-gpu/src/ambient.rs`).
- **Run ambient (`run-belobug-ambient.log`, `diag`, `VICTORY_AMBIENT=1`, `capture-ambient`, 7 min 26 s):**
  - `ambient` entrou ~2 min após o início (`a stand-in for the indirect light`) e clareou as paredes da cela; `0 ERROR`, 0 quedas, `0× 0x8007000E`.
  - Fim: `1,4–1,6 fps` (mediana `670 ms`), `~5150 draws`, `~360` dropados/frame, recusas `12+37` (`38` PS únicos). Personagens continuam chapados e sem cabelo, com manchas escuras na parede.
- **Run SDWA (`run-belobug-sdwa.log`, `8082e90`, `diag`, `VICTORY_AMBIENT=1`, sem captura, `2026-11-27` 18:33):**
  - Analisado por subagente Sonnet e conferido: recusas **`12+37 → 3+36`**, PS únicos **`38 → 28`** (somem os 9 previstos + `0d951203`), **0 PS novos recusados**, `0 ERROR`, fps (`1,3–1,6`) e dropados/frame (~`350`) mantidos.

### 9.9 — B3.0: chaves de memória sem código (`2026-11-27` noite)

- **Run `run-belobug-b3-0.log`** (`8082e90`, **`release`**, `VICTORY_AMBIENT=1` + `VICTORY_WINDOW_KB=1024` + `VICTORY_WINDOW_TAILS=1` + `VICTORY_TEXTURE_POOL=0`; `CARD_ROOM_FOR_TARGETS` no padrão): `22:02:13 → 22:05:44`, entrou no mundo `22:04:18` e **caiu ~85 s depois**.
  - Sequência: memória **compartilhada** (RAM do PC vista pela placa) `4675 → 7727 MB` contra budget `7474` → `17× 0x8007000E` em `no shared buffer` / `no read-back buffer` (2,5–4 MiB, tamanhos de janelas/caudas) → `host command list did not close` (`0x887A0005`) → `device removed` `0x887A0007`.
  - Comparação ~60–85 s após entrar no mundo: base `release-warm-ss` placa `5,76 GB` / compartilhada `5,67 GB`; base `sdwa`/`ambient` (`diag`) placa `5,7–6,1 GB` / compartilhada `5,6–6,2 GB` (e estáveis em `~6,0–6,3 GB` por mais 5 min, `0` OOM). **B3.0:** placa `5,09 GB` (**−0,6 a −1 GB**), compartilhada `7,7 GB` (**+1,5 a 2 GB**). Soma pior → OOM.
  - Leitura: as chaves juntas **pioraram**. Suspeita principal: grade de 1 MiB + caudas (o próprio comentário em `shadow.rs:5337-5339` avisa que a mesma memória pedida com ranges diferentes passa a cair em mais de uma janela → cópias duplicadas). `TEXTURE_POOL=0` é o candidato à queda de VRAM. Não isolado ainda.
  - Limites da medição: em `release` não sai a linha `memory: … MB private` (só `diag`), então a RAM do processo não foi medida; a run de base em `release` é de um commit anterior (pré-B2).
- **Run `run-belobug-b3-pool.log`** (`diag`, só `VICTORY_TEXTURE_POOL=0` + `VICTORY_AMBIENT=1`, sem chaves de janela): `22:46:40 → 22:57:41`, mundo em `22:48:59`, **~8,7 min no mundo, fechado à mão**; `0× 0x8007000E`, `0` device removed, `0 ERROR`. Usuário: sem paredes invisíveis, iluminação ainda ruim.
  - **VRAM da placa:** `4,5–5,2 GB` (budget `~4,8`) contra `5,5–6,3` (`sdwa`) e `5,8–6,9` (`ambient`) nos mesmos minutos → **−0,8 a −1,5 GB**, praticamente dentro do budget.
  - **Compartilhada:** `6,1–6,3 GB`, igual às bases (`6,0–6,3`).
  - **RAM privada:** `17,5–18,2 GB` contra `18,4–19,1` → **−0,6 a −1 GB**; mas o PC segue com `~200 MB` livres e `1,4 GB` de commit restante → **a RAM continua sendo o gargalo**. Composição no fim: `725` janelas fora de buffers = `2984 MB` (bases `2,75–2,93 GB`), host textures `2669 MB`.
  - **FPS:** `2,3–2,4` (`~430 ms`) contra `1,3–1,5` (`~700 ms`) da `sdwa` → **+60 %**.
  - Efeito colateral: mais churn de buffers (`34174` upload buffers feitos vs `1881`; card buffers `184,8 GB` acumulados vs `82,7 GB`, run ~50 % mais longa).
  - **Conclusão:** `TEXTURE_POOL=0` é ganho claro (VRAM, FPS, estabilidade) e passa a fazer parte da base das runs. A queda do B3.0 vinha das chaves de janela (`WINDOW_KB`/`TAILS`).
- **Análise B3.1 (PR #58 `trustno1-coder/VIctory-NVIDIA`, sem código, `2026-11-27` noite):**
  - O PR tem 4 commits (`descriptor.rs` + 2 `const assert` em `resource.rs`): (1) placed views copiam só os campos do `ResourceDesc` (zera words 1 e 13); (2) fila FIFO `VICTORY_OWNERLESS_VIEWS` (padrão `1<<20`) para entradas sem recurso; (3) zera words do `ViewDesc` que a dimensão não usa (word 3 do SRV + cauda da union); (4) ajuste de teste. O `descriptor.rs` do belobug é **idêntico** à base nos trechos tocados (`create_placed_srv/uav` 1570-1590, `Views::entry` 1237, `SHAPES = 1<<22`) → port direto.
  - **Medição nos nossos logs (`b3-pool`, `sdwa`):** `distinct views kept` fica em `~9.000` entradas / `~37 MB`, **estável** — o leak grande do PR (entradas que nunca saem) **ainda não acontece**: só começa quando os `shapes of placed views` enchem (`4.194.304`). Os shapes crescem sem parar a `~10–13 mil/min` (`107.590` em ~10 min; é o padding variável), ~`2 MB/min`. No nosso FPS (`~2,3`) encheriam em **~5–6 h**; no PR (~60 fps) enchiam em 30 min.
  - **Conclusão:** o PR #58 corrige um bug real (shapes crescendo e, depois, o leak de GBs), mas **não libera RAM agora** (dezenas de MB). Vale como prevenção barata, não como ganho do Gate B3.
  - **Aplicado (não commitado):** diff do PR com uma linha de contexto ajustada (`pub(crate) const VIEW_TAG` no belobug), `descriptor.rs +228/-4`, `resource.rs +3`. `victory-gpu --lib` **`411 ok`** (`408 + 3` testes novos), clippy limpo, `cargo xtask policy` ok; `diag` e `release` recompilados (`20:15`/`20:17`). Sinal esperado na run: `shapes of placed views kept` para de crescer (antes `~12 mil/min`); `distinct views kept` segue `~9 mil`.
  - **Run `run-belobug-b3-1.log`** (`diag`, base `b3-pool` + PR #58): `23:18:13 → 23:23:37`, mundo `23:20:20`, **~3,3 min no mundo** (curta, fechada à mão); `0` OOM / device removed / `ERROR` / panic.
    - **Shapes de placed views** no mesmo minuto do mundo: `+1 min 15.866` / `+2 min 18.157` / `+3 min 19.220` contra `37.451` / `53.700` / `68.096` na `b3-pool` → **~3,5× menos**, crescimento caindo para `~1 mil/min` (antes `~15 mil/min`). Tabela de views `8.917` entradas / `11 MB` (antes `~21 MB` no mesmo ponto).
    - Memória e FPS iguais, como esperado: placa `4,3–5,3 GB`, compartilhada `5,4–6,2 GB`, privada `18,0 GB` em +3 min (`b3-pool` `17,8`), `~2,1 fps`.
    - **Conclusão:** PR #58 funciona (o padding variável era a maior parte dos shapes); sem regressão. Restam shapes novos legítimos crescendo devagar.
- **Run `run-belobug-b3-inplace.log`** (`diag`, base `b3-1` @ `08d3cd6` + `VICTORY_INPLACE_PROBE=1` + `VICTORY_INPLACE=1`): `23:27:05 → 23:43:17`, mundo `23:29:05`, **~14 min no mundo**; terminou com **ERR-017** (`host command list did not close 0x80004005`, 5ª ocorrência, todas sem Debug Layer); `0` OOM / device removed.
  - **Sonda: tudo OK na RX 5600 XT** — `ID3D12Device13` presente, `OpenExistingHeapFromAddress`/`…1` ok, leitura/escrita GPU↔CPU ok, seção `SEC_COMMIT` ok; **seção reservada (a page pool atual) recusada** `0x80070057`.
  - **Censo das janelas (150 s): `658` janelas / `2760 MB`** → só **`73` / `340 MB`** são memória privada commitada inteira (abríveis); `281` / `1144 MB` são view memory com páginas não mapeadas; `301` / `1264 MB` privada não commitada inteira ou com guarda. A page pool do título são seções **reservadas** (`3977`, `297`, `220`, `185 MB`).
  - **Em prática:** `72–80` janelas / `336–372 MB` ficaram sem cópia; recusas cresceram até `1589`. Janelas copiadas no fim: `788` / `3292 MB`.
  - **Memória (mesmo minuto vs `b3-pool`):** privada `17,5–18,2 GB` (igual), **compartilhada `6,5–6,8 GB` (+0,4–0,5 GB pior** — o heap aberto conta como memória compartilhada com a placa, a sonda já mostrava `+64 MB` para `64 MB`), placa igual (`4,8–5,2`). FPS `1,7–2,8`, igual/ligeiramente pior.
  - **Conclusão: `VICTORY_INPLACE=1` descartado** — cobre ~12 % das janelas, não reduz a RAM privada e piora a compartilhada. A parte grande (page pool) exigiria mudar o `xmem` para `SEC_COMMIT`, o que commitaria as seções inteiras (`~4,7 GB`) num PC de 16 GB: inviável.
- **Análise PR #196 (`trustno1-coder/VIctory-NVIDIA`, "small config 8 GB/16 GB", sem código):** o código é `VICTORY_TEXTURE_SKIP_LEVELS`/`_SKIP_MIN` em `resource.rs` `base_level()` (pula 1–4 mips maiores de texturas BC `>= MIN`, padrão desligado), mais launcher/docs. **Não portar:** o belobug **já tem algo mais agressivo** — `over_cap()` (`resource.rs:1301-1329`, de `VIctory-vitesse` `7ada43b6`) limita o maior lado das texturas placed streamed a **1024 por padrão, 512 a partir de 92 % do budget de VRAM e 256 a partir de 97 %** (`VICTORY_TEXTURE_MAX`, `0` desliga). Como nossa VRAM roda em `~97–108 %` do budget, as texturas provavelmente já estão em **256** boa parte do tempo (qualidade baixa; candidato a revisitar no B2b/B4). Além disso, `host textures` (`~2,7 GB`) são texturas D3D12 (`GetResourceAllocationInfo`, VRAM), **não** RAM privada: o PR mexe em VRAM, não no gargalo de RAM.
  - Também do PR: `VICTORY_TEXTURE_POOL=0` (buracos de 1,2–1,7 GB nos blocos de 64 MB) — **confirma** o nosso B3.0; e a reserva `CARD_ROOM_FOR_TARGETS` 3072 nunca é devolvida no Series S (targets estabilizam em `~1,3 GB`), eles usam `1536`. Para nós a VRAM já está no budget, então não há ganho evidente.
- **Nova frente de RAM — memória write-combined (`2026-11-27` noite, análise sem código):**
  - A linha `memory map (… regions)` (diag, a cada ~5 min) fecha a conta da RAM privada (`~17,6 GB`): heaps do título `3059 MB`, segmentos do heap do processo `1682 MB`, janelas/alocações de 4 MiB `2406 MB`, **write-combined (buffers compartilhados com a placa) `7314–8650 MB`**, outras privadas ≥1 MB `3149 MB`. **WC é o maior bloco.**
  - Nossos buffers UPLOAD vivos são pequenos (scratch das listas `171 MB`, staging de texturas `46 MB`; os `shared_buffer` das janelas são WRITE_BACK, não WC) → os ~7 GB WC são memória que o **driver** aloca para objetos nossos.
  - Grupos WC: `536 → 1079` regiões de 16 MB (`2,6 → 2,8 GB` commitados) + `85` de 32 MB (`2,4 GB`). Contagem bate com os **alocadores de comando**: `~670` host lists vivas (constantes desde o início: `630` já na carga) + `422` preludes = `~1095` ≈ `1079 + 85`.
  - Causa provável: `list.rs:225-292` — pool `IDLE` guarda até **`IDLE_MOST.0 = 512`** host lists ociosas (cada uma com 2 alocadores + 2 listas); o teto `IDLE_MOST.1 = 256 MiB` conta só o scratch, **não a memória dos alocadores**, que no D3D12 fica no pico após `Reset`. Hipótese ainda não provada.
  - **Teste sem código:** `VICTORY_LIST_POOL=0` (cada host list nova e jogada fora depois de rodar, como antes do pool). Custo previsto: CPU para criar listas (`~21 ms`/frame para ~104 listas no run 61 original; nosso frame é `~450 ms`). Sinal esperado: WC e RAM privada caem; `host lists alive` cai de `~670`.
- **Run `run-belobug-b3-listpool.log`** (`diag`, base `b3-1` + `VICTORY_LIST_POOL=0`): `23:55:08 → 00:14:33`, mundo `23:57:06`, **~17,5 min no mundo (a mais longa)**; terminou em **ERR-017** (6ª ocorrência, `0x80004005`); `0` OOM / device removed.
  - **WC:** `6348 / 6391 / 6541 MB` (mapas em +4, +9,5, +15 min) contra `7314–7546` (`b3-pool`/`b3-inplace`) → **−0,8 a −1,0 GB** (grupos de 32 MB `2,43 → 1,85 GB`, de 16 MB `2,6–2,8 → 2,15–2,37 GB`).
  - **RAM privada:** `16,7–17,5 GB` contra `17,4–18,2` → **−0,5 a −0,8 GB**; commit restante `1,5–2,3 GB` (antes `1,0–1,6`). **Compartilhada:** `5,6–5,9 GB` contra `6,1–6,8` → **−0,4 a −0,5 GB**. Placa igual (`4,7–5,2`).
  - **Custo:** mediana no mundo `515 ms/frame` contra `~450` (**+14 %**), p90 igual (`645` vs `640–800`).
  - **Listas vivas quase iguais (`~640` vs `~670`)**: as ~630 listas são **do título** (presentes desde a carga), não do pool. O pool ocioso respondia por ~1 GB de WC; os ~4 GB restantes devem estar nos alocadores das listas que o título mantém (cada uma guarda o pico de memória de comandos).
  - **Conclusão:** hipótese confirmada em parte. Ganho real (~0,6 GB de RAM, ~0,5 GB de compartilhada) com custo moderado de FPS. Próximo ganho grande exigiria código: trocar o alocador de uma lista do título que cresceu muito no `Reset`, ou um pool de alocadores só para listas em voo.
- **Teto do pool configurável (aplicado, não commitado):** `list.rs` — `IDLE_MOST` (const `512`) virou `idle_most()` lendo **`VICTORY_LIST_IDLE=<n>`** (padrão `512`, comportamento igual; `0` não guarda nenhuma) + `idle_lists()` testável + teste `idle_list_count_comes_from_the_setting`. `+31/-3`; `victory-gpu --lib` **`412 ok`**, clippy limpo, policy ok, `diag`/`release` recompilados. Próxima run: `VICTORY_LIST_IDLE=64` (sem `LIST_POOL=0`), comparar WC/RAM e ms/frame com `b3-pool` (pool 512) e `b3-listpool` (sem pool).
- **Run `run-belobug-b3-idle64.log`** (`diag`, base `b3-1` + `VICTORY_LIST_IDLE=64`, pool ligado): `00:25:41 → 00:38:23`, mundo `00:27:24`, **~11 min no mundo, fechada à mão, `0` erros** (sem ERR-017).
  - **Igual ao pool de 512:** WC `7669 / 7463 MB` (b3-pool `7314`), privada `17,4–18,0 GB`, compartilhada `6,15–6,27 GB`, placa `4,8–5,3`, listas vivas `674`, mediana `449 ms/frame` (b3-pool `449`).
  - **Leitura:** o **número** de listas ociosas não é a alavanca; o que pesa é o **reuso**. Uma host list reaproveitada serve a listas do título diferentes a cada vez, e seus alocadores sobem ao pico de todas elas; uma lista nova só cresce até o tamanho de um uso. Com `LIST_POOL=0` as ~640 listas vivas ficam menores. (Não há linha de log que prove que `VICTORY_LIST_IDLE` foi lido; o código lê no primeiro `recycle`.)
  - **Conclusão:** `VICTORY_LIST_IDLE` não ajuda → **revertido** (`git checkout`, nunca commitado; exes `diag`/`release` recompilados em `08d3cd6`). Usuário manteve o pool ligado na base (sem `LIST_POOL=0`). A troca real é `VICTORY_LIST_POOL=0` (−0,6 GB RAM / −0,5 GB compartilhada por +14 % de frame) ou código que recicle alocadores grandes.
  - **Quem segura a RAM privada (`~17,5 GB`, linha `memory, what holds it`):** janelas fora de buffers `2984 MB` em `725` (só `2081 MB` delas já copiados; `577` pedidas sem tamanho = `2308 MB`), host textures `2669 MB`, nossas alocações `1452 MB` em `1,1 M` blocos (`839 MB` em `79` blocos grandes), write-combined `2468 MB`, scratch das listas `171 MB`, snapshots `204 MB`; o resto (~7 GB) é memória do próprio título.
  - Correção de leitura do ROADMAP: `VICTORY_CARD_ROOM_FOR_TARGETS_MB` **não** é memória presa: é a folga que a fila de texturas deixa para targets ainda não criados (`resource.rs:1805-1834`). Baixá-la deixa as texturas ocuparem **mais** VRAM.
- **Run `run-belobug-err017-dred.log` (`diag` + `VICTORY_D3D12_DRED=1` + `host/close_report.rs`, `2026-11-28` `01:36:01`):** 7ª queda por **ERR-017** após ~5,5 min no mundo (`did not close (0x80004005)`). O DRED não escondeu e o `close_report` revelou lista pequena (**73 comandos**, 16 pipelines, 8 mesh fallback; memória `17.964 MB` privada, commit livre `1.090 MB`, VRAM `4.672/4.820`), ligando o último pipeline de mesh fallback que havia estourado `VICTORY_PIPELINE_WAIT_MS=1500` (`1,6 s`; padrão idêntico nas quedas 5ª/6ª/7ª).
- **Run `run-belobug-err017-wait5000.log` (`diag` + `DRED=1` + `VICTORY_PIPELINE_WAIT_MS=5000`, `2026-11-28` `02:00:16 → 02:19:07`):** `18 min 51 s` totais (**`16 min 43 s` no mundo**), **`0× ERR-017`** mesmo com `115` novos mesh fallback no mundo (`110` numa rajada em `02:17–02:18`, pico `12.436 draws/frame`) e `4` esperas > 1500 ms (`1996–2113 ms`, `0 > 5000 ms`). Regime (`02:10`): `1,9–2,2 fps`, `5.629–6.037 draws/frame`. Caiu às `02:19:07` por **OOM de memória compartilhada** (não ERR-017): na área nova as janelas saltaram para `1.004` (`4.196 MB`), shared subiu para `7.712 MB` (budget `7.474 MB`) → `33× no shared buffer (0x8007000E) size=4194304` (`host.rs:10234`) → `host GPU device removed (0x887A0007)` (`30× 0x887A0005` em UAV); VRAM dedicada estava em `4.944/4.891 MB` e commit livre `3.136 MB`.
- **Correções `df46fae` + `4854615` + `ec9e498` e Run `run-belobug-err017-fix-2.log` (`2026-11-28`, `diag` + `DRED=1` + `WAIT_MS=1500` + `TEXTURE_POOL=0` + `AMBIENT=1`):**
  - `df46fae` + `ec9e498` corrigiram o TOCTOU em `State::dispatch_mesh` (`draw.rs:3551` → `prepare_for:1458`, `allow_fallback`) que gravava `l6.DispatchMesh` com PSO fallback após timeout + virada de frame (num 1º run intermediário `run-belobug-err017-fix.log` com `df46fae`, `prepare_for` bloqueou a fase gráfica do fallback em `616 draws/frame`, corrigido em `ec9e498`); `4854615` passou a limpar `kept` em `HostHeap::release()`, descartar buffers `Placed` com `mapped_bytes == 0` e aparar pools sob `shared >= 80%`.
  - **`run-belobug-err017-fix-2.log` (`03:47:35 → 04:00:45`, `13 min 10 s` totais / `10 min 43 s` no mundo, fechado à mão):** **`0 ERROR`**, **`0× ERR-017`**, **`0× OOM`**, **`0× device removed`**. Geometria restaurada: mediana `5.270 draws/frame` (máx `9.855`), `1` indirect dropped (mediana), `1,4–2,2 fps` (máx `2,8`), `3+48` recusas (`41` únicos, ERR-019). `shared` estabilizou assim que bateu 80%: `4.673 → 6.030 → 6.021 → 6.041 / 7.474 MB` (pico `6.114 MB`, `81,8%`), com `689` janelas (`2.968 MB`) + `386` staging (`161 MB`) liberadas ao longo da sessão; `scratch spare` zerou sob pressão (`84 → 0 MB`), privada `17,8–18,5 GB`, commit livre `2,8–3,5 GB`, VRAM terminou em `4.760/4.782 MB`. *Ressalva:* na área aquecida houve apenas `4` novos mesh no mundo (`0 being made`, `waiting` máx `0,3 ms`), restando validar em sessão longa ≥ 30 min por áreas novas.
- **Port PR #241 (`828aea7`, `2026-11-28`):** `shadow.rs` `Shadow::parallel_cut` evita underflow `usize` em `release` no compare paralelo (`at.saturating_sub(...)`, `420 ok`).
- **Run `run-belobug-b3-gate-release.log` (`828aea7`, `release`, `WAIT_MS=1500` + `TEXTURE_POOL=0` + `AMBIENT=1`, `2026-11-28` `04:17:17 → 04:36:22`):** `19 min 05 s` totais (**`16 min 45 s` no mundo**; usuário pulou cutscenes e avançou até o **mundo externo**).
  - **ERR-017 (`0x80004005`) validado como corrigido em `release`:** **`0× 0x80004005`**, **`0× another kind of pipeline`**, **`0× device removed`**, **`0× shader does not translate`**, mesmo com **`79` novos mesh fallback no mundo** (incluindo rajada de **`23` em 9 s** às `04:35:38–04:35:47` e `6` frames com `being made > 0`).
  - **FPS real de `release` (`172` amostras no mundo):** mediana **`2,20 fps` (`450,7 ms/frame`)**, média `2,05 fps`, p75 `2,30 fps`, máx **`2,80 fps`** (`353,8 ms`); divisão mediana em série (`RELAY=0`): `118,2 ms` preparing + `202,2 ms` GPU + `110,6 ms` copy-back; mediana `4.085 draws/frame` (máx `10.099`) e `0` indirect dropped; recusas `3+50`.
  - **Desfecho ao entrar no mundo externo (`04:36:22`):** **OOM `0x8007000E`**, não ERR-017 — `41× WARN no upload buffer (0x8007000E)` (`40× 4 MiB` + `1× 256 KiB`), encerrando em `did not close (0x8007000E)` com `close_report`: **`shared 7.730 / 7.474 MB`** (`+256 MB`), **`card's own 5.008 / 4.758 MB`** (`+250 MB`), `19.448 MB` privada (`379 MB` livres, `1.736 MB` commit livre), `mesh_chunks` pico `1.401 MiB` (`755,8 MiB` no fim) e `135 MB` de texturas no último frame.
- **Commit `d5b52e7` (`rdna1/landing-reclaim-pressure`, `2026-11-28`):** em `list.rs`/`host.rs` (`Detached::release_tables` → `HostList::release_on_landing`), limpa `_uploads`, `deferred.copies` (`Arc<Shadow>`), `scratch.chunks` e `mesh_scratch` logo no landing (sem esperar `bury_lag`); em `shared_pressure.rs` + `mesh_scratch::trim_free`, reduz `bury_lag` (`64 → 16`) e `SPARE` (`→ 32 MiB`) sob `shared >= 80%` e retira `FREE_CHUNKS` sob pressão de `shared` ou VRAM (`>= 100%` do budget) (`423 ok`, `diag`/`release` recompilados).
- **Run `run-belobug-b3-outer-release.log` (`d5b52e7`, `release`, `WAIT_MS=1500` + `TEXTURE_POOL=0` + `AMBIENT=1`, `2026-11-28` `04:56:54 → 05:20:09`):** `23 min 15 s` totais (**`21 min 08 s` no mundo**), sendo **`2 min 41 s` dentro do mundo externo** (`05:17:28 → 05:20:09`, até `8.990 draws/frame`, pico global `11.845 draws` / `193,7 MB` tex, picos finais `121,4 MB` tex / `219 MB` cópias). **`0× ERR-017` (`0x80004005`)**, **`0× panic`**, **`0× shader does not translate`**, VRAM dentro do budget o run inteiro (**`4.737 / 4.780 MB`**, `0/30` amostras ≥ 100%); `mesh_chunks` esvaziou no landing (`1.055,8 → 275,5 MiB`) e terminou em **`490,8 MiB`** (`live=446,2`, `free=44,5`, **`retiring=0,0`**). FPS real (`213` amostras no mundo): mediana **`1,7 fps`** (`604,7 ms/frame`), máx `3,4 fps`. Até `05:16:40` (`19,8 min`), `shared` estava estável em `5.865 / 7.474 MB` (`78,5%`); nos 3,5 min do mundo externo deu um salto de **`+1.865 MB`** e fechou aos `23 min 15 s` por **OOM DXGI `shared 7.730 / 7.474 MB`** (`103,4%`; `626 MB` livres / `2.073 MB` commit) → `3× no shared buffer` (8 MiB) + `11× no upload buffer` (4 MiB) `0x8007000E` → `device removed` (`0x887A0005`/`0x887A0007`).
- **Commit `8dd7d17` (`rdna1/shared-pressure-xray-throttle`, `2026-11-28`):** em `host/shared_pressure.rs`, `host.rs`, `host/send.rs`, `shadow.rs`, `texture.rs` e `draw.rs`, adiciona log periódico `"shared memory pressure"` a cada 10 s em `release`/`diag` quando `shared >= 80%` (breakdown completo: `shadow`, `loose`, `snap`, `staging`, `scratch`, `SPARE`, `send::SPARE`, `mesh_chunks`, `retired`), cria patamar crítico em **`90%`** de `shared`, aperta `texture::let_go_idle` e `shadow::let_go_idle` (`1000 ms`/`2` frames em 80% e `500 ms`/`1` frame em 90%), acopla `shared >= 80%/90%` em `prefetch_limit` (`64`/`16 MiB/frame`) e adia novos staging buffers especulativos ao atingir `90%` (`426 ok`, `release`/`diag` recompilados).

---

## 10. Próximos passos e plano

Desde `2026-11-27`, a frente ativa é `D:\victory-belobug` (branch `rdna1` @ `8dd7d17`), seguindo os marcos e a ordem definida em **[ROADMAP.md](ROADMAP.md)**:
1. **Concluídos:** **B0** (`e5d1179`, `c6bff4d`, `92f5ef2`), **B1** (`run-belobug-diag-debug-ss.log`) e **B2a** (`9f48026`, `8082e90` — recusas `265–301 → 39`).
2. **Em foco agora — B3 (RAM 16 GB e VRAM 6 GB):** testar switches sem código + portar correções direcionadas de RAM/VRAM do `trustno1-coder/VIctory-NVIDIA` (ver detalhes em `ROADMAP.md`).
3. **Em seguida — B2b (completude de shaders/instruções, D3D12 e iluminação):** fechar os `28` PS restantes (`ERR-019`, padrão `if/else` com BDDs em `structure.rs` / candidatos a cabelo), resolver `ERR-029` (`id=538`), `ERR-017` e melhorias de iluminação (`ambient.rs` / RT).
4. **Por fim — B4 (FPS e rebase):** medir `release` quente com folga de memória, reativar `VICTORY_RELAY=1`, avaliar otimizações de FPS e `git rebase a-publier`.

*(Histórico preservado da frente anterior `victory-rdna1`: etapas a/b em `fb5b9a7`, c/d/e, M1 `d61dcad`+`d41d14c`, M2 `bb74b83`+`590146f` e M3 `072a5ce` estão documentadas nos §8 e §9.1–§9.7 acima.)*

---

## 11. Frentes paralelas: `xcl` e `the title`

**`D:\xcl` (XCL):** roda jogos GDK de Xbox Series no Windows sem emulação de CPU; substitui `kernelx`, XGameRuntime, D3D12.X etc. e recompila RDNA2 → HLSL → DXIL. Workspace Rust (`crates/xcl`, `tests/testtitle`, `tests/testgamedll`). Tem `AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md` e `HANDOFF.md` (status longo; pesquisar em vez de ler tudo). Regras próprias: só modelos frontier escrevem PRs; nunca rodar `cargo fmt` no crate; PR de runtime exige `scripts/smoke.ps1` em `main` e no head; testes com `.\scripts\test.ps1` ou `cargo test --workspace -- --test-threads=4`. Upstream oficial mudou de `ivall/xcl` para `xcl-dev/xcl` (visto em `95cb3c0`: `#1941` cache two-pass, `#1986` lotes de upload de 256 texturas / 32 MiB; e a issue `#529` trata do plano de *pass-through VS* para GPUs sem mesh shaders como RX 5000, ainda não implementado na `main`). Local em `e1d84b7`; `D:\xcl-data` vazio; **nunca rodado** nesta máquina. Usado como referência no README do VIctory.

**`D:\the title\the title`:** template de port do build Xbox Series: `make_game.py` extrai e traduz shaders (RDNA2 → SPIR-V/Vulkan), exporta assets e compila `runtime/` (loader PE com shims). C/C++ + Python. Regras próprias no `AGENTS.md` (que referencia `ItsNotRexed/the title`, enquanto o remote git local aponta para `<project>/the title`): zero dados do jogo (`scripts/check_no_game_data.py`), sem chaves/decriptação, nada online, “fix, don't disable”, reivindicar trabalho na issue de coordenação antes de abrir PR. **Bloqueio local:** precisa de Python instalado. Não testado.

Decisão: ambas ficam como alternativas; o foco é `victory-rdna1` porque já chega à gameplay na RX 5600 XT.

---

## 12. O que foi descartado e por quê

| Ideia | Onde | Motivo |
|---|---|---|
| G1 — orçamento fixo de texturas | `victory-mesh` `4cdbb15` | Apagou a arte do loading e não conteve `mesh_scratch`/`list_scratch`/`loose` |
| Opção A — lazy + LRU feitos à mão | `victory-mesh` `3a6c7d0` | O `fxceless/victory-fork` já tinha pronto (Rota 2) |
| `MESH_SPARE` em `victory-fx-mesh` | Rota 2 | Frente migrou para `victory-rdna1` (PR #3 já trazia `FREE_CHUNKS`) |
| `VICTORY_EARLY_TEXTURES_MS=12` | Rota 2 | Travava o loading no lock `title_memory_reading`; usar `0` |
| Atacar `s_pack_ll_b32_b16` primeiro | `victory-rdna1` | No frame 6380 são só 9 dispatches; FSPX tem 1220 |
| Suspeitar de `slot=0x1c8` | `victory-rdna1` | É criação de PSO gráfico, não compute |
| Cache frio como causa da tela preta | Fase 1 | Com cache quente ainda havia tela preta |
| `VICTORY_BVH_HOLD=1` (no upstream fxceless) | README | Perde a luz indireta |

---

## 13. Ferramentas, toolchain e perfis de build

- **Rust** `1.98.1` via `rust-toolchain.toml`; **Windows SDK** `10.0.26100.0` com DXC 1.9.
- **Perfis (`Cargo.toml` do VIctory):**
  - `release` — `debug = "line-tables-only"`, sem ferramentas de diagnóstico; saída `target\release\victory.exe`.
  - `diag` — herda de `release` + feature `diagnostics`: `cargo build --profile diag -p victory --features diagnostics` → `target\diag\victory.exe`. Necessário para `VICTORY_CAPTURE*`, `VICTORY_PROFILE`, `VICTORY_D3D12_DEBUG` etc.
  - `dev` — dependências com `opt-level = 2`.
- **`cargo xtask policy`** — checa a política de assets (zero dados do jogo); `cargo xtask install-hooks` instala o hook de commit.
- **Subcomandos do `victory.exe`:** `inspect`, `census`, `lib-exports`, `shader-info`, `translate [--validate] [--pipelines] [--warm all] [--jobs N]`, `mesh-census` (nas branches com `mesh-compute-fallback`), `run <exe> [--execute] [--console series-x|series-s] [--unimplemented trap|zero] [--strict]`, `config`.
- **Análise:** PowerShell/.NET (`[IO.File]::ReadAllText`, `System.Drawing` para PNG) e Git Bash (`iconv`, `grep`). Sem Python.
- **Cache dirs:** `D:\victory-data\cache` (victory/victory-mesh), `cache-fx` (victory-fx-mesh), `cache-rdna1` (victory-rdna1), `cache-belobug` (victory-belobug). Separados porque os forks usam chaves de cache diferentes (`view_heap_limit`, opções de shader). O cache de shader é chaveado no código do tradutor: um build que não mexe no tradutor começa quente.

---

## 14. Variáveis de ambiente `VICTORY_*`

Cada uma é descrita num comentário onde é lida no código. Lista das usadas ou relevantes nesta linha de trabalho:

**Caminhos e modo**
| Variável | Efeito |
|---|---|
| `VICTORY_GAME_DIR`, `VICTORY_CACHE_DIR`, `VICTORY_DATA_DIR` | Pastas do jogo, cache e dados (sobrescrevem `victory.toml`; estão setadas globalmente) |
| `VICTORY_DISPLAY_MODE=1920x1080` | Modo de vídeo informado ao título |
| `VICTORY_LOG=<alvo>=debug,...` | Nível de log (release loga `info`+) |

**Memória e texturas**
| Variável | Efeito |
|---|---|
| `VICTORY_TEXTURE_BUDGET_MB` | Orçamento de texturas dentro do budget DXGI (PR #507) |
| `VICTORY_TEXTURE_ROOM_PERCENT` | % do budget acima do qual texturas esperam (padrão 90) |
| `VICTORY_TEXTURE_NO_WAIT=1` | Refresh de textura não espera o título remapear memória |
| `VICTORY_EARLY_TEXTURES_MS` | Tempo por frame para texturas antecipadas (usar `0`; `12` travava) |
| `VICTORY_CARD_BUFFERS_MB`, `VICTORY_CARD_BUFFERS_MIN_MB` | Teto/piso das cópias de buffers do título na VRAM |
| `VICTORY_LEVELS_ON_DEMAND=1` | Só aloca os mips que o título preenche (off) |
| `VICTORY_FULL_CARD_PASS=0`, `VICTORY_CARD_ROOM_FOR_BUFFERS=1` | Comportamento quando a placa está cheia |
| `VICTORY_PLACED_TEX=1` | Texturas placed em heaps de 64 MiB |
| `VICTORY_MESH_FREE_MB` | Teto de chunks de mesh livres guardados (`FREE_CHUNKS`, padrão 128; PR #3) |
| `VICTORY_COMPOSE_PLANES=0` | Desliga a composição dos planos do Present (B2, `fb5b9a7`) e volta a mostrar só o plano 0; padrão: ligada |
| `VICTORY_MESH_INDIRECT_MB` | Buffer de saída de cada mesh indireto (padrão **16**, 4–256, potência de 2; `d41d14c`). 8 não recomendado (layout de 68 dwords ≈ 230 grupos) |
| `VICTORY_MESH_DATA_CHUNK_MB` | Piso do chunk de Data do mesh fallback (padrão 4, 1–64; `d61dcad`). Commands tem piso fixo de 256 KiB |
| `VICTORY_MEMORY_LOG_SECS` | Intervalo da linha `memory:` (padrão 10 s; `0` desliga; `d61dcad`) |

**Submissão e sincronização**
| Variável | Efeito |
|---|---|
| `VICTORY_LATE_WAIT`, `VICTORY_LATE_WAIT_LISTS` | Envia submissões antes de esperar a placa; nº de listas em voo (testar `8`/`32` contra o `mesh_chunks`) |
| `VICTORY_RELAY` | Thread que finaliza resultados quando a placa termina (padrão `2` no fxceless) |
| `VICTORY_WIDE_BACK=1` | Copy-back mais largo |
| `VICTORY_ASYNC_SUBMIT=1`, `VICTORY_QUEUE2=1`, `VICTORY_ASYNC_PRESENT=1` | Submit em thread própria; fila de cópia; present atrás da fila |
| `VICTORY_INDIRECT_WINDOW=1`, `VICTORY_INDIRECT_WINDOW_CHECK=1` | Draw windows (já causaram perda de device; não combinar com `VICTORY_CARD_FETCH_INFLIGHT`) |
| `VICTORY_COPY_PLAIN=1`, `VICTORY_FILL_WAIT=1`, `VICTORY_MERGE_GAP`, `VICTORY_MERGE_RUNS` | Cópias in-place; espera de fills; junção de bytes (não exato) |
| `VICTORY_PIPELINE_WAIT_MS` | Espera por frame pela criação de pipelines (padrão 500; sugerido 1500 para dar tempo na entrada da cena) |
| `VICTORY_FAST_CORES=0`, `VICTORY_DISK_CORES=slow`, `VICTORY_EFFICIENCY_MODE=1` | Afinidade de núcleos / modo de eficiência |
| `VICTORY_DRIVER_WATCH=0` | Desliga o watch do log de eventos do driver |
| `VICTORY_VIEW_GUARD=0`, `VICTORY_PAGE_WRITES`, `VICTORY_DSTORAGE_RETRIES` | Guarda de views de página, writes do storage, retries |
| `VICTORY_SHADER_OPT=0`, `VICTORY_SHADER_LOOP_LIMIT=<n>`, `VICTORY_WAVE_WIDE=1` | Otimização de shader, limite de loops, barrier wave64 |
| `VICTORY_AMBIENT` | Introduzida no Lote B (luz ambiente) — ver comentário no código |

**Diagnóstico (só build `diag`)**
| Variável | Efeito |
|---|---|
| `VICTORY_CAPTURE=<dir>` + `VICTORY_CAPTURE_FRAMES=<lista>` | Salva frames apresentados (potências de 2 ou a lista) |
| `VICTORY_CAPTURE_WORLD=1`, `VICTORY_CAPTURE_WORLD_EVERY=64` | Captura frames do mundo (padrão a cada 8; cada captura custa ~235 ms) |
| `VICTORY_DUMP_TARGETS=1` | Salva todos os render targets dos frames capturados |
| `VICTORY_DUMP_AROUND=<hash>,…` | Só `diag`, frames listados: lê as texturas que cada dispatch desses programas escreve por UAV **antes e depois** dele; salva `frame-N-around-<hash>-<k>-before\|after-<recurso>-WxH-fF.png` e a linha `DUMP before/after` no `frame-N-ops.txt` (até 32 por frame). Commitado em `590146f` |
| `VICTORY_SKIP_PIPELINES=<hash>,...` | Omite draws/dispatches com esses shaders |
| `VICTORY_GPU_TIMING=1`, `VICTORY_FRAME_LOG`, `VICTORY_CARD_METER`, `VICTORY_PROFILE=1` | Medição de tempo |
| `VICTORY_D3D12_DEBUG=1`, `VICTORY_D3D12_GBV=1`, `VICTORY_D3D12_DRED=1`, `VICTORY_D3D12_WARP=1` | Debug layer, GPU validation, DRED, adaptador de software |
| `VICTORY_STACKS`, `VICTORY_WATCH`, `VICTORY_KEYS`, `VICTORY_CRASH_SAVE`, `VICTORY_AUDIO_CAPTURE`, `VICTORY_XMA_DUMP` | Depuração geral |

---

## 15. Compilar e testar

Na pasta do repositório ativo (`D:\victory-belobug`):

```powershell
cargo check --workspace --all-targets
cargo check --workspace --all-targets --features diagnostics
cargo build --release -p victory
cargo build --profile diag -p victory --features diagnostics
cargo xtask policy
cargo clippy --workspace --all-targets
cargo test -p victory-shader --lib -- --test-threads=1
cargo test -p victory-gpu --lib -- --test-threads=1
cargo test --workspace --no-fail-fast
```

**Armadilhas conhecidas:**
- `victory-gpu --lib` **falha em paralelo** por estado global compartilhado: usar `--test-threads=1`.
- Em `D:\victory-rdna1` (frente arquivada), `fspx_programs_run_with_the_hardwares_dot_products` falha na RX 5600 XT (bug RDNA1 `#1782`); em `D:\victory-belobug`, `emit/dot.rs` é incondicional na branch `rdna1`.
- `cargo xtask policy` deve passar antes de qualquer commit (zero dados do jogo; limite de 512 KiB por arquivo).
- Exe em caminho novo → avisar o usuário sobre firewall antes de rodar (§18).
- Variáveis globais `VICTORY_*_DIR` sobrescrevem o `victory.toml`.
- Em `D:\xcl`: nunca `cargo fmt` no crate; `Get-Content`/`Set-Content` corrompem UTF-8.

---

## 16. Rodar o jogo

O agente **não** roda `--execute` (o shell dele roda num desktop isolado). O usuário roda no próprio PowerShell, gravando o log com `Tee-Object`. Exemplo (Series S, `D:\victory-belobug`, build `diag` com D3D12 Debug Layer):

```powershell
Set-Location D:\victory-belobug
$env:VICTORY_CACHE_DIR = "D:\victory-data\cache-belobug"
$env:VICTORY_PLANES = "1"
$env:VICTORY_DISPLAY_MODE = "1920x1080"
$env:VICTORY_TEXTURE_BUDGET_MB = "1024"
$env:VICTORY_CARD_BUFFERS_MB = "256"
$env:VICTORY_MESH_FREE_MB = "128"
$env:VICTORY_LATE_WAIT_LISTS = "32"
$env:VICTORY_PIPELINE_WAIT_MS = "1500"
$env:VICTORY_PIPELINE_WORKERS = "3"
$env:VICTORY_RELAY = "0"
$env:VICTORY_D3D12_DEBUG = "1"
.\target\diag\victory.exe run <game dir>\the retail executable --execute --console series-s *>&1 | Tee-Object D:\victory-data\run-belobug-diag-debug-ss.log
```

- Series X: omitir `--console` (é o padrão) ou `--console series-x`.
- Build `release`: `.\target\release\victory.exe` (sem as variáveis de captura).
- O menu inicial espera o botão **A** (teclado: Enter).
- Sem `--execute`, o `run` só confere imports (útil como teste seco).
- Teclado como pad: WASD/IJKL sticks, setas D-pad, Enter/Backspace/X/Y = A/B/X/Y, Q/E e Z/C ombros/gatilhos, Esc = Menu, Tab = View.
- Saves, configurações e `crashes.log` ficam em `D:\victory-data\data`.

---

## 17. Analisar logs e capturas

**Logs (`D:\victory-data\run-*.log`)** são UTF-16LE, com códigos ANSI e quebra de ~80 colunas do `Tee-Object`.

PowerShell (quando o jogo **já fechou**; se o `Tee-Object` ainda estiver aberto, `ReadAllText` dá erro de arquivo em uso — ao vivo use `Get-Content`):
```powershell
$t = [IO.File]::ReadAllText("D:\victory-data\run-rdna1-x.log", [Text.Encoding]::Unicode) -replace "\x1b\[[0-9;?]*[A-Za-z]", ""
($t -split "`n") | Select-String "present planes"
```

Git Bash:
```bash
iconv -f UTF-16LE -t UTF-8 /d/victory-data/run-rdna1-x.log | sed 's/\x1b\[[0-9;?]*[A-Za-z]//g' | grep -n "present planes"
```

**Linhas úteis para procurar:** `present planes`, `GPU/system OOM`, `mesh_chunks=`, `vram=`, `memory.load_percent`, `device removed`, `DEVICE_RESET`, `host pipeline refused`, `host mesh fallback pipeline refused`, `shader does not translate`, `malformed shader`, `unknown root type`, `descriptor neither loaded nor built`, `descriptor changed after loading`, `dispatches=… dispatched=…`, `draws/frame`, `being made`, `dropped`.

**Capturas (`D:\victory-data\capture-rdna1\`):** `frame-N.png` + `frame-N-ops.txt` (lista de operações do frame). Falhas aparecem como `DROPPED compute <hash>`; cruzar com `hash=<h>` + `error=` no log para contar por causa. Para PNG, usar PowerShell + `System.Drawing` (ex.: máximo RGB para saber se o frame é preto).

---

## 18. Firewall e caminhos de executáveis

Ao compilar ou usar um executável num caminho novo, avisar o usuário para criar regras **Inbound e Outbound Block** antes de rodar. Regras confirmadas:
- `D:\victory-mesh\target\release\victory.exe` (e `diag`, `D:\victory`, `D:\xcl`, `<game dir>\the retail executable` — configuradas no início)
- `D:\victory-fx-mesh\target\release\victory.exe`
- `D:\victory-rdna1\target\release\victory.exe`
- `D:\victory-rdna1\target\diag\victory.exe`
- `D:\victory-belobug\target\release\victory.exe` (Inbound + Outbound Block confirmados em `2026-11-27`)
- `D:\victory-belobug\target\diag\victory.exe` (regra opcional sugerida em `2026-11-27`; confirmar antes de rodar `diag`)

Recompilar no mesmo caminho não exige regra nova.

---

## 19. Glossário

- **Mesh compute fallback** — mesh shaders do título executados como compute (a RX 5600 XT não tem mesh shaders).
- **FSPX / ACCC** — partes de programa compiladas pelo ACO (compilador AMD) embutidas nos shaders do título; usadas pelo FSR4 e por muitos outros computes.
- **`mesh_chunks`** — buffers de scratch (Data + Commands) do `indirect_mesh_fallback`.
- **`RELEASING` / `RELEASE_DELAY`** — fila que adia a liberação de chunks por 128 resets de lista.
- **2B** — telemetria de memória no OOM. **S1** — promoção do formato `R9G9B9E5`. **1A** — duas root signatures no fallback. **G1** — orçamento fixo de texturas (descartado).
- **Opção B** — conjunto de variáveis de ambiente que destravou o loading na Rota 2.
- **Rota 1 / Rota 2** — `victory-mesh` (merge Marvisak + EduBertozzi) / `victory-fx-mesh` (fxceless + mesh fallback).
