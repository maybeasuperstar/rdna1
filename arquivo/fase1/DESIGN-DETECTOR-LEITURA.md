> **ARQUIVO MORTO da Fase 1 (encerrada em `2026-12-04`).** Conclusões, invariantes e estacionados estão em [FASE1-ACHADOS.md](../../FASE1-ACHADOS.md); este arquivo só guarda o detalhe. Seções citadas como "§N" referem-se a este arquivo ou aos irmãos nesta pasta.

# Design — Detector de leitura por índice (`SLOT_READS`): contrato ativo

> **Status (`2026-12-04`):** Emissor e host implementados e verdes offline (`§13`, nada commitado); **3 runs em modo 1 feitos** (resumos em [HISTORICO-RUNS-DETECTOR.md §R](HISTORICO-RUNS-DETECTOR.md#r-resultados-dos-runs-do-detector-em-modo-1-2026-12-04-resumos-movidos-do-design-detector-leitura-14-17-e-20)): etapa 2 (fila `hot`) **reprovada**, etapa 3 e B **parqueadas** (portão fechado; variante early cobre 16 % dos binds), e com os pools do 2A ligados a VRAM fica `Critical` — a meta de ≤ 97 % **não** é atingida só até a etapa 2. Base: `D:\victory-belobug`, `rdna1` @ `23b970f` (`TRANSLATOR_VERSION=8`).
> **Origem & Objetivo:** Run `fase2a4` ([DESIGN-FASE1-VRAM.md §6.9](DESIGN-FASE1-VRAM.md)): 10.186 texturas (872 MB) presas no `HostHeap::kept` são 100 % classe `never`; só o shader as lê, por índice (`sampler_feedback_tier=0` na gfx1010). O shader avisa a CPU quais slots leu para: (a) priorizar a fila de texturas (`hot`, etapa 2 — reduz cinza visível) e (b) soltar `kept` frio (`clean`, etapa 3 — opcional, fecha "VRAM ≤ 97 %").

> [!IMPORTANT]
> **Dados históricos, tabelas de censo/RGA completas e logs de investigação foram movidos verbatim para [HISTORICO-RUNS-DETECTOR.md](HISTORICO-RUNS-DETECTOR.md).** Consulte a tabela abaixo para saber exatamente quando lê-los.

### Índice de seções movidas ([HISTORICO-RUNS-DETECTOR.md](HISTORICO-RUNS-DETECTOR.md))

| Seção | O que contém / números-chave | Quando o agente DEVE ler |
|---|---|---|
| [§1](HISTORICO-RUNS-DETECTOR.md#1-o-que-o-código-atual-já-tem-verificado-em-23b970f) | Inventário de arquivos/linhas em `23b970f` (funil `heap_handle_at`, `SLOT_FAULTS`, `HostHeap`, `TextureQueue`, `read_backs`) | Ao localizar ganchos antigos no código-fonte base |
| [§3.1–§3.2](HISTORICO-RUNS-DETECTOR.md#31-os-buffers-e-32-ciclo-de-readback-rascunho-original--ver-12-para-o-estado-unordered_access-adotado-no-host) | Tabela de buffers e rascunho original de barreiras `COMMON` (superado por `§12`: `UNORDERED_ACCESS` permanente) | Ao auditar memória/estados ou comparar com o rascunho pré-`§12` |
| [§5.1–§5.3](HISTORICO-RUNS-DETECTOR.md#5-integração-detalhada-com-o-que-já-existe) | Detalhes do portão `§1.1`, `CLEANED_EPOCH` no `make_listed` e hierarquia de locks (nível 6) | Ao mexer em `clean_slots`, `ListViews` ou locks de `vram/reads.rs` |
| [§6.3](HISTORICO-RUNS-DETECTOR.md#63-a-gpu-muda-quando-a-vram-cai-comparação-2a3--2a4-pedida-antes-de-implementar) | Comparação `2A.3` × `2A.4` (`on_gpu` 59,7 vs 60,0 ms; fps 5,27 vs 5,32 em janela igual; `heap buffers` 13,1→8,6 ms) | Ao justificar por que a etapa 3 é opcional para FPS |
| [§6.4](HISTORICO-RUNS-DETECTOR.md#64-resultados-da-etapa-0-2026-12-04-microbench-de-gpu-cancelado) | Tabela de `root_dw` (3.087 programas), RGA sintético (+9 % todas lanes vs +37 % ramo) e bugcheck `0xD1` do `trackbench` | Antes de qualquer teste de microbench ou mudança em root DWORDs |
| [§6.5](HISTORICO-RUNS-DETECTOR.md#65-estado-da-implementação-do-emissor-e-censo-de-cobertura-2026-12-04) | Arquivos do emissor, tabelas completas modo 1/2 e breakdown `rt_why` (500 liso, 72 sem early-Z, 196 só discard) | Ao investigar cobertura estática ou flags de PS no censo |
| [§7.2](HISTORICO-RUNS-DETECTOR.md#72-rga-dos-10-shaders-pesados-modo-1-e-modo-2-2026-12-04) | Tabela RGA completa dos 10 shaders pesados (193–256 VGPR) em modo 0/1/2 (`39f0e9ae` +20 % scratch em modo 2) | Ao reavaliar modo 2 ou exceções por shader em compute pesado |
| [§7.4–§7.5](HISTORICO-RUNS-DETECTOR.md#74-custo-por-amostra-na-rdna1-e-75-outros-riscos-notas-históricas) | Estimativa VMEM/L2, critérios originais de microbench e riscos detalhados (bolha > 1 ms, lista descartada, heaps alheios) | Ao investigar custo VMEM, `reads_barrier_us` ou binds sem heap |
| [§8, §11.1](HISTORICO-RUNS-DETECTOR.md#8-telemetria-completa-release-linha-texture-reads-a-cada-10-s) | Lista completa de campos da linha `texture reads` e da simulação (`sim_would_clean_*`, `untracked_top`) | Ao escrever parser/resumo de log do run |
| [§10, §12](HISTORICO-RUNS-DETECTOR.md#10-desvios-do-rascunho-original-e-pontos-para-veto) | 10 desvios/decisões do rascunho e do host (bandeira `1`, 8 MiB fixo, governador, `UNORDERED_ACCESS`, `heap_reads`) | Ao revisar por que o host difere do rascunho inicial |
| [§R1–§R3](HISTORICO-RUNS-DETECTOR.md) | Resumos dos 3 runs em modo 1 (`leitura`, `leitura2` com pool OFF; `leitura3` com pool ON): saúde, etapa 2 hot × holdout, portão, `used/budget`, classificação por PSO | Ao rever por que a etapa 2 reprovou, a causa da espera hot e o `Critical` com pool |

---

## 0. Decisões aprovadas e os 6 requisitos de host

1. **Root UAV `SLOT_READS = 252`** (padrão `SLOT_FAULTS`), não UAV no heap em índice fixo.
2. **Modos (`VICTORY_READ_TRACK=0/1/2`):** `0` = desligado (DXIL byte a byte igual à `v8`, mesma chave de cache); `1` = só `ResourceHeap` (**padrão final**); `2` = também `Table` (validação; fora do run atual porque reprovou `§7.2`).
3. **Bandeira `1` em vez de época em root constant:** aprovada (`P = 2 s` ≪ `T_cold = 30 s`; economiza até +4 DWORDs/estágio).
4. **Etapas cumulativas (`Off < Observe < Queue < Clean`):** reativação sempre ligada a partir da 1ª neutralização; chave de emergência `VICTORY_READ_CLEAN=0` desliga só `Clean`. Se a GPU não mudar dentro do budget (`§6.3`), o pacote fecha na etapa 2.
5. **Os 6 requisitos obrigatórios do host:**
   1. **Estado do bitmap:** `UNORDERED_ACCESS` permanente (`UAV → COPY_SOURCE → COPY_DEST → UAV` no início da lista via `heap_reads`, antes de qualquer draw; testado em D3D12 real com debug layer).
   2. **`READS_COUNT` derivado:** `pub const READS_COUNT: u32 = SLOT_STRIDES_COUNT;` — nunca literal (Fase 2A pode redimensionar heaps; teste garante `view_heap_limit() < READS_COUNT`).
   3. **Teto de 64 DWORDs + Rede 3 (`TRACK=0` sob demanda):** verificar soma real em `root_signature()`; se estourar 64 DWORDs, recompilar o pipeline com variante `TRACK=0` sob demanda (conta em `read_track_fallback_compiled` e `root_headroom_min_dwords`, e entra em `reads_untracked`).
   4. **`AlphaToCoverageEnable` em PSO:** PSO com `AlphaToCoverageEnable` + PS rastreado com `[earlydepthstencil]` (`early_forced`) **deve** usar a variante `TRACK=0` (entra em `reads_untracked`).
   5. **Palavra de cache fail-closed:** `reads_by_index`, `tracked`, `early_forced` entram como **palavra final opcional** em `shader_cache.rs::encode` (só gravada quando `!= 0`, sem bump de `TRANSLATOR_VERSION` no modo 0). **Palavra ausente = tratado como sem rastreio (`untracked`)**, fechando o portão da etapa 3 (nunca assumir "não lê por índice").
   6. **Portão duplo da etapa 3 + cobertura estática:** `Clean` exige `recall_table >= 99,9 %` **e** `recall_index >= 99,9 %` **e** `untracked_index_binds == 0` (últimos 60 s) **e** cobertura estática 100 % (`Track::Index` ou `Track::Exempt`).

---

## 2. Mecanismo no shader traduzido

### 2.1 O que o shader grava
Em cada `handle()` de recurso (não sampler) cujo `Source` cai na regra do modo, o emissor (`emit/lower/read_track.rs`) grava `1` (1 dword) em `SLOT_READS[umin(index, READS_COUNT - 1) << 2]`:
* **Store por todas as lanes, sem ramo `begin_guarded`:** decidido após RGA sintético (`§6.4`) e cancelamento do microbench (`0xD1`). Reversível em `read_track.rs::track_read`.
* O índice é capturado **antes** de `raw_twin` (view e gêmeo raw caem no mesmo slot).
* Conservador por construção: o store sai na criação do handle (nunca falso "frio" em bloco executado).

### 2.1b Pixel shader: regra de early-Z (`read_track.rs`, `shader.rs::early_off`)
Um UAV escrito em PS desliga early-Z, salvo se declarar `[earlydepthstencil]` (`ShaderFlags` bit 3, `FORCE_EARLY_DEPTH_STENCIL`), o que alteraria PS que usa `discard`. Regra por PS que lê textura:

| O PS... | early-Z hoje | Tratamento |
|---|---|---|
| exporta `SV_Depth*`, `SV_StencilRef` ou `SV_Coverage`, **ou** escreve UAV próprio (com ou sem `discard`) | já desligado | **rastreado sem `[earlydepthstencil]`** (`i64 1073741824`) |
| não descarta e não está na linha acima | ligado | rastreado **com** `[earlydepthstencil]` (`i64 1073741848`, `early_forced = true`) |
| **só** descarta (`discard` real; `LOOP_LIMIT` não conta) | ligado | **buraco real**: retraduzido sem stores (`without_tracking`), `dropped = true` |

* Motivos (`Stats.why` / `rt_why`): `1` discard, `2` depth, `4` stencil ref, `8` coverage, `16` UAV próprio.
* **No host (PSO):** `AlphaToCoverageEnable` + PS com `early_forced` → usa variante `TRACK=0` (entra em `reads_untracked`).

### 2.2–2.3 Root UAV, 64 DWORDs e limite de índice
* `SLOT_READS = 252` (`u252`, espaço 1, `RAW_BUFFERS`), +2 DWORDs por estágio rastreado (como `SLOT_FAULTS`).
* Exclui estágios com tabela derramada (`spill::is_spilled`). No censo de 3.087 programas (`VICTORY_PORT_CBV=1`), pior par VS+PS = 40+2 = 42 ≤ 64; MS+PS = 37; CS máx = 48+2 = 50 (os 26 CS > 24 já são `is_spilled`).
* **Clamp obrigatório:** `slot = umin(index, READS_COUNT - 1)`, `offset = slot << 2`. O último dword (`READS_COUNT - 1`, hoje = `view_heap_limit`) é o sumidouro ignorado pela CPU.

---

## 3–5. Buffers, readback, fila `hot`, reativação e integração

* **Memória extra:** 2 bitmaps UAV de `READS_COUNT × 4` = **8 MiB cada (16 MiB VRAM**, `ledger::Scratch`), 2 readbacks (`~5,7 MB` RAM), 1 buffer UPLOAD de zeros (`~5 MB` RAM), `gpu_read_at` (`AtomicU32` em décimos de segundo, `~5,7 MB` RAM). Total: **16 MiB VRAM, ~17 MB RAM**. Criação preguiçosa fora de lock.
* **Ciclo de readback (`P = 2 s`, `VICTORY_READ_PERIOD_MS`, mín. 500):**
  1. Bitmap permanece em **`UNORDERED_ACCESS`** (`§12` item 8). No primeiro bind do heap na lista (`heap_reads` em `draw.rs`), se `reads::due(heap)`, grava no início antes de qualquer draw: `UAV → COPY_SOURCE`, `CopyBufferRegion(bitmap → readback)`, `COPY_SOURCE → COPY_DEST`, `CopyBufferRegion(zeros → bitmap)`, `COPY_DEST → UAV`.
  2. Na aterrissagem (`read_backs` no relay): `reads::land(heap)` varre com AVX2 e grava `gpu_read_at[slot] = agora` (atraso de fila subestima idade → seguro para "frio"). Lista descartada rearma após `3 P`.
* **Ocioso por slot (`T_cold = 30 s`, `VICTORY_READ_COLD_S`):**
  * `gpu_cold(slot, 30 s)` ⇔ `tracker_ready(slot) ∧ idade(gpu_read_at[slot]) >= 30 s`. `tracker_ready` exige ≥ 30 s de rastreio no heap e zero `untracked_index_binds` nos últimos 60 s (`§7.3`).
  * **Candidata (`clean_held`):** todos os slots da textura com `(read_at == 0 ∨ idade >= 3 s) ∧ gpu_cold(slot)`, fora da fila/`held`, sem flip pendente, 2D/array, só em `Critical`, até 256/passada. Reusa `clean_slots` e portão `§1.1` (`neutral → RETIRED → fence`, `CLEANED_EPOCH`, **nunca `Evict()` em recurso do `kept`**).
* **Fila `hot` (etapa 2):** em `all_due`/`in_order`, slots com bandeira nos últimos **10 s** (`gpu_hot`) entram na frente, ordenados por escrita mais nova, até **75 %** de `max` por passada.
* **Reativação & Histerese (`§4`):** slot limpo (`Made::is_cleaned`) com nova bandeira volta à fila como `hot` (`slots_reactivated`). Não re-limpa slot reativado por `T_cold`. **Governador:** se `slots_reactivated / slots_neutralized > 20 %` em 60 s, pausa só a escolha de novas candidatas por 60 s.
* **Locks:** `vram/reads.rs` e `vram/read_stage.rs` são **folha (nível 6)**; `gpu_read_at`, `hot` e estágio são atômicos.

---

## 6. Etapas cumulativas, portões e resumo do censo

### 6.1 Chaves e estágios (`vram/read_stage.rs`, monótono)
* `VICTORY_READ_TRACK=0|1|2` (entra na chave de cache se `!= 0`; padrão final `1`).
* `VICTORY_READ_STAGE=off|observe|queue|clean|auto[:t_obs,t_queue]` (padrão `auto:240,180` no run de validação com `VICTORY_READ_CLEAN=0`).
* `VICTORY_READ_CLEAN=0|1` (emergência: `0` trava em `Queue`, desligando toda limpeza do detector; `1` permite `Clean` em modo 1).
* `VICTORY_READ_PERIOD_MS` (2000), `VICTORY_READ_COLD_S` (30), `VICTORY_READ_GATE_PCT` (99,9), `VICTORY_READ_GATE_INDEX_PCT` (99,9).

### 6.2 Critérios de aprovação
* **Etapa 0 (offline):** bateria de testes/clippy/policy + censo de root DWORDs + RGA nos 10 shaders (`§7.2`).
* **Etapa 1 (`Observe`, ≥ 4 min):** 0 `ERROR`/`0x887A`/`root signature:`; aterrissagens ≥ 95 %; `landing_skipped_in_flight` ≤ 5 %; `scan_us` p99 ≤ 2 ms; `GPU_TIMING` ≤ +3 %; reportar `gpu_cold_30s_mb` vs `blind_mb` (872 MB; < 300 MB não justifica etapa 3). Em modo 2, `recall_table` ≥ 99,9 % (≥ 20k amostras) + `recall_index` ≥ 99,9 %.
* **Etapa 2 (`Queue`, ≥ 3 min):** espera `hot` p50 ≤ 50 % da etapa 1; `uploads/min` ≤ +30 %; `WARN ... changed after its upload` ≤ 2×; cinza visível reduzida em objetos próximos.
* **Etapa 3 (`Clean`, opcional, ≥ 5 min):** entra só com portão automático (`recall_table` + `recall_index` + `untracked_index_binds == 0` + cobertura estática 100 % + `Queue >= t_queue`). Alvo: `used <= 97 %`, `Critical <= 10 %` sem `VICTORY_QUOTA_FLOORS`, `reactivation_ms` p90 ≤ 4 s, reativação ≤ 10 % pós-1º min.

### 6.3–6.5 Números-chave (detalhes em [HISTORICO-RUNS-DETECTOR.md](HISTORICO-RUNS-DETECTOR.md))
* **2A.3 × 2A.4 (`§6.3`):** `on_gpu` 59,7 vs 60,0 ms e fps 5,27 vs 5,32 em janela comparável → VRAM no teto não limita FPS; etapa 3 é **opcional** (fecha na etapa 2 se GPU não mudar).
* **Censo completo (3.087 programas, `VICTORY_PORT_CBV=1`, modo 1, `§6.4–§6.5`):** 2.205 (71 %) têm `ResourceHeap`. Rastreados por estágio: **497 CS** (0 buraco), **274 MS** (0 buraco), **8 VS** (0 buraco), **572 PS** rastreados (500 com `[earlydepthstencil]`, 72 sem o flag porque já tinham depth/UAV próprio) + **196 PS só-discard (`dropped`, 25,5 % dos 768 PS lidos por índice)**.

---

## 7. Regras de código, RGA (`§7.2`) e cobertura (`§7.3`)

* **Código / Cache (`§7.1`):** `emit/lower.rs` está em ~606 KiB de 640 KiB — código novo sempre em módulo filho (`emit/lower/read_track.rs`, `vram/reads.rs`, `vram/read_stage.rs`) e `cargo xtask policy` obrigatório. Zero hashes/dados do jogo no repo. Cache usa palavra final opcional (`§0` item 5.5).
* **RGA dos 10 shaders pesados (`§7.2`):**
  * **Modo 1:** DXIL **idêntica** ao modo 0 nos 9 shaders que traduzem (`8bbcbda6` não gera programa no `translate` e é irmão de `776d835d`). Aprovado.
  * **Modo 2:** **reprova `§7.2`** por aumento de ops de scratch (`39f0e9ae`: 707 → 849, +20 %; `776d835d`: 640 → 656). Por isso o modo 2 está fora do run de validação e não decide FPS.
* **Cobertura (`§7.3`):** cada `createHandleFromHeap` de recurso declara `Track::Index(slot)` ou `Track::Exempt(motivo)`. Qualquer bind de shader com `reads_by_index ∧ ¬tracked` (incluindo 196 PS só-discard, `AlphaToCoverageEnable`, rede 3 ou cache sem palavra final) incrementa `untracked_index_binds` e trava `tracker_ready` por 60 s.

---

## 9 & 11. Plano de run único, Decisão A e critério da B

**Decisão do usuário:** **A** (aceitar o buraco dos 196 PS só-discard). **B** (variante rastreada em 1 frame/período, restrita aos PS de `untracked_top` em runtime) fica condicionada ao run; **C** (medir late-Z) descartada. Run único em **`VICTORY_READ_TRACK=1`** + **`VICTORY_READ_CLEAN=0`** (~20 min; `STAGE=auto:240,180`):

```powershell
# 1. Pré-passo obrigatório (mesmas chaves de tradução):
Set-Location D:\victory-belobug
$env:VICTORY_DATA_DIR = "D:\victory-data\data"; $env:VICTORY_CACHE_DIR = "D:\victory-data\cache-belobug"
$env:VICTORY_DISPLAY_MODE = "1280x720"; $env:VICTORY_PORT_CBV = "1"; $env:VICTORY_READ_TRACK = "1"
.\target\release\victory.exe shaders <game dir>

# 2. Run (bloco oficial AGENTS.md §5 + 3 chaves do detector; NUNCA limpar env:VICTORY_*):
Set-Location D:\victory-belobug
$env:VICTORY_DATA_DIR = "D:\victory-data\data"; $env:VICTORY_CACHE_DIR = "D:\victory-data\cache-belobug"
$env:VICTORY_PLANES = "1"; $env:VICTORY_DISPLAY_MODE = "1280x720"; $env:VICTORY_AMBIENT = "1"
$env:VICTORY_TEXTURE_POOL = "0"; $env:VICTORY_TEXTURE_BLOCKS = "1"; $env:VICTORY_STAGING_POOL = "1"   # pools do 2A LIGADOS (§19; os runs 1 e 2 foram com pool OFF)
$env:VICTORY_MESH_FREE_MB = "64"; $env:VICTORY_PIPELINE_WAIT_MS = "1500"
$env:VICTORY_PIPELINE_WORKERS = "3"; $env:VICTORY_RELAY = "2"; $env:VICTORY_LATE_WAIT_LISTS = "48"
$env:VICTORY_CARD_STEPS = "1"; $env:VICTORY_WIDE_SPIN = "100"; $env:VICTORY_CARD_BUFFERS_MB = "640"
$env:VICTORY_CARD_BUFFERS_MIN_MB = "1"; $env:VICTORY_WC_NO_BACK = "1"; $env:VICTORY_WC_NO_BACK_MIN_KB = "1024"
$env:VICTORY_WC_NO_BACK_HOST = "1"; $env:VICTORY_PORT_CONSTANTS = "1"; $env:VICTORY_INDIRECT_BATCH = "2"
$env:VICTORY_PORT_CBV = "1"; $env:VICTORY_READ_TRACK = "1"; $env:VICTORY_READ_STAGE = "auto:240,180"
$env:VICTORY_READ_CLEAN = "0"; $env:VICTORY_READ_HOT_HOLDOUT = "8"
Remove-Item env:VICTORY_AB -ErrorAction SilentlyContinue
Remove-Item env:VICTORY_READ_HOT_ADMIT -ErrorAction SilentlyContinue   # a chave de admissão fica DESLIGADA
.\target\release\victory.exe run <game dir>\the retail executable --execute --console series-s *>&1 | Tee-Object D:\victory-data\run-belobug-leitura3.log
```

* **Critério da B (`§11.2`):** propor B restrita aos hashes de `untracked_top` (escolha em runtime, nunca no repo) **somente se** `sim_windows_open == 0` **e** `sim_would_clean_max_mb >= ~300 MB`. Senão, etapa 3 segue opcional e a meta ≤ 97 % depende de `Evict()`/`LOW` ([DESIGN-FASE1-VRAM.md §3.4](DESIGN-FASE1-VRAM.md)).
* **Invariante 1 (`§11.3`):** `SetResidencyPriority(LOW)` pode ir em textura fria do `kept`; **`Evict()` NUNCA em recurso do `kept`** (só fora de `kept`, `strong_count == 1 && references == 1`, fence aposentada → senão `0x887A0005`/`0x887A0006`). Com etapa 3 fechada, `Evict()` alcança só Targets e Twins ociosos (~0,87 GB por índice seguem no `kept`).
* **Escopo de `VICTORY_READ_CLEAN=0` (`§11.4`):** rebaixa `Clean` → `Queue`; desliga `clean_held`/`clean_kept`/reativação; mantém observar, fila `hot` e simulação (`sim_would_clean_*`, `sim_open_pct`, `untracked_top`).

---

## 13. Checklist ativo e estado em `2026-12-04`

* **Offline verde:** `victory-shader` 337 ok; `victory-gpu` 522 ok (`--test-threads=1`); `cargo test -p victory-gpu --lib readgpu -- --ignored` ok (debug layer D3D12 real sem erros); `clippy --workspace --all-targets` ok; `check --features diagnostics` ok; `xtask policy` ok; `release --features ab` construído.
* **Estado:** runs `leitura`, `leitura2` (pool OFF) e `leitura3` (pool ON) lidos; resumos em [HISTORICO-RUNS-DETECTOR.md §R](HISTORICO-RUNS-DETECTOR.md). **Pendente (decisão do usuário):** caminho da VRAM com pool ligado (etapa 3 / `Evict()` via portão, B restrita com custo a medir, ou encerrar a fila `hot`). `VICTORY_READ_HOT_ADMIT` implementada, **desligada**, aguarda OK.

## 15. Buraco por PSO: `[earlydepthstencil]` exato onde o PSO não escreve profundidade/stencil (preparação, B não implementada)
**Regra (offline):** PS só-discard em PSO que **não pode escrever** profundidade nem stencil (`!(DepthEnable ∧ DepthWriteMask=ALL)` e `!(StencilEnable ∧ StencilWriteMask≠0 ∧ alguma op ≠ KEEP)`) pode levar `[earlydepthstencil]` sem mudar o resultado: o discard só decide a cor, e o teste antecipado não grava nada. Variante **por PSO** (como a de alpha-to-coverage). Oclusão: a query não roda na GPU do host (`list.rs::resolve_queries` escreve valores fixos), então o flag não altera medida alguma; em outro host valeria conferir. Sem DSV ligado o PSO só parece mais cauteloso do que é.
**Contador pronto (só log):** `pipeline::host::writes_depth_stencil` + `HostPipeline::depth_writes`; `Shader::note_reads_bind` separa binds sem rastreio em `unknown / variant / hole_pso_safe / hole_pso_unsafe / hole_other_stage` e, por PS buraco, `todos seguros / nenhum / mistos`; o top 8 traz `binds/seguros`. **O run de hoje não tem esse dado** (o estado do PSO não estava no log): precisa de outro run para medir. O portão abre quando `unknown+variant+hole_pso_unsafe+hole_other_stage == 0` na janela.

## 16. Revisões do `2026-12-04` (após o run em modo 1)
* **Etapa 2 (§6.2), desvio:** como o run único não pode descer de estágio (§6.1), o critério deixa de ser "hot p50 ≤ 50 % da etapa 1" e passa a ser **hot p50 ≤ 50 % do holdout p50 na mesma janela de 60 s, em cena (> 1000 draws/frame)**: `VICTORY_READ_HOT_HOLDOUT=8` tira da prioridade os slots com bandeira e `slot % 8 == 0` (padrão 0 = sem grupo de controle). A linha `texture reads window` (a cada 60 s) traz `servidos/p50/p90` de hot, holdout e other, uploads/min, `warn_changed`, `used_mb/budget_mb`.
* **Portão:** o portão real continua contando `hole_pso_safe` como sem rastreio (a variante `[earlydepthstencil]` não existe). A fórmula sem eles é só log: `gate_projected_with_early_variant` (fração das janelas de 60 s). **B não implementada**: só entra após um run em cena com `used ≥ 97 %` do budget, sem `QUOTA_FLOORS` (§6.3).

## 18. Parqueadas e causa da espera hot (`2026-12-04`)
* **B e etapa 3 parqueadas:** a variante `[earlydepthstencil]` cobre só 13,8 % dos binds sem rastreio (86 % em PSO que escreve profundidade) e a VRAM em cena ficou em ≤ 92,8 % **com o pool desligado (§19: não prova a meta)**; reabrir só com fato novo.
* **Espera hot:** nas janelas em cena a espera sobe quando o cartão fica sem sala (`Tight`, `used ≥ soft_cap` 92 %), não por ordem de fila. A medição passa a contar da última escrita (`since` mantido como coluna `*_since`). Admissão hot ≤ 64 KiB até o hard cap: chave `VICTORY_READ_HOT_ADMIT=1`, **desligada** (aguarda OK).

## 19. Pools do 2A nos runs do detector (`2026-12-04`)
Os dois runs do detector (modo 1) rodaram com o **pool desligado** (`VICTORY_TEXTURE_POOL=0` do bloco oficial: `textures_on=false`, `staging_on=false`, contadores do pool em 0). O "VRAM ≤ 92,8 % em cena" e o `soft_cap` como causa da espera valem **só para essa configuração** e **não provam a meta de ≤ 97 %** (que é medida com os pools do 2A). Próximo run: `VICTORY_TEXTURE_BLOCKS=1` e `VICTORY_STAGING_POOL=1`, `HOT_HOLDOUT=8`, `HOT_ADMIT` desligada (bloco no §9).


## 20. Fila `hot` encerrada (`2026-12-04`, decisão do usuário)
Após 2 runs (mediana hot = holdout, 50–100 ms; a cauda vem das recusas por sala) a fila `hot` (etapa 2) está **encerrada como sem ganho**; `VICTORY_READ_HOT_ADMIT`/`HOT_HOLDOUT` ficam no código, **desligados**, e o detector segue como instrumento (`STAGE=observe`). Código commitado em `ed26306` (todas as chaves desligadas).
