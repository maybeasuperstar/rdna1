# FASE1-ACHADOS.md — O que a Fase 1 (`vram/` + detector de leitura) deixou para as fases seguintes

> **Único arquivo da Fase 1 que a Fase 2/3 precisa ler.** Conclusões, invariantes e condições de reabertura; sem narrativa de run. O detalhe completo (contrato original, diário por pacote, runs, censo, RGA) está em [`arquivo/fase1/`](arquivo/fase1/) — tabela de onde achar no §8.
> **Fase 1 ENCERRADA em `2026-12-04`.** Plano macro das 3 fases: [DIAGNOSTICO-ARQUITETURAL-MEMORIA-FPS.md](DIAGNOSTICO-ARQUITETURAL-MEMORIA-FPS.md). Fase 2 (encerrada em `2026-12-05`): [FASE2-ACHADOS.md](FASE2-ACHADOS.md).

## 1. Base final (`D:\victory-belobug`, `rdna1`)

| Commit | Conteúdo |
|---|---|
| `5d4dda3` + `794807c` | Pacote 1/1b: `vram/` (budget `Normal/Tight/Critical`, ledger por classe, anéis `Commands`/`Batch`, slots de `Data` 4×16 MiB, pool de budgets, `Twin` sob demanda, telemetria de esperas) |
| `23b970f` | 2A: pool de texturas ≤ 64 KiB (blocos de 16 MiB) + pool de staging, medidor de zumbis, limpeza do `kept`, cota por piso, dreno |
| `ed26306` | Detector de leitura por índice (`SLOT_READS`), relógio da fila, `HOT_ADMIT`, holdout |
| `9dc769a` | `used` efetivo nos portões de admissão + `READ_LOW` |

* **Base = pools LIGADOS:** `VICTORY_TEXTURE_BLOCKS=1` + `VICTORY_STAGING_POOL=1` no bloco de run. **Armadilha:** `VICTORY_TEXTURE_POOL=0` sozinho (antigo bloco oficial) desliga os dois pools — os runs `leitura`/`leitura2` rodaram assim por engano.
* **Desligadas por padrão (código fica):** `VICTORY_QUOTA_FLOORS`, `VICTORY_KEPT_CLEAN`, `VICTORY_POOL_DRAIN`, `VICTORY_POOL_SMALL` (4 KiB), `VICTORY_READ_TRACK` (0), `VICTORY_READ_STAGE` (off), `VICTORY_READ_HOT_ADMIT`, `VICTORY_READ_HOT_HOLDOUT`, `VICTORY_READ_LOW`. Chaves de reversão do Pacote 1: `VICTORY_VRAM_RING=0`, `VICTORY_VRAM_PRIORITY=0`, `VICTORY_TWIN_LAZY=0`, `VICTORY_DATA_SLOTS=0`.
* **Removidas:** `VICTORY_TARGETS_SETTLE(_MIN_MB)`, `VICTORY_CARD_ROOM_FOR_TARGETS_MB`, `VICTORY_CARD_ROOM_FOR_BUFFERS`, `VICTORY_TEXTURE_ROOM_PERCENT`.
* `TRANSLATOR_VERSION` segue **8** (detector em modo 0 gera DXIL byte a byte igual; modo ≠ 0 entra na chave do cache e exige `victory.exe shaders` antes).

## 2. Invariantes que valem para a Fase 2/3 (quebrar = crash ou regressão)

1. **`Evict()` só pelo portão de 3 passos:** fora de todo `HostHeap::kept` (neutro escrito antes), `strong_count == 1 && references == 1`, fence aposentado. `Evict()` em recurso ainda no `kept` = page fault (`0x887A0006`). Reativar: `EnqueueMakeResident` + `queue.Wait` antes de reexpor (inclusive por RTV/DSV). `SetResidencyPriority` é seguro em qualquer recurso; para **placed vale a prioridade do heap**.
2. **Locks (ordem total):** `Host::submitted` → `LINE` → `TEXTURES`/`TARGETS_AT`/`PLACED_TEXTURES`/`LOOSE` → `made` → `MADE_LATE`/`FLIPS`/`NEW_PENDING`/`away`/`kept`/`RETIRED` → **folhas `vram/*`** (`budget`, `ledger` lock-free, `frame_ring`, `reads`, `read_stage`): nunca criam recurso D3D12, nunca `retire`, nunca pegam lock acima. O relay nunca pega `submitted`.
3. **Estados D3D12:** anéis/slots saem de toda `HostList` em `COMMON` (`rings_common` no `close`); toda `HostList` roda na fila Direct; bitmap do detector fica em `UNORDERED_ACCESS` permanente (pedido `UAV→COPY_SOURCE→COPY_DEST→UAV` no início da lista, testado com debug layer). Alias `DepthStencil ↔ Twin` corrompe dados (não fazer).
4. **Pool de texturas:** barreira de *aliasing* só em textura do pool (`pool::block_of`) — em committed é `E_INVALIDARG` (`0x80070057`). `Ripe` + `show_new_later` obrigatórios (corrida bindless de 25/11).
5. **Tradutor:** índice gravado pelo detector é o **anterior ao `raw_twin`** (a Fase 2A troca o `Or` por `Add`: manter um teste disso); `READS_COUNT = SLOT_STRIDES_COUNT` (derivado, nunca literal); censo de root: pior par VS+PS 42 DWORDs, MS+PS 37, CS 50 (as 2 constantes por heap da Fase 2A cabem: ≤ 54); PS com UAV perde early-Z salvo `[earlydepthstencil]`, que muda o resultado em PS com `discard` que escreve profundidade/stencil.
6. **Arquivo:** `emit/lower.rs` em ~608 KiB de 640 KiB (`cargo xtask policy`): código novo do tradutor só em módulo filho.

## 3. Fatos medidos (fechados; não remedir sem fato novo)

* **VRAM no teto não limita o fps neste título:** `QUOTA_FLOORS` baixou `used` 114 → 96 % sem mudar fps (5,27 × 5,32 em janela igual); A/B do `READ_LOW` no mesmo run: sinal inverte entre pares (ruído).
* **Pools do 2A:** esperas de `MakeResident` −80 % (≈ 440 mil/114 s em 21 min → ≈ 30 mil/13–16 s em 11 min); RAM extra pequena (staging 128 MB; memória compartilhada da DXGI em cena 6.042 MB sem pool × 6.152–6.178 MB com pool).
* **Com pool ligado a carga do mundo entra em `Critical`** e fica (`used` 96–102 % do budget): `Targets` (376 → 1.231 MB, até 1,5–2 GB) e frame buffers (0 → 523 MB) crescem **sem portão** (contrato: RT nunca é bloqueado) depois de o pool já ter ocupado a sala. O `used` efetivo não disparou (`pending` máx 35 MB).
* **RAM (alvo da Fase 2):** memória compartilhada da DXGI **~6 GB com ou sem pool**; privado do processo **17–18 GB** (zona do #126), medido só com pool ligado; `NON_LOCAL` 5,6–6,3 GB em cena.
* **`kept` lido só por índice:** 10.186 texturas / 872 MB presas por slot são 100 % classe `never` (1 slot cada; nunca por tabela). `r.host.used` só é carimbado em `hosted()`: leitura bindless é invisível à CPU. Zumbis ≈ 0 MB (hipótese refutada). Dreno de bloco = churn (1 bloco devolvido × 5,25 GB soltos).
* **Sem dono no ledger** (`used − ledger`): ~1,1 GB estável com pool (`driver_slack` com teto 1,5 GiB); ~700 MB já existem antes da carga do mundo, sem dono identificado.
* **Detector (modo 1):** custo ~0,65–0,83 ms por varredura a cada 2 s (máx 4,8 ms), 16 MiB VRAM + ~17 MB RAM, 0 erros em 4 runs; DXIL dos 10 shaders pesados idêntica em modo 1. Buraco: **196 PS só-discard** no censo (170–215 desenhados por run); **86 % dos binds sem rastreio estão em PSO que escreve profundidade (alpha-test)**, só 13,8–16,6 % seriam cobertos pela variante `[earlydepthstencil]` exata. Portão da etapa 3 abriu em 0 janelas em cena. Simulação da etapa 3: 370–845 MB (teto, não valor).
* **Fila `hot`:** mediana igual ao holdout (50–100 ms); a cauda (6–32 s) é recusa por sala, que ordem de fila não alcança. O `since` da fila é herdado entre regravações (`descriptor/host.rs` `kept()`): mede tempo desde a 1ª escrita, não espera real.
* **`SetResidencyPriority` em lote:** até 85 ms numa chamada na thread do sweep. LOW alcançou só ~110–190 MB; 9 % de falsos frios (piso).
* **gfx1010:** `sampler_feedback_tier=0`; `GPUUploadHeapSupported=false`.
* **VRAM comitada conta no privado (2026-12-05, teste de 1 GiB):** +1026 MiB no `PagefileUsage`, WorkingSet +0. "Privado > 16 GB" mistura VRAM e não é proxy de RAM física. Pacote 2.2 e §3.4 estacionados (teto < 5%): `arquivo/fase2/DESIGN-FASE2-RAM-BAR.md` §6.

## 4. Estacionados (não descartados) — condição para reabrir

| Item | Chave / onde | Por que parou | Reabrir se |
|---|---|---|---|
| Etapa 3 do detector (limpar `kept` frio) | `READ_STAGE=clean`, `READ_CLEAN=1` | portão nunca abre em cena (PS alpha-test sem rastreio) | B existir e o portão abrir |
| **B** (rastrear PS só-discard 1 frame/período, late-Z) | não implementada | custo de late-Z desconhecido; teria de cobrir ~todos os PS (os 8 maiores = 54 % dos binds) | VRAM voltar a limitar fps ou a Fase 2 precisar da VRAM/RAM dessas texturas |
| `Evict()` pelo portão de 3 passos | `residency::may_evict` (não plugado) | sem etapa 3, alcança só `Targets`/`Twin` sem slot no `kept` | idem B |
| `READ_LOW` (prioridade LOW nos frios) | `VICTORY_READ_LOW=1` | sem ganho no A/B; 85 ms por lote | só como escolha de vítima se a Fase 2 mostrar despejo do WDDM afetando RAM |
| Fila `hot`, `HOT_ADMIT` | `READ_STAGE=queue`, `READ_HOT_ADMIT=1` | sem ganho de mediana; admitir até 97 % prende VRAM que não volta | — (encerrada) |
| `QUOTA_FLOORS` (cota por piso) | `VICTORY_QUOTA_FLOORS=1` | tira de `Critical`, mas dá textura branca/cinza | ter detector/limpeza que devolva as texturas certas |
| `KEPT_CLEAN` (2A.3) / `POOL_DRAIN` | chaves | conjunto vazio / churn | detector com etapa 3 |
| 2B (`tiles.rs` dinâmico) | `VICTORY_LEVELS_ON_DEMAND` (fora do bloco) | só alcança committed grandes (~0,6 GB), não peças de 64 KiB | — |
| `Twin` ocioso | §1.1 | 137/139 ociosos, ~112 MB (~2 % do budget) | sobra de VRAM virar gargalo |
| Portão de `Targets`/frame buffers na carga | — (contrato: RT nunca bloqueia) | causa real do `Critical` na carga | decisão explícita do usuário |

## 5. Pendências abertas (não bloqueiam a Fase 2)

* **`PagingFence` (12,87 ms/frame, a meta que abriu a Fase 1) nunca foi medido de novo** com RGP/WPR: só as esperas na CPU. Fazer uma captura num run da Fase 2.
* **~700 MB sem dono já no boot** (antes da carga do mundo).
* **Privado do processo só registrado com pool ligado**: o run de base da Fase 2 deve logar desde o início privado, memória compartilhada da DXGI e hard faults.
* **Visuais pré-existentes** (relato do usuário, não são regressão da Fase 1): farol do carro do jogador piscando (os dos outros não), falha no contorno do carro, vegetação piscando, personagem perdendo textura às vezes. Melhorou: mapa quase todo branco → textura em várias partes. Ver [ERROS.md ERR-034](ERROS.md).

## 6. Como ler o log (linhas `release`, `D:\victory-data\*.log`)

| Linha | Período | Campos que importam |
|---|---|---|
| `card memory state` | ao mudar | transição `Normal/Tight/Critical`, `used`, frame |
| `card memory ledger` | 10 s | `targets/frame_buffers/scratch/committed_textures/texture_pool_mb`, `texture_quota_mb`, `unaccounted_mb` (sem dono), `quota_floors`, `admissions_refused_by_pending`, `pending_mb_max` |
| `card memory waits by who asked` | 30 s | `MakeResident`/`mapped()` por call-site (contagem e segundos) |
| `texture pools` | 10 s | `texture_blocks(_made/_peak/_returned)`, `texture_free_mb`, `free_piece`, `staging_blocks`, `textures_let_go(_mb)`, `pieces_recycled`, recusas por origem |
| `texture zombies` | 10 s | zumbis por tipo, `idle_held_by_lists/slots` |
| `texture kept cleanup` | 10 s | `idle_held_{visible,blind,pending,unindexed}`, `read_classes`, `last_read_age`, `slots_neutralized/reactivated`, `never_back_30s` |
| `texture reads` | 10 s | `landings/skipped/rearmed`, `scan_mean_us/max`, `root_headroom_min_dwords`, `untracked_binds`/`untracked_top` (hashes **só no log**), `sim_would_clean_*`, `sim_open_pct`, `gate_open/why`, `low_*`, `non_local_used_mb`, `process_private_mb` |
| `texture reads window` | 60 s | `hot/holdout/other` servidos/p50/p90 (e `*_since`), uploads/min, `warn_changed`, `used_mb/budget_mb` |
| `frame ring <classe>: refused` / `depth twins by frames` | 30 s | recusas dos anéis por motivo; idade dos `Twin` |
| linhas do `shared_pressure` | — | memória compartilhada (RAM vista pela GPU) e throttle |

Resumo rápido: `tools/run-summary.sh <log>`. Logs grandes: subagente com roteiro fechado. Separar sempre janelas **em cena (> 1000 draws/frame)** de trechos parados (~85 draws/frame: tudo parece frio).

## 7. Lições de processo

* **Conferir o bloco de chaves contra o design antes de pedir run** (os pools ficaram desligados em 2 runs).
* Critério de etapa com cena diferente entre fases não decide; usar **grupo de controle na mesma janela** (holdout) ou `VICTORY_AB` com chave reversível.
* Hipótese plausível ≠ causa: o estouro na carga não era amostra velha do DXGI (`pending` 35 MB) e o p50 alto da fila era artefato do `since`. Medir antes de corrigir.
* Não rodar o microbench `trackbench` (bugcheck `0xD1` reiniciou o PC). Custo de GPU: `GPU_TIMING` no run ou RGA.

## 8. Onde está o detalhe ([`arquivo/fase1/`](arquivo/fase1/))

| Preciso de… | Arquivo e seção |
|---|---|
| Contrato original (restrições, locks, módulos `budget/ledger/residency/frame_ring/tex_pool`, matriz dos 8 reguladores, plano em 2 pacotes) | [DESIGN-FASE1-VRAM.md](arquivo/fase1/DESIGN-FASE1-VRAM.md) §1–§4; `used` efetivo e LOW §8; encerramento §9 |
| Diário de 1/1b/2A–2A.4 e cada run da Fase 1 (`fase1-vram` … `fase2a4`, comparação 2A.3×2A.4) | [HISTORICO-RUNS-FASE1.md](arquivo/fase1/HISTORICO-RUNS-FASE1.md) §5–§6.10; run `low1` §6.11 |
| Contrato do detector (mecanismo no shader, regra de early-Z, requisitos do host, etapas e critérios) | [DESIGN-DETECTOR-LEITURA.md](arquivo/fase1/DESIGN-DETECTOR-LEITURA.md) §0–§7, §15–§20 |
| Censo de root DWORDs, cobertura por PS (`rt_why`), RGA dos 10 shaders, desvios do host, campos de telemetria, runs `leitura`/`leitura2`/`leitura3` | [HISTORICO-RUNS-DETECTOR.md](arquivo/fase1/HISTORICO-RUNS-DETECTOR.md) §6.4–§7.2, §8–§12, §R1–§R3 |
