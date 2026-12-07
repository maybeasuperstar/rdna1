# AGENTS.md — contexto entre sessões (VIctory / XCL / the title na RX 5600 XT)

> **Estado atual (`2026-12-07`):** frente ativa em **`D:\victory-belobug`**, branch local **`rdna1`** @ **`d87082e`** sobre `a-publier` (`4eb6cfd`), **68 commits (64 no remoto + 4 locais: `a59b140`, `febffb9`, `4d002fb`, `d87082e`)** (`fork` = `<owner>/victory-rdna1`, branch `belobug-rdna1`), árvore limpa (`TRANSLATOR_VERSION=9`; builds antigos em `D:\victory-data\builds\`). **A partir de `2026-12-02` os runs começam na cidade (casa do personagem), não no barco**: os números do barco (`#98`) não comparam mais. Paging Fence `#101` reprovado (`patches/paging-fence-101.patch`).
> - **Base atual medida (`4f61aac`, `v8` G1a + `PORT_CBV=1` + `INDIRECT_BATCH=2`, barco, HD `1280x720`, Series S):** mundo `making=0` **`7,40 fps / 135,1 ms`** (`n=70`, `on_gpu 53,4 ms`); janela comparável `3,5k–5,5k` draws **`7,50 fps / 133,5 ms`** (`on_gpu 53,1 ms`, vs `6,70 fps / 149,3 ms` no `v7`), pico **`8,90 fps / 112,8 ms`** (`run-belobug-g1a-v8-release.log`, #98, `0 ERROR`, visual igual).
> - **Leitura correta das métricas ([PLANO-GPU-FPS.md §8b](PLANO-GPU-FPS.md#8b-correção-de-leitura-2026-11-30-fim-da-noite--o-que-gpu-e-95-ocupada-medem)):** `X on the GPU` é o tempo que a thread de envio esperou pelo teto de 48 listas no ar (`copying back`/`HEAP_SYNC` rodam em paralelo; GPU real no frame `~110–130 ms`); `the card's clock ~95%` = fração do frame com lista nossa na fila.
> - **Limites conhecidos fora da GPU:** pressão de RAM física (`16 GB` RAM, privado ~`16–17,6 GB` → hard faults no SSD SATA, #79/#81; "cortar RAM" F0–F2 encerrada, #84/#91); VRAM no teto DXGI com pool (`used` 96–102 % do budget; **não limita o fps**, ver [FASE1-ACHADOS.md](FASE1-ACHADOS.md) §3); **ERR-033** (`0xc0000005` `memcpy` nulo no interpretador, ~4,4 min). Texturas/vegetação sumindo e cutscenes ficam pós-FPS.
> - **🎯 PRÓXIMO PASSO (`2026-12-07`):** base validada **`1B + POOL_MEDIUM=1 + QUOTA_FLOORS=1 + Data=32 + K=16 + DEFER_OM=1`** (`d87082e`: `blend_stencil=0`, `449,5` lotes/f, CPU puro `−33%`, `behind 14,8 ms`, `[8,5–10,5k) 5,40 fps`); `ASYNC_PROBE` deu sinal verde (**`89,4%`** dos passes em `runs ≥ 2`, **`88,82%` `MeshCS` limpos**, `0%` UAV/twin/mem). **Async Compute `S4 2d` Fase 2 (`MESH_ASYNC=1`) NO-GO/estacionado** (TDR em 3 runs, causa não provada; patch em `patches/`, ERR-036); árvore em `d87082e`. Ver [DESIGN-FASE3-CPU-GPU.md §7.34–§7.36](DESIGN-FASE3-CPU-GPU.md).
> - **Documentação:** **[SUMARIO-IDEIAS.md](SUMARIO-IDEIAS.md)** (índice de ideias/planos) · [RAIO-X-RGP-GPU.md](RAIO-X-RGP-GPU.md) (Frame `4926` RGP) · [RAIO-X-RMV-VRAM.md](RAIO-X-RMV-VRAM.md) (`"boat"` RMV) · [PLANO-GPU-FPS.md](PLANO-GPU-FPS.md) · [ROADMAP.md](ROADMAP.md) · [ERROS.md](ERROS.md) · [DIARIO-HISTORICO.md](DIARIO-HISTORICO.md) · [DOCUMENTACAO.md](DOCUMENTACAO.md) · [PORT-BELOBUG-RDNA1.md](PORT-BELOBUG-RDNA1.md). *(Manter `< 15 KB`.)*

## 1. Regras operacionais (sempre)

1. **Consultar o usuário antes de decidir a abordagem ou editar código**; explicar o plano e avançar **um passo por vez** ([ROADMAP.md](ROADMAP.md)).
2. **`--execute` é rodado pelo usuário no próprio PowerShell** (`*>&1 | Tee-Object <log>`): o shell do agente roda num desktop isolado. O usuário pilota o barco em todo run — **empacotar todo o trabalho offline e pedir 1 único run por pacote pronto**.
   - **NUNCA rodar `Remove-Item env:VICTORY_*`**: apaga `VICTORY_DATA_DIR=D:\victory-data\data` da sessão e faz o jogo iniciar sem o save do barco (#51b).
   - **Ao subir `TRANSLATOR_VERSION`**: avisar para rodar antes `victory.exe shaders <game dir>` com os mesmos `VICTORY_CACHE_DIR`, `VICTORY_DISPLAY_MODE` e `VICTORY_PORT_CBV=1` (evita queda pelo watchdog de boot frio, ERR-030).
3. **Logs `D:\victory-data\*.log` são UTF-16LE** com códigos ANSI e quebra de ~80 colunas. Git Bash: `iconv -f UTF-16LE -t UTF-8 <log>`; PowerShell: `[IO.File]::ReadAllText($p, [Text.Encoding]::Unicode)` e remover `\x1b\[[0-9;?]*[A-Za-z]` (ao vivo: `Get-Content`). Resumo rápido: `D:\projeto-contexto\tools\run-summary.sh <log> [csv]`. **Logs grandes: delegar a subagente** com roteiro fechado e conferir os números-chave.
4. **Python não está instalado** (`python`/`python3` são aliases da Store; só existe `py.exe`): usar PowerShell/.NET (`System.Drawing` para PNG), Perl/Git Bash ou binários Rust.
5. **Zero dados do jogo nos repositórios**: nada de arquivos do jogo, hashes de shader/asset, capturas, texturas ou disassembly em commits, PRs ou arquivos versionados. Validar sempre com `cargo xtask policy` (teto **640 KiB**/arquivo em `xtask/src/policy.rs:14`; **`emit/lower.rs` já está em ~606 KiB / 620 KB** — código novo SEMPRE em módulo filho). Hashes e capturas ficam só em `D:\projeto-contexto`, `D:\victory-data` e `D:\victory-refs`.
6. **Firewall**: ao gerar ou usar um exe num caminho novo, avisar o usuário para criar regras **Inbound + Outbound Block** antes de rodar. Já bloqueados: `D:\victory-belobug\target\release\victory.exe` e `target\diag\victory.exe`, `<game dir>\the retail executable`, `D:\victory*` antigos e `D:\xcl`. *(Atenção se rodar: `D:\victory-data\vkd3d\victory.exe`, `D:\victory-refs\*` (rga, rdts, vkinfo, dxilopt, microbench `*.exe`).)*
7. **Registro de erros ([ERROS.md](ERROS.md)):** consultar antes de investigar, atualizar ao concluir (mesmo sem corrigir) e atualizar status ao aplicar/rodar/commitar.
8. **Sumário de ideias ([SUMARIO-IDEIAS.md](SUMARIO-IDEIAS.md)):** consultar para achar ideias/planos já pensados e **atualizar sempre que surgirem novas ideias** ou mudar o status.
9. **Armadilhas técnicas já provadas na RX 5600 XT (`gfx1010`):**
   - **`dot4add_i8packed` nativo dá resultado ERRADO** no driver `gfx1010` com pesos constantes (materializa bytes sem sinal, #73) — manter `dot4` float (`85820a9`).
   - **Decidir ganho de FPS sempre em `release`** (`diag` infla contadores/timestamps, e tempo bloqueado em thread ≠ cadeia crítica, #66/#71).
   - **Replay offline (`victory replay capture-2`) não roda na 5600 XT** (page fault `0x887A0006` em `load_contents`, #60); **ReBAR indisponível** (`GPUUploadHeapSupported=false`, BAR 256 MB, #85); **P1 `MESH_EB` isolado (mantendo `offset 0`) neutro (#100, revertido); malha reaberta como P2 (`MESH_TEST` = `~40–47 ms` / `11 fps` no `v8`)**.

## 2. Hardware e ambiente

- Windows 11 Pro 26200; Ryzen 5 5500 (6C/12T, PCIe 3.0); **16 GB RAM** (+ pagefile ~19 GB em `D:\`; SATA SSD único para `C:` e `D:`).
- **RX 5600 XT (`gfx1010`):** RDNA1, **6 GB VRAM** (~4,9 GB budget DXGI), wave32/wave64 (`host wave lanes min=32 max=64`), **sem mesh shaders** em hardware (`mesh-compute-fallback`), sem `SV_Barycentrics` (`bary_emul.rs`); driver D3D12 `32.0.21045.29003` / Vulkan `2.0.353`.
- Rust `1.98.1`, Windows SDK `10.0.26100.0` (DXC 1.9 / `dxcompiler.dll` + `dxil.dll`), Vulkan SDK `1.4.363.1`.
- Variáveis globais do usuário no Windows (`VICTORY_DATA_DIR`, `VICTORY_GAME_DIR`, `VICTORY_CACHE_DIR`) sobrescrevem `victory.toml`: sempre definir `$env:VICTORY_CACHE_DIR = "D:\victory-data\cache-belobug"` preservando `VICTORY_DATA_DIR`.

## 3. Mapa de `D:\`

| Pasta | Papel e estado |
|---|---|
| `<game dir>` | Jogo (`the retail executable`), **somente leitura** |
| `D:\victory-belobug` | **Frente ativa** — `Belobug/VIctory-Belobug-AMD` (`a-publier` @ `4eb6cfd`), branch local `rdna1` @ **`d87082e`** (68 commits; 64 em `fork/belobug-rdna1`) |
| `D:\victory-refs` | Ferramentas offline e forks: `rdts\` (RMV/RGP/RDP), `rga\`, `vkinfo\`, `dxilopt\`, `dxil-spirv*\`, `microbench\`, `rga-out\`, `victory-amd`, `foxhound`, `vkd3d-*` |
| `D:\victory-data` | `data` (**save do barco**), `cache-belobug`, `shader-save-belobug` (corpus oficial), `builds\`, `capture-boat\`, `vkd3d\`, logs `run*.log` |
| `D:\projeto-contexto` | Documentação viva + `DIARIO-HISTORICO.md`, scripts em `tools\`, backups em `patches\` e fases encerradas em `arquivo\` (consultar só pelo índice do `FASE*-ACHADOS.md`) |
| `D:\victory-rdna1`, `D:\victory*`, `D:\xcl`, `D:\the title` | Arquivadas / referências (não editar sem pedido expresso; `D:\victory` tem sync externo) |

## 4. Commits da branch `rdna1` (`4eb6cfd..d87082e`, 68 commits; `4eb6cfd..08d4bb2` = 64 já em `fork/belobug-rdna1` = `fase3-passo4-v9-c2`; os 4 últimos — `a59b140` pool-classes-medium, `febffb9` data-slots-size, `4d002fb` bind-cache-r2, `d87082e` mesh-batch-defer-om — só locais)

*(Commits #1–#30 resumidos; notas extensas em [DIARIO-HISTORICO.md §4](DIARIO-HISTORICO.md#4-handoffs-acumulados-e-descrições-longas-dos-commits-130-de-agentsmd):)*
- **#1–#21 (`e5d1179..37a87aa`):** `shader-compat`, `gpu-fixes` (ERR-018), `mesh-fallback-m1` (`VMF2`), `bary` (`v3`–`v6` `bary_emul.rs`, ERR-019), `placed-view-padding`, `fix-err017`, `shared-ram-pressure`/`landing-reclaim`/`xray-throttle`, `targets-room-from-peak` (ERR-031), `AMBIENT_ROOM`/`NAN_SCRUB` (off).
- **#22–#30 (`7bccba5..7161c03`):** `GONE_NEUTRAL` (ERR-032), `FORGET_STALE_RANGES` (~680 MB), `LIST_REUSE_MOST=16`, `CARD_ALL_MIN_KB` (off), `cheaper-copy-back` (AVX2 + `WIDE_THREADS`), `LISTS_FREE_AT_RUN` (+56% fps), `mesh-fallback-fast-barriers`.
31. `79a9dc0` `rdna1/vram-headroom-m5-arena` — encolhe `ARENA` sem BVH (+60 MiB VRAM), drena `mesh_chunks` em 90% da VRAM e loga recusas de `CARD_BUFFERS_MB`.
32. `e6c33e5` `rdna1/mesh-free-floor` — preserva piso de metade de `VICTORY_MESH_FREE_MB` quando `shared` não está sob pressão.
33–34. `2be2f01` + `a04f79c` `rdna1/wc-no-back*` — **`VICTORY_WC_NO_BACK`** + **`VICTORY_WC_NO_BACK_HOST`**: mantém na placa/PC vigiado escritas de shader em memória write-combined (−44% copy-back).
35. `85820a9` `rdna1/dot4-float` — `v_dot4_i32_i8` via float FMA exato (`emit/dot.rs`, **`TRANSLATOR_VERSION=7`**).
36. `bfaa455` `rdna1/loose-outside-lock` — `shadow::loose` cria janelas fora do lock global `LOOSE`.
37. `0c68ee4` `rdna1/diag-tools` — cronômetro por método (`methodstat`), runs de malha e estágios G2 (`VICTORY_MESH_STAGES`/`MESH_LIVE`, só `diag`).
38. `7a91f80` `rdna1/ab-release` — feature `ab` no `release` (`VICTORY_AB` por fases para `INDIRECT_BATCH` e `CARD_AWAKE`).
39. `6223513` `rdna1/dxc-opt` — `IDxcOptimizer` Receita "R" seletiva sobre DXIL + limpeza de `INT64` morto (`emit/dxc_opt.rs`, **`TRANSLATOR_VERSION=8`**).
40. `4f61aac` `rdna1/compiling-title` — exibe `| compiling: N` na barra da janela enquanto `pipeline::making() > 0`.
41. `c171619` `rdna1/mesh-batch` — **P2**: convert v2 (header/bump na GPU, assinatura de draw por comando), partes sem espera na submissão comum, e **lote de passes de malha indireta numa lista só** (`VICTORY_MESH_BATCH`, **padrão 8**; `0`/`1` desliga; K adaptativo). Aprovado no `#115` (−32 ms/frame, `on_gpu 95 → 60 ms`, visual igual).
42–46. **Fase 1 (`vram/`), encerrada:** `5d4dda3` `vram-phase1` + `794807c` `vram-phase1b` (budget, ledger, anéis, slots de `Data`, pool de budgets), `23b970f` `vram-phase2a` (pools de textura ≤ 64 KiB e staging; limpeza do `kept`, cota por piso e dreno desligados), `ed26306` `read-detector` (`SLOT_READS`, desligado), `9dc769a` `vram-phase1-close` (`used` efetivo + `READ_LOW`, desligado). Ver [FASE1-ACHADOS.md](FASE1-ACHADOS.md) §1.
47. `a1ce1f4` `rdna1/fase2-2.1-safe` (Fase 2 encerrada) e 48. `dfa59ef` `rdna1/phase3-switches` — **Fase 3, Pacote 3.0:** `SWEEP_NO_SETTLE`, `WAIT_DEFER` (off, nulos, [DESIGN-FASE3 §6.3](DESIGN-FASE3-CPU-GPU.md)) e `WIDE_SPIN=100` mantido.

## 5. Comandos essenciais (`D:\victory-belobug`)

```powershell
cargo build --release -p victory --features ab
cargo build --profile diag -p victory --features diagnostics
cargo check --workspace --all-targets --features diagnostics
cargo test -p victory-shader --lib -- --test-threads=1
cargo test -p victory-gpu --lib -- --test-threads=1             # em paralelo falha por estado global
cargo clippy --workspace --all-targets
cargo xtask policy                                              # obrigatório antes de commitar (640 KiB cap)
```

Bloco oficial atual para rodar no PowerShell do usuário (`release --features ab`, barco, HD, Series S — **NUNCA** limpar `env:VICTORY_*`):
```powershell
Set-Location D:\victory-belobug
$env:VICTORY_DATA_DIR = "D:\victory-data\data"
$env:VICTORY_CACHE_DIR = "D:\victory-data\cache-belobug"
$env:VICTORY_PLANES = "1"
$env:VICTORY_DISPLAY_MODE = "1280x720"
$env:VICTORY_AMBIENT = "1"
$env:VICTORY_TEXTURE_POOL = "0"
$env:VICTORY_TEXTURE_BLOCKS = "1"   # pools do 2A (base); sem esta e a de baixo, TEXTURE_POOL=0 desliga os dois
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
$env:VICTORY_PORT_CBV = "1"       # se houver glitch visual, testar $env:VICTORY_PORT_CBV_PLACE = "0"
Remove-Item env:VICTORY_AB -ErrorAction SilentlyContinue
.\target\release\victory.exe run <game dir>\the retail executable --execute --console series-s *>&1 | Tee-Object D:\victory-data\run-belobug-<nome>.log
```

Ler/resumir logs (Git Bash):
```bash
/d/projeto-contexto/tools/run-summary.sh /d/victory-data/run-belobug-<nome>.log
iconv -f UTF-16LE -t UTF-8 /d/victory-data/run-belobug-<nome>.log | sed 's/\x1b\[[0-9;?]*[A-Za-z]//g' | grep -n "fps,\|ERROR"
```

* **Passo 1 & Passo 2 (`2026-12-06`, `f2a7ace`, `e966028`, `61cc2e5`, `9cfded1`):** `K_INDUCED=1` não entra (`0`, sem backoff 3→30 s; `§7.12-errata`). Bloco oficial **2D** validado (fixos por run, sem `VICTORY_AB`): `PORT_GUARD=1` + `REFRESH_FRONT=1` + `SWEEP_NO_SETTLE=1` + `LET_GO_FAST=1` (`has_host` corrigido em `9cfded1`; `behind 12–13 ms` med., `SweepSettle=0`). Detalhes: `DESIGN-FASE3-CPU-GPU.md §7.12–§7.16`.

* **Passo 3 encerrado (`2026-12-06`, `fase3-passo3-barriers` `e335eca`):** `3P2` (`0` `id=1331`, `49.751× id=1351`), mini-fix `e335eca` (`rings_common` + `dispatch_mesh_fallback`/`LIVE`), `3a3/3b2` (`behind 12–13 ms`, `6/6` sites `[enhanced]`, `place_copy 0,3%`), `fixo-a/b` (`K=8`: **neutro `~0 ms`** em `gfx1010`, OLS `−4,5 ± 8,3 ms` → `ENHANCED=0`) e `960x540` (`540p.log`: **neutro `~0 ms`**, `targets_mb 1.471` MB → manter `720p`). Ver `DESIGN-FASE3-CPU-GPU.md §7.25`. Próximo: **Passo 4 (`v9`: G2 C1 + `MeshLayout`)**.
