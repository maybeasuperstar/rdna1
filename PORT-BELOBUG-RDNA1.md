# PORT-BELOBUG-RDNA1.md — Auditoria e plano de port da camada RDNA1 sobre o Belobug

> **Data:** `2026-11-27` (muito antes da nova sessão: todas as consultas de GitHub e código abaixo já foram feitas e confirmadas; não precisa repetir).
> **Objetivo:** testar e manter uma camada RDNA1 desacoplada (RX 5600 XT, 6 GB VRAM, 16 GB RAM, `wave64`, **sem mesh shaders em hardware**, driver `32.0.21045.29003`) em cima de `D:\victory-belobug` (`Belobug/VIctory-Belobug-AMD`, branch `a-publier` @ `4eb6cfd`), mantendo `D:\victory-rdna1` (`072a5ce`, M3 em andamento) intocado.

---

## 1. Estado pronto em `D:\` (clonado em `2026-11-27`)

| Pasta | Repositório / branch / HEAD | Observações importantes |
|---|---|---|
| `D:\victory-belobug` | `https://github.com/Belobug/VIctory-Belobug-AMD.git`, `a-publier` @ **`4eb6cfd`** (`d18b9aa`, `d3cf70d`) | **607 commits à frente** de `fxceless 0b0074e` (4 atrás). Mesmo `4eb6cfd` da branch `a-publier` de `<owner>/VIctory-Belobug-AMD`. Working tree limpo; **ainda não compilado** e **sem regra de firewall**. |
| `D:\victory-dexnom` | `https://github.com/DexNom/VIctory.git`, `main` @ **`8114ff7`** (`64bd58f`, `f08fee5`) | *"DexNom RayTime"* (AMD Radeon + RT + FSR 4.1.2). **Não tem** `mesh_fallback`, **não tem** `mesh_indirect.rs` e **não tem** `compose.rs`. Working tree limpo; **ainda não compilado**. |
| `D:\victory-rdna1` | `<owner>/victory-rdna1`, `rdna1` @ **`072a5ce`** | 5 commits locais sem push sobre `origin/rdna1` (`de5f227`): `d61dcad` (M1 F1+F2), `d41d14c` (M1 F3), `bb74b83` (ERR-018), `590146f` (`VICTORY_DUMP_AROUND`), `072a5ce` (E15a+E15b). No `run-m3a-ss.log`, a tela saiu de preta para cinza uniforme (centro 68; hipótese de auto-exposure); `b17da299…` ainda apaga a cor 720p e `64ad8e…` satura HDR em 64.000. |

---

## 2. Auditoria do GitHub (`Belobug/VIctory-Belobug-AMD`, `2026-11-27`)

- **PRs de mesh fallback / RDNA1:** **0** (abertos, fechados ou mergeados).
- **Issues abertas pedindo suporte (sem código):**
  - **`#501`** (`2026-11-27`): usuário de RX 5600 XT tentou spoofing com `VKD3D_CONFIG=software_mesh_fallback` → passou do check inicial, mas ficou em tela preta/branca (`0 draws/frame`) e deu crash `0xc0000005`.
  - **`#488`** (`2026-11-27`) e **`#177`**: pedidos de suporte para RX 580 / RX 5600 XT / GTX 10xx.
- **PRs abertos no Belobug que ainda NÃO estão em `a-publier` (`4eb6cfd`) e interessam:**
  - **`#449`** (1 arquivo, `list.rs`): *Fix black world rendering by legalizing host barrier states* (`before_legal`/`after_legal` + pular no-op em `host_barrier` — relato de mundo renderizado na RX 7900 XT).
  - **`#451`** (2 arquivos, `shadow.rs`): cache lock-free `ExactStore` + pool com quarentena de GPU para `shadow::exact()`.
  - **`#453`** (15 arquivos): melhorias Radeon + placed textures graváveis (RX 6950 XT 6,3 → ~19 fps).
  - **`#148`**: leitura de raw buffer view do heap por índice (Radeon 8060S).
  - **`#306`**: `play.ps1 -Vram8GB` (preset 8 GB RDNA2, útil como referência para ajustar 6 GB).
- **Referências externas de mesh fallback:**
  - `Marvisak/VIctory` **PR `#961`** (atualizado em `2026-11-27`, 18 arquivos, `+4132/-68`): base do mesh compute fallback (que já temos integrada + corrigida com M1 em `D:\victory-rdna1`).
  - `Marvisak/VIctory` **PR `#1648`** (27 arquivos): alternativa de emulação de mesh por compute + unpack vertex em SM 6.6.
  - `xcl-dev/xcl` **Issue `#529`**: plano de pass-through VS para RDNA1/GTX 10 (aberto).

---

## 3. Auditoria de código: `D:\victory-rdna1` vs. `D:\victory-belobug` (`a-publier` @ `4eb6cfd`)

### Já existe no `Belobug` (`a-publier`) — **NÃO re-portar**
| Item do `victory-rdna1` | Onde já está em `D:\victory-belobug` |
|---|---|
| `fb5b9a7` (`PresentX` multi-plano Series S) | `crates/victory-gpu/src/compose.rs` + `RetailPlane` em `queue.rs` (**ligar com `VICTORY_PLANES=1`**) |
| S1 (`R9G9B9E5` formato 67 → RGBA16F) | `crates/victory-gpu/src/resource.rs:267` |
| E1 (`ERR-002`: `s_bfm` / `s_mov_b64` literal) | `crates/victory-shader/src/resource.rs` |
| E2 (`ERR-003`: `made_raw` MUBUF) | `crates/victory-shader/src/resource.rs:1477` |
| E3 (`ERR-004`: `src_scc` / `Operand::Const(253)`) | `crates/victory-shader/src/emit/lower.rs:4128` |
| Otimizações de CPU/RAM/AMD (607 commits) | `safecopy.rs`, `port*.rs`, `pool.rs`, `residency.rs`, `texback.rs`/`texlate.rs`/`texstore.rs`, `tdr.rs`, `#324`, `#351`, `#336`, `#348` |

*(Nota de tamanho: no Belobug, `emit/lower.rs` tem 602,3 KB — não há trava de 512 KiB no `xtask` impedindo o arquivo atual, mas ainda assim vale manter código RDNA1 em módulos filhos para facilitar rebases futuros.)*

### Falta ou quebra na RX 5600 XT no `Belobug` (`a-publier`) — **vai na camada RDNA1**
1. **Mesh Compute Fallback + M1 (`d61dcad` + `d41d14c`)**: totalmente ausente (`mesh_fallback = 0`, `mesh_as_compute = 0`; `pipeline/host.rs:449` recusa quando `!host()?.mesh_shaders()`).
2. **E4 (`ERR-005`: `v_dot4*_i32_i8`) — BLOQUEIO CRÍTICO DE RDNA1:** o Belobug emite `dot4AddPacked.i32` (`crates/victory-shader/src/emit/lower.rs:8782, 8818`), que falha na RX 5600 XT (bug `#1782`). **Substituir/desviar para o nosso `emit/dot.rs` manual** de `D:\victory-rdna1`.
3. **ERR-018 (`SAMPLER_HEAP_DIRECTLY_INDEXED`)**: `crates/victory-gpu/src/pipeline/host.rs:1066` ainda liga o flag incondicionalmente em toda root signature. Portar `uses_sampler_heap(dxil)` (`SFI0` bit `0x400_0000`) + aviso `once!` em `draw.rs` do commit `bb74b83`.
4. **Belobug `#449` (barreiras em `list.rs`)**: legalização `before_legal` / `after_legal` + pular no-op em `host_barrier` + `ensure_state` (ainda em PR aberto).
5. **Shaders Fase 2 (`E5`, `E8`–`E14`, `E15a`, `E15b`) — NÃO portar na 1ª rodada:** todos estão ausentes no Belobug (`native.rs` sem `add_implicit_heap`/`add_fspx_heaps`/`le32(e, 16)`, `ir.rs` `parked()` com `< 105`, `resource.rs:997` `high_half` só com `s_addc_u32`, `lower.rs` sem `s_pack_*` e recusando `dmask != 0xF`). **Importante:** testar primeiro **só com os itens 1–4**, porque o Belobug já renderiza o mundo 3D em RDNA2/3/4 sem E5–E15b. Só portar E5–E15b se algum shader continuar quebrando a imagem na RX 5600 XT.

---

## 4. Pontos de encaixe exatos já mapeados em `D:\victory-belobug`

- **Espaços DXIL (`crates/victory-shader/src/emit/shader.rs:8-15`):** `USER_DATA_SPACE = 0`, `SAMPLER_SPACE = 0`, `ROOT_CBV_SPACE = 1`, sem `MEMORY_SPACE` ⇒ **`MESH_OUT_SPACE = 2` e `MESH_COMPUTE_SPACES = 8` encaixam sem colisão**, idêntico ao `D:\victory-rdna1`.
- **Quarentena por fence e budget (`crates/victory-gpu/src/host.rs`):**
  - `retire<T: 'static>(object: T)` na linha `577`, `retire_resource(ID3D12Resource)` na `591`, `bury(finished)` na `620`;
  - `HostList::budget()` na linha `7339` (estender `BUDGET_WORDS` para 5 para os contadores asked/dropped do F3);
  - `Host::mesh_shaders()` na linha `4169` (adicionar `mesh_fallback()`).
- **Pipeline (`crates/victory-gpu/src/pipeline/host.rs`, `pipeline.rs`, `shader_cache.rs`):**
  - `HostPipeline` na linha `379`, check de recusa na `449`, `mesh_pipeline` em `681` e `947`, `root_signature` na `1066`;
  - Adicionar cache `VMFE` em `shader_cache.rs` e `mesh_fallback()` em `pipeline.rs`.
- **Draw (`crates/victory-gpu/src/draw.rs`):**
  - `bind()` na linha `1540` (separar `bind_as()` para o passe compute do mesh fallback ler os root arguments gráficos para os bindings de compute; **atenção:** conferir interação com `port.rs` / `port_descriptors.rs` do Belobug);
  - `dispatch_mesh()` na linha `3267` e `execute_indirect()` (ramo `MESH = 10`) na linha `3968`.

---

## 5. Plano de execução desacoplado (3 commits limpos sobre `a-publier`)

Manter `a-publier` intocada em `D:\victory-belobug` (para poder atualizar do upstream sem dor) e trabalhar na branch **`rdna1`** criada a partir dela, isolando ao máximo em arquivos próprios para evitar conflitos em `host.rs` (505 KB) e `lower.rs` (602 KB):

1. **Commit 1 — `rdna1/shader-compat` (`victory-shader`):**
   - Copiar de `D:\victory-rdna1`: `emit/dot.rs`, `emit/mesh_vs.rs`, `emit/mesh_compute_tests.rs`.
   - Ganchos mínimos em `emit/shader.rs` (`MESH_OUT_SPACE = 2`, `MESH_COMPUTE_SPACES = 8`), `emit/lower.rs` (trocar `dot4AddPacked.i32` por `dot.rs` + suporte `mesh_as_compute`) e `emit/mod.rs` (`translate_mesh_as_compute`).
   - **Gate:** `cargo test -p victory-shader --lib -- --test-threads=1` verde (incluindo `dot4` manual e `mesh_compute_tests` na RX 5600 XT).

2. **Commit 2 — `rdna1/gpu-fixes` (`victory-gpu`):**
   - Portar `ERR-018` (`uses_sampler_heap` via `SFI0` em `pipeline/host.rs` + aviso `once!` em `draw.rs`) e `Belobug #449` (`host_barrier` + `ensure_state` em `list.rs`).
   - **Gate:** testes do `victory-gpu` (`--test-threads=1`), `clippy` e `cargo xtask policy` verdes.

3. **Commit 3 — `rdna1/mesh-fallback-m1` (`victory-gpu`):**
   - Criar `crates/victory-gpu/src/mesh_scratch.rs` dedicado (extraído do `host.rs` de `D:\victory-rdna1` já com **F1** pisos 256 KiB / 4 MiB + **F2** `RetiredMeshChunk` via `host::retire()` + telemetria periódica) em vez de inflar o `host.rs` de 505 KB.
   - Trazer `crates/victory-gpu/src/mesh_indirect.rs` + `tests.rs` (já com **F3**: `VICTORY_MESH_INDIRECT_MB=16` e contador de grupos descartados).
   - Ligar os ganchos mínimos em `lib.rs`, `host.rs`, `pipeline.rs`, `pipeline/host.rs`, `shader_cache.rs`, `draw.rs`.
   - **Gate:** `victory-gpu --lib -- --test-threads=1`, `cargo clippy --workspace --all-targets`, `cargo xtask policy` e `cargo build --release -p victory` verdes.

---

## 6. Regras antes do 1º teste no jogo (`D:\victory-belobug`)

1. **Firewall (`AGENTS.md` §1.6):** avisar o usuário para criar regras **Inbound + Outbound Block** para `D:\victory-belobug\target\release\victory.exe` (e `diag`, se compilar).
2. **Cache separado:** usar `$env:VICTORY_CACHE_DIR = "D:\victory-data\cache-belobug"` (não misturar com `cache-rdna1`).
3. **Flags para Series S + 6 GB/16 GB:**
   - `$env:VICTORY_PLANES = "1"` (liga `compose.rs` no Belobug para menus/UI do Series S);
   - `$env:VICTORY_DISPLAY_MODE = "1920x1080"`, `$env:VICTORY_TEXTURE_BUDGET_MB = "1536"`, `$env:VICTORY_CARD_BUFFERS_MB = "512"`, `$env:VICTORY_LATE_WAIT_LISTS = "32"`, `$env:VICTORY_MESH_INDIRECT_MB = "16"`;
   - Na 1ª rodada, deixar os `VICTORY_PORT_*` do Belobug no padrão antes de ligar ports agressivos.
