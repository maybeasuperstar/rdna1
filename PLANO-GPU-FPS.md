# PLANO-GPU-FPS.md — Handoff ativo de GPU e Tradutor (`D:\victory-belobug`, RX 5600 XT)

> **Data:** `2026-12-02` · **Repositório:** `D:\victory-belobug` (branch `rdna1` @ **`4f61aac`**, 40 commits locais sem push, árvore limpa; Paging Fence `#101` reprovado no `#102` → `patches/paging-fence-101.patch`; `TRANSLATOR_VERSION=8`)
> **Hardware:** RX 5600 XT (`gfx1010`, RDNA1, 6 GB VRAM / ~4,9 GB budget, wave32/wave64, sem mesh shaders, sem `SV_Barycentrics`, PCIe 3.0), Ryzen 5 5500, 16 GB RAM.
> **Estado atual medido (`v8`, barco, HD `1280x720`, Series S, `release --features ab`):** mundo `making=0` **`7,40 fps / 135,1 ms`** (`n=70`, `on_gpu 53,4 ms`); janela comparável `3,5k–5,5k` draws **`7,50 fps / 133,5 ms`** (`on_gpu 53,1 ms` vs. `6,70 fps / 149,3 ms` no `v7`), pico **`8,90 fps / 112,8 ms`** com `INDIRECT_BATCH=2` (#96) + `PORT_CBV=1` (#97) + `DXC_OPT=1` (#98).
> **🎯 Próximo passo:** **`#100` concluído** (P1 `VICTORY_MESH_EB` revertido: `~0 a −2,4 ms`; `VICTORY_MESH_TEST` provou malha `~40–47 ms` / **`10,9–11,5 fps`** e parede CPU `~87–91 ms`; `wpr-boat-gpu.etl` provou que `WaitSem` `12,87 ms` é a **`PagingFence` do VidMm**). **`#102`: Pacote Paging Fence reprovado e revertido** (`5,80 fps / 173 ms` vs `7,40 / 135`; VRAM `used` `5,24–5,57 GB` > `budget ~5,0 GB`, `texture_room_mb ~400`; Parte A cortou chunks de malha `−77%` e `copying back 21,6 → 12,6 ms`, mas não isolável). **Agora:** **P2** (deserializar/agrupar `indirect_mesh_fallback`, [DESIGN-MESH-BATCH-V2.md](DESIGN-MESH-BATCH-V2.md)).
> **Diretriz expressa do usuário:** **zero runs intermediários a cada ajuste** — consolidar em pacotes fechados e validar 100% offline antes de pedir **1 único run**.

---

## 1. Escada de evolução do FPS no barco (`release`, Series S)

| Marco / Run | Config-chave adicionada | Mediana FPS | Frame (ms) | `on_gpu` (ms) | Ganho principal |
|---|---|---:|---:|---:|---|
| Base série (`#29`, 1080p) | `RELAY=0`, `CARD_BUFFERS=256` | `2,4` | `418–492` | `~194` | CPU e GPU em série (`copying back` 87–120 ms) |
| Relay + AVX2 (`#34–#37`, 1080p) | `1db0a95` + `3863207` (`RELAY=2`, `LISTS_FREE_AT_RUN=1`) | `3,9` | `~255` | `~185` | Sobreposição real CPU/GPU (+56% fps) |
| VRAM + `WC_NO_BACK` (`#44–#52b`, 1080p) | `79a9dc0` (`CARD_BUFFERS=640`/`MIN_MB=1`) + `2be2f01` (`WC_NO_BACK=1`) | `4,5` | `218` | `114` | `79` buffers em GDDR6; `copying back` `103 → 58 ms` |
| HD + `PORT_CONSTANTS` (`#55–#56`, 720p) | `1280x720` + `a04f79c` (`WC_NO_BACK_HOST`) + `PORT_CONSTANTS=1` | `5,3` | `187` | `84` | Menos VRAM de targets; `copying back` `53 → 19 ms` |
| `dot4` float + `loose` (`#74–#78`, 720p) | `85820a9` (`dot4` float `v7`) + `bfaa455` (`loose` fora do lock) | `6,3` | `156,8` | `75–79` | Fim de `v_mul_lo_u32` (¼ taxa) em 5 shaders de dados |
| Clamps modo 2 (`#96`, 720p) | `7a91f80` + **`VICTORY_INDIRECT_BATCH=2`** | `6,9` | `145,2` | `70,6` | `~980 → ~133` passes de clamp/frame (−11% em 6/6 ciclos A/B) |
| `PORT_CBV=1` (`#97`) | `VICTORY_PORT_CBV=1` (*raw twin* CBVs + *in-place*) | `7,4` (estável) / `6,7–6,8` (global) | `139,9` (`149,3` comp.) | `55,5–56,3` | `0` scratch em `8bbcbda6`/`776d835d`, `13–15,5k` CBVs/frame sem cópia; pico `8,7 fps` |
| **G1a `dxc_opt` (`#98`, base atual)** | **`6223513` (`TRANSLATOR_VERSION=8`) + `4f61aac` (`\| compiling: N`)** | **`7,50`** (comp.) / **`7,40`** (global) | **`133,5`** (`135,1` global) | **`53,1–53,4`** | `193–199 VGPR / 0 scratch`; `39f0e9ae` scratch `−81%`; pico **`8,90 fps / 112,8 ms`** |

---

## 2. Resumo das frentes já executadas / encerradas (não re-investigar)

> O texto histórico completo das Ondas 1–3 (`§1–§8`, `§8b-próximo` e `§9`) está arquivado sem cortes em **[DIARIO-HISTORICO.md §3](DIARIO-HISTORICO.md#3-ondas-13-e-frentes-encerradas-18-8b-próximo-e-9-de-plano-gpu-fpsmd)**.

- **Onda 1 — VRAM e barreiras de malha (`7161c03` + `79a9dc0` + `e6c33e5`, `#42–#46`):** eliminou ping-pong de `bounded` no fallback de malha, encolheu `memory.rs::ARENA` sem BVH (`64 → 4 MiB`), abriu `640 MB` para cópias `>= 1 MiB` na VRAM (busca na CPU `385 → ~74 MB/frame`) e preservou piso de metade de `MESH_FREE_MB=64`.
- **Frente Malha / G2 → P2 ([DESIGN-MESH-G2.md](DESIGN-MESH-G2.md), [DESIGN-MESH-BATCH-V2.md](DESIGN-MESH-BATCH-V2.md), `#47–#50`, `#87–#89`, `#100` — REABERTA COMO P2):** `bind_as` lê descritores mutáveis no instante da chamada (`VICTORY_MESH_BATCH` ainda não existe). As medições antigas (`+14%` #50 / `~17 ms` #88) estavam vencidas: RGP mediu `55,56 ms` na cadeia `mesh_indirect` e **`#100` (`VICTORY_MESH_TEST` no `v8` `release`) provou `~40–47 ms` (`133–136 → 86,8–91,4 ms` / `10,9–11,5 fps`, `on_gpu 56–62 → 16–27 ms`)**. Já o **P1 (`VICTORY_MESH_EB` mantendo `offset 0`) foi testado e revertido no `#100` (`−2,4 / +1,3 / 0,0 ms`)**: o ganho real exige o **P2** (bump na GPU + lote `A → AuxC → AuxD`).
- **Frente CPU / List Calls ([ANALISE-TIMELINE-CPU.md](ANALISE-TIMELINE-CPU.md), `#61–#71`, `#86` — ENCERRADA):** as `~330` chamadas lentas (≥ 50 µs/frame) bloqueiam fora da CPU (`mf: scratch`, `bind: tables`, `close`), mas somam só ~18% da cadeia crítica (`~111 ms` é código do próprio título). Pool de `budget`, `MESH_FREE_MB=256` e análise de locks (`HostHeap::textures`) não deram ganho de FPS em `release`.
- **Frente RAM 16 GB / Hard Faults ([DESIGN-JANELAS-RAM.md](DESIGN-JANELAS-RAM.md), `#79–#91` — ENCERRADA):** WPR provou `20,7 s` de tempo de thread em hard faults (`17,6 GB` privado, `28,5 GB` commit total em 16 GB físicos, SSD SATA único). `RAM_PRESSURE_MB=1536` (F1, #84) cedeu `~0,6 GB` nossos para o working set do título e derrubou o FPS por churn (`6,2 → 4,8`); `WINDOW_TAILS=1` (F2a, #91) dobrou a GPU (`3,4 fps`).
- **Pacote "clamps + clocks" (`7a91f80`, `#95–#96` — CONCLUÍDO):** feature `ab` no `release`; **`VICTORY_INDIRECT_BATCH=2`** ganhou `−17,6 ms` (`−11%`) em 6/6 ciclos e entrou na base; `VICTORY_CARD_AWAKE` não somou (`146,1` vs `145,2 ms`) e ficou fora.
- **Armadilhas técnicas provadas:** `dot4add_i8packed` nativo erra com pesos constantes no `gfx1010` (#73); `opt::WIDE` não muda o ISA final (#72); `0` handles `nonuniform` nos 10 top shaders (#58); piso de `54 µs/lista` era artefato de `GPU_TIMING=1` (#42); `BARRIER_TEST=both` dá `<10 ms` (#38); `written_uavs` poupa `<1,5%` (#40); ReBAR indisponível (`GPUUploadHeapSupported=false`, #85).

---

## 8b. Correção de leitura (`2026-11-30`, fim da noite) — o que "GPU" e "95% ocupada" medem

- **"`X on the GPU`" na linha de fps NÃO é tempo de execução da placa:** é o tempo que a thread de envio ficou **esperando** a placa (`SUBMISSION_US[1]`, `host.rs:6239`). Bate com o `stood waiting for the card` (~75–85 ms no barco, `run-belobug-dot4-float-release.log`).
- **"a placa ~95% ocupada"** (`card_clock_line`, `host.rs:860`) = fração do frame com **alguma lista nossa na fila** (da submissão ao sinal). Não diz se a placa está executando shader ou parada entre comandos/listas. No `release` da base varia 72–97% (mediana ~87%).
- **Composição do tempo na fila (timing run `run-belobug-hd-gputiming-diag.log`, `diag`, inflado pelos timestamps, por frame):** 294 listas (220 do título + 72 prelúdios nossos de refresh de cópias); da submissão ao sinal 228 ms; comandos anotados do título 191 ms, dos quais fallback de malha ~31 ms (`as compute` + `drawn`) e "between commands" ~11,7 ms em ~2.300 vãos; "o resto" (o que é nosso gravado no meio das listas, barreiras e o envio) ~27 ms; prelúdios ~10 ms; lista mínima 54 µs (~16 ms/frame se cada uma das 294 pagasse isso).
- **Consequência:** o frame está preso na **fila** da placa, mas uma parte dela não é shader do título: é como nós a alimentamos. A quantidade de list calls do título é fixa; **a quantidade de listas, submissões e vãos na GPU é nossa.** Não medido no `release` (o A/B `diag` de `JOIN_*` do #93 ficou no ruído de ±50–100 ms).
- **Levantamento (mesmo dia, offline):**
  - **O piso de 54 µs/lista é artefato do `diag`:** com `GPU_TIMING` cada lista é enviada e esperada sozinha (`host.rs` ~6161–6197). No `release` (`late`), as listas de uma submissão vão num `ExecuteCommandLists` só (cortadas em `parts`), sem espera: **~38,5 submissões/frame, todas adiantadas**, ~290 listas.
  - **Os ~80 ms de "on the GPU" no `release` são 100% o teto de listas no ar:** `settled for … 48 lists in the air` ~5–7 vezes/frame, 72–99 ms; nenhum outro motivo (`run-belobug-dot4-float-release.log`). A CPU está à frente e a fila da placa é o limite. Subir `LATE_WAIT_LISTS` não ajuda o fps (só esvazia a espera, como no #39).
  - **Placa sem nada nosso na fila: ~15–25 ms/frame**, dos quais ~5–14 ms com a thread de envio trabalhando (nosso preparo no caminho) e o resto com o título sem ter submetido (~22 esperas/frame de valores de memória do título resolvidas por escrita de fim de pipe de um voo).
  - **Clamps dos indiretos:** ~950 comandos indiretos/frame limitados, cada um "um dispatch nosso entre duas esperas completas" (`waits for every earlier shader write`). Já em lote por padrão (`VICTORY_INDIRECT_BATCH` modo 1, `draw.rs:312–346`); o modo 2 junta ~980 → ~133 passes, e o upstream mediu no replay 77,7 → 75,3 ms (~3%). Nosso teste do modo 2 (#29) foi na era limitada pela CPU (2,2 × 2,4 fps): **não vale como medida hoje**.
  - **Prelúdios:** 72 listas/frame de refresh de cópias (~10 ms no `diag`) carregam dados necessários; juntá-los à lista do título não tira a cópia.
  - **Barreiras do título** (~860 grupos/frame): já testado (#38), 5–10 ms e visual quebrado.
  - **Teto honesto do "como alimentamos":** ~10–20 ms/frame no `release` (vãos com a placa ociosa atrás de nós + clamps), fora a malha (encerrada). Ordem de +7–12% de fps, não 50–60 ms.


---

## 8c. Compilador D3D12 × Vulkan da AMD nos 10 shaders (`2026-12-01`, offline)

**Como:** DXIL de `shader-save-belobug` (v6, o mesmo do timing run e dos `.csv` do RGA D3D12) → SPIR-V com `dxil-spirv` (`D:\victory-refs\dxil-spirv`, commit `3b08c73`, build em `…\dxil-spirv-build\Release`; opções `--bindless --ssbo-uav --ssbo-srv --root-constant 0 0 0 N --root-descriptor cbv S B`, `--validate` ok) → **driver Vulkan instalado** (2.0.353, RX 5600 XT) por uma ferramenta nossa, `D:\victory-refs\vkinfo\vkinfo.exe <spv> <wave> <isa>` (C++, Vulkan SDK 1.4.363.1; cria o pipeline com todos os recursos do device + descritores mutáveis e lê `VK_AMD_shader_info`). Saídas em `D:\victory-refs\rga-out\vk`. O RGA não serve: o `vk-offline` (LLPC embutido) recusa gfx1010/gfx1030, e o modo Vulkan "vivo" cria um device 1.1 sem BDA/modelo de memória.

| shader | GPU ms (timing, v6) | D3D12 (RGA): VGPR / scratch / instr. / ops de scratch | Vulkan wave32: VGPR / scratch / instr. / ops |
|---|---|---|---|
| `8bbcbda6` | 10,1 | 256 / 2544 / 7.780 / 978 | 244 / 0 / 5.684 / 0 |
| `87df9971` | 7,9 | 256 / 3104 / 9.604 / 1.233 | 256 / 0 / 7.494 / 0 |
| `776d835d` | 7,2 | 256 / 2544 / 7.779 / 978 | 244 / 0 / 5.684 / 0 |
| `915ed81e` | 5,8 | 256 / 3104 / 9.604 / 1.233 | 256 / 0 / 7.494 / 0 |
| `8cbd7f5b` | 4,3 | 106 / 0 / 9.489 | 108 / 0 / 9.508 |
| `f4611739` | 4,0 | 79 / 0 / 7.257 | 83 / 0 / 7.259 |
| `39f0e9ae` | 3,1 | 256 / 5616 / **189.554** / 19.814 | 256 / 1504 / **25.812** / 1.426 |
| `47d8c225` | 3,0 | 256 / 384 / 20.452 | 256 / 384 / 20.537 |
| `fdce2a0a` | 2,3 | 128 / 0 / 10.604 | 133 / 0 / 10.617 |
| `8b437ab6` | 2,1 | 130 / 0 / 83.277 | 136 / 0 / 88.087 |

- **Shaders simples (buffer bruto, poucos phis): iguais nos dois caminhos.** Os de **laço grande com muitos phis** (família de textura, ~31 ms no timing; e `39f0e9ae`): no Vulkan **o scratch some** e as instruções caem ~22–27% (7,3× no `39f0e9ae`). O DXIL não tem `alloca`: é spill de registrador do compilador D3D12.
- **O D3D12 compila todos em wave32** (`UC_VERSION_W32_BIT`); o tradutor só declara `WaveSize` quando há troca entre lanes do console (`lower.rs` ~1854–1966). No Vulkan, wave32 × wave64 deu quase igual.
- **Leitura:** o tradutor emite DXIL sem passar pelo otimizador LLVM (o DXC normalmente roda `-O3` antes de entregar ao driver); o `dxil-spirv` reestrutura o fluxo e o driver Vulkan otimiza de novo. **Hipótese a testar offline:** rodar o otimizador do próprio DXC (`IDxcOptimizer` do `dxcompiler.dll` do Windows SDK) sobre o nosso DXIL e recompilar no RGA D3D12. Se o spill sumir, o ganho vem sem trocar de API.
- **Estático, não medido em GPU.** Teto grosso se a família de textura ficar ~25–40% mais rápida: ~8–12 ms/frame de GPU (~5–8% de fps).

**Teste do otimizador do DXC sobre o nosso DXIL (`2026-12-01`, offline):** ferramenta `D:\victory-refs\dxilopt\dxilopt.exe <in> <out> -passes…` (C++, `IDxcOptimizer` + `IDxcAssembler` do `dxcompiler.dll` do SDK 10.0.26100, valida/assina com `dxil.dll`; `--list x` lista os passes). Saídas em `D:\victory-refs\rga-out\opt`. **Receita boa ("R"):** `-simplifycfg -instcombine,NoSink=0 -simplifycfg -correlated-propagation -gvn -sccp -bdce -adce -dse -simplifycfg -instcombine,NoSink=0 -dce -loop-rotate -indvars -loop-deletion -instcombine,NoSink=0 -simplifycfg -dce`. Acessos a scratch / instruções no RGA D3D12:

| shader | D3D12 original | D3D12 + R | Vulkan (§8c) |
|---|---|---|---|
| `8bbcbda6` = `776d835d` | 978 / 7.779 | 661 / 6.778 (−32% / −13%) | 0 / 5.684 |
| `87df9971` = `915ed81e` | 1.233 / 9.604 | 682 / 7.744 (−45% / −19%) | 0 / 7.494 |
| `39f0e9ae` | 19.814 / 189.554 | **805 / 73.039** (−96% / −61%) | 1.426 / 25.812 |
| `47d8c225` | 225 / 20.452 | 383 / 20.846 (**pior**) | — / 20.537 |

- **`-reassociate` piora** (`47d8c225` 383 → 828 ops de scratch; `39f0e9ae` também); **os passes de laço** (`loop-rotate`/`indvars`/`loop-deletion`) é que mais rendem nos shaders de laço grande. `-licm` não ajuda.
- **O otimizador fecha cerca de metade da distância até o Vulkan** na família de textura; o resto (scratch zero no Vulkan) vem de outra coisa — provavelmente a reestruturação do fluxo de controle do `dxil-spirv` ou o backend do driver Vulkan. Não resolvido.
- Os 4 shaders simples (`8b437ab6`, `8cbd7f5b`, `f4611739`, `fdce2a0a`) **não validam** depois do otimizador: declaração de `dx.op.unary.i32` sem uso e flag de 64 bits declarada sem uso (0x100000). `-strip-dead-prototypes` resolve a primeira; a flag não é recalculada por `-hlsl-dxilload/-hlsl-dxilemit`. No tradutor isso se resolve calculando as flags depois de otimizar. Nesses o Vulkan dava igual, então não há ganho a perder.
- **Para o tradutor (usuário, camada Xbox → DXIL):** aplicar os passes acima (sem `-reassociate`) por shader, ou só nos de laço grande, recalcular as flags e manter o gate `translate --validate` + A/B do corpus. Medição em GPU pendente (o `shaderbench` só roda buffer bruto; o `39f0e9ae` usa só buffers e é candidato, falta capturar grupos e constantes de raiz).

### §8c-G1b. Causa do `0` scratch no Vulkan RESOLVIDA (`2026-12-01`) + `VICTORY_PORT_CBV=1` na base (#97)

- **Causa raiz encontrada comparando console × D3D12 (`C.isa`) × Vulkan (`vk32.isa`):**
  - Nos 4 shaders da família de textura (`8bbcbda6`/`776d835d`: 152 `cbufferLoadLegacy`; `87df9971`/`915ed81e`: 183 `cbufferLoadLegacy`; 5 handles de CBV vindos do heap `createHandleFromHeap`), o driver D3D12 da AMD compilava **todos** os `cbufferLoadLegacy` de heap como **`tbuffer_load_format_*` vetorial em VGPRs** (`118` e `149` instruções, jogando 360–500 constantes em VGPRs e convertendo aritmética dependente para VALU → spill de 978–1.233 ops de scratch), enquanto no Vulkan viravam **`s_buffer_load_dword*` escalar em SGPRs + K-cache** (`0` `tbuffer_load`, `257–302` `s_buffer_load`).
  - No mesmo shader, `rawBufferLoad` sobre `ByteAddressBuffer` (*raw twin*) já compilava como `s_buffer_load` escalar no próprio D3D12. Os 5 shaders simples (`8cbd7f5b`, `f4611739`, `47d8c225`, `fdce2a0a`, `8b437ab6`) tinham só `3–7` `cbufferLoadLegacy`, por isso davam igual no D3D12 e Vulkan.
- **Solução já pronta no código (`VICTORY_PORT_CBV=1`, Renderer Port #5, `lower.rs:6959,7456` + `port_cbv.rs`):** lê CBVs de tabela/heap via *raw twin* (`ByteAddressBuffer`/`rawBufferLoad`, com chave própria no `shader_cache.rs:140`) e evita copiar ~13–15k CBVs/frame na CPU (`VICTORY_PORT_CBV_PLACE=0` desliga a parte de CPU mantendo 100% do ganho na GPU se um dia houver glitch).
- **RGA D3D12 real (`gfx1010`, isolado em `scratch/g1b`):**

  | Shader | D3D12 base | D3D12 + R | Vulkan (§8c) | **D3D12 + `PORT_CBV=1`** | **D3D12 + `PORT_CBV=1` + R (G1a)** |
  |---|---|---|---|---|---|
  | `8bbcbda6` = `776d835d` | 256 VGPR / 978 scr / 7.779 | 256 / 661 / 6.778 | 244 / 0 / 5.684 | **255 / 0 scr / 5.582** (`0` tbuf, `234` sbuf) | **199 VGPR / 0 scr / 5.515** (+25% ocupação) |
  | `87df9971` = `915ed81e` | 256 VGPR / 1.233 scr / 9.604 | 256 / 682 / 7.744 | 256 / 0 / 7.494 | **256 / 100 scr / 6.872** (`0` tbuf, `255` sbuf) | **193 VGPR / 0 scr / 6.467** (+25% ocupação) |

- **Medido no jogo (#97, `run-belobug-port-cbv-2-release.log`, `7a91f80`, 0 ERROR, saída limpa, visual igual):**
  - `on_gpu` caiu de **`70,6 ms`** (`#96` `BATCH=2`) para **`55,5 ms`** (mundo todo, n=57, mediana `6,8 fps / 147,9 ms`) e **`56,3 ms`** no trecho estável (últimos 30, mediana **`7,4 fps / 139,9 ms`**, pico **`8,7 fps / 114,5 ms`**). `13.100–15.570` CBVs/frame *in-place* (`4,7–5,5 MB/frame`). Pipelines já salvos em `cache-belobug\pipelines\host-pipelines.bin`. **`VICTORY_PORT_CBV=1` entra na base.**

### §8c-G1a. `IDxcOptimizer` (Receita "R") no tradutor (`TRANSLATOR_VERSION=8`) — RODADO E COMMITADO (`2026-12-01`, `6223513` + `4f61aac`)

- **Commitado em `D:\victory-belobug` (backup anterior `7a91f80` em `D:\victory-data\builds\victory-base-7a91f80.exe`):**
  - `6223513` (`rdna1/dxc-opt`): `crates/victory-shader/src/emit/dxc_opt.rs` + `emit/bitcode.rs` (`CfgStats` + `write_with_stats`) + `emit/shader.rs` + `lib.rs` (`TRANSLATOR_VERSION=8`) + `crates/victory-gpu/src/shader_cache.rs` (`dxc_opt::mode()`).
  - **Passes:** Receita "R" + `-strip-dead-prototypes -globaldce` (evita erro de declaração `'code'` sem uso em `fdd56d97`).
  - **Filtro seletivo:** `back_edges >= 1 && blocks >= 64 && phis >= 80` (`VICTORY_DXC_OPT`: padrão `1`/seletivo, `0`/`off`, `all`), selecionando `1.058 / 3.088` (`34,3%`) no corpus e pulando `47d8c225` (`18` blocos, `8` phis, `0` back-edges) e shaders simples.
  - **Opção 1 (`INT64`):** nos ~`14` shaders filtrados (incluindo `c64da090` / `6f6a359d`) em que `-instcombine` elimina `i64` morto, `dxc_opt.rs` desmonta via `IDxcCompiler::Disassemble`, limpa `flags::INT64` em `!dx.entryPoints`, remonta via `AssembleToContainer` (atualizando metadados e `SFI0`) e assina via `container::hash` (sem `dxil.dll` em runtime).
  - `4f61aac` (`rdna1/compiling-title`): `crates/victory-gpu/src/host.rs` (`window_caption_suffix`) exibe `| compiling: N` no título enquanto `crate::pipeline::making() > 0`.
- **Gate offline completo aprovado:** `victory-shader` `333 ok`, `victory-gpu` `445 ok`, `clippy -D warnings` (`ab` e padrão) limpo, `check --features diagnostics` ok, `xtask policy` `286 files ok`, `release --features ab` ok; `translate --validate` em todo o corpus `shader-save-belobug` com `PORT_CBV=1` (`DXC_OPT=0` vs `1`) teve **0 novas recusas** (`1.346/1.346 VS/PS`, `1.106/1.106 CS`, `633/635 MS`; `6f6a359d` validado); RGA `gfx1010` com DXIL `v8` real deu `776d835d` **199 VGPR / 0 scratch**, `87df9971` **193 VGPR / 0 scratch**, `39f0e9ae` **scratch 5.616 → 1.056 B**, `47d8c225` **byte-idêntico** (`253.728 B`).
- **Medido no jogo (`run-belobug-g1a-v8-release.log`, #98, `0 ERROR`, visual igual, saída normal):**
  - Mundo `making=0` (`draws ≥ 2.500`, `n=70`): **`7,40 fps / 135,1 ms`** (`on_gpu 53,4 ms`, vs. `6,70 fps / 149,8 ms` no `v7`). Janela comparável (`draws 3.500–5.500`, `ms < 250`, `n=59` vs. `n=40`): **`7,50 fps / 133,5 ms`** (`prep 45,8`, `on_gpu 53,1`, `cb 21,4`) vs. `6,70 fps / 149,3 ms` (`on_gpu 56,2`) no `v7`; pico **`8,90 fps / 112,8 ms`**.
  - **Diagnóstico para o próximo passo:** `48 lists in the air` caiu pouco no relógio geral (`54,2 → 53,9 ms`) e VRAM seguiu saturada (`57×` `no room`, `budget=5.054 MB`, med `used=4.724 MB`, pico `5.119 MB`, `2.629` texturas esperando, `mapped() 230.600× / 26,95 s`). Próximo: **Raio-X de VRAM e GPU (Opção A)** via **AMD RMV / RGP**.

## 8d. Teste no jogo com VKD3D-Proton — DESCARTADO pelo usuário (`2026-12-02`, run 5)

- **Run 5 (`run-belobug-vkd3d-5-release.log`, `c171619` + `VICTORY_DXC_OPT=all`): caiu ainda no menu (`10` draws/frame), ~3 min após abrir.** Os shaders já não travam o `dxil-spirv` (nenhum DXIL sem `.spv` entre os `4.556` arquivos do `dump`: a receita R resolveu a recursão). A queda agora é **memória da placa**: `333×` `vr -2` (`VK_ERROR_OUT_OF_DEVICE_MEMORY`) em `d3d12_command_queue_execute` e na fila de transferência do VKD3D, e `0x8007000E` ao criar pipeline. Com a VRAM já no limite no caminho nativo, o VKD3D (heaps e descritores próprios) não cabe nos 6 GB. **Usuário descartou a frente.** Cache de pipelines nativo restaurado.

- **Pasta de teste `D:\victory-data\vkd3d\`:** cópia idêntica do `victory.exe` da base (`target\release`, 30/11 21:02, hash conferido) + `d3d12.dll`/`d3d12core.dll` do **VKD3D-Proton v3.1** (`D:\victory-refs\vkd3d-proton-3.1-dl`, SHA-256 `b85ea821…` = digest do GitHub) + `dxgi.dll` do **DXVK v3.1.1** (`D:\victory-refs\dxvk-3.1.1-dl`, SHA-256 `40565b4a…` = digest do GitHub; o VKD3D não traz DXGI). Imports conferidos: `d3d12.dll` (3 funções) e `dxgi.dll` (`CreateDXGIFactory2`) existem nas DLLs.
- Firewall: exe novo, regras Inbound/Outbound Block antes do run. A base em `target\release` não foi tocada; para desfazer, basta apagar a pasta.
- **Run 1 (`run-belobug-vkd3d-release.log`, 01/12 00:46): não abriu.** O VKD3D subiu (SM 6.6–6.8, mutable descriptors, descriptor buffer, `EXT_dgc` para `ExecuteIndirect`), mas limita o heap de views a **1.000.000** (o VIctory pede 4.194.304/2.097.152 e cai sozinho para `views=1000000 raw_twins=false`). Caiu ~1 s depois com **stack overflow** (`0xc00000fd`) em `d3d12core.dll` na thread `victory-pipelines-2`: o compilador do VKD3D (`dxil-spirv`, recursivo) estoura a pilha padrão de 2 MiB dos workers de pipeline (`pipeline/make.rs:675`, sem `stack_size`). **Contorno sem código:** `RUST_MIN_STACK=67108864` (64 MiB, só reserva) para as threads Rust sem tamanho explícito. Risco que sobra: pipeline compilado numa thread do título e o heap menor (índices de view acima de 1 M viram o slot nulo).
- **Run 2 (`run-belobug-vkd3d-2-release.log`, com `RUST_MIN_STACK=64 MiB`): não abriu.** Mesmo `0xc00000fd` em `d3d12core.dll`, agora na `victory-pipelines-0`, com a pilha mostrando a **mesma função chamando a si mesma** (`+0x1b0091` repetido) e minidump de 89 MB (antes 23): recursão sem fim, não falta de pilha. Os 22 shaders traduzidos no boot dos dois runs passam sem erro no `dxil-spirv` de linha de comando (`3b08c73`, opções básicas), então o defeito está no caminho do VKD3D com as opções dele (ou em código do próprio VKD3D), sem símbolos para localizar. **Teste no jogo parado** (decisão pendente do usuário): só seguiria com despejo de shaders do VKD3D e 1 worker para achar o culpado, sem garantia de contorno.
- **Run 3 (`run-belobug-vkd3d-3-release.log`, 1 worker + `VKD3D_SHADER_DUMP_PATH=…\vkd3d\dump`): mesma queda, culpado achado.** `<hash>.dxil` (hash do VKD3D; cópia em `D:\victory-refs\rga-out\vkd3d-bug`) é o único DXIL despejado sem `.spv`. **Reproduzido offline:** `dxil-spirv --legacy-structurizer` estoura a pilha (`0xC00000FD`); o reestruturador novo converte sem erro. O VKD3D v3.1 embute o `dxil-spirv` `8b48f0e` (26/10), e o reestruturador foi reescrito do zero em 27/10 (PR #326). **Saída:** build de CI do VKD3D master com o reestruturador novo — run `43431863896` (commit `5b1089c89d`, 13/11, `dxil-spirv` `114e664`), artefato `vkd3d-proton-master-5b1089c8…` 9,7 MB, digest `sha256:5ca7ce34…`.
- **Montado para o run 4:** artefato de CI baixado em `D:\victory-refs\vkd3d-proton-ci-5b1089c-dl` (zip conferido com o digest do GitHub); `d3d12.dll`/`d3d12core.dll` dele trocados na pasta de teste. O VKD3D tinha gravado o cache dele no diretório atual (`D:\victory-belobug\vkd3d-proton.cache`): movido, com os dumps e logs do run 3, para `D:\victory-data\vkd3d\run3-v3.1`; o bloco novo usa `VKD3D_SHADER_CACHE_PATH=D:\victory-data\vkd3d`.
- **Run 4 (`run-belobug-vkd3d-4-release.log`, build de CI): avançou (183 de 184 shaders convertidos, ~15 s), caiu no `<hash>.dxil`** (cópia em `D:\victory-refs\rga-out\vkd3d-bug`). **Este trava até o `dxil-spirv` mais novo, com os dois reestruturadores.** Causa localizada com um amostrador de pilha nosso (`D:\victory-refs\stackgrab\sampled.exe` = CLI do `dxil-spirv` com símbolos + amostragem; `SAMPLE_MS`): **recursão mútua infinita entre `CFGNode::find_common_dominator` (`node.cpp:401`) e `CFGNode::recompute_immediate_dominator` (`node.cpp:628`)**, no recálculo de dominadores durante a reestruturação. Os 128 blocos do DXIL são alcançáveis (não é código morto): é defeito do `dxil-spirv` com o formato do nosso grafo.
- **Contorno achado offline:** o mesmo DXIL passado pela receita "R" do otimizador do DXC (§8c) converte sem erro nos dois reestruturadores; o `c64da09` otimizado passa no reestruturador novo (o do build de CI). Ou seja: **quando o tradutor emitir DXIL otimizado (o plano do usuário), o caminho VKD3D provavelmente anda mais**. Reportar ao `dxil-spirv` exigiria anexar shader derivado do jogo (regra 5): não fazer.
- **Versões antigas do VKD3D (teste offline `2026-12-01`, pergunta do usuário):** CLI do `dxil-spirv` compilado no commit que cada release embute (worktrees em `D:\victory-refs\dxil-spirv-old\<tag>`, builds em `<tag>-build`). Nenhuma converte os **dois** DXIL crus:

  | VKD3D (dxil-spirv) | `c64da09` cru | `6002a8d` cru | `c64da09` R | `6002a8d` R |
  |---|---|---|---|---|
  | v2.14.1 (`33cd5b2`, 12/2024) | cai (`0xC0000005`) | ok | ok | ok |
  | v3.0a (`4e36bab`, 11/2025) | estoura pilha | estoura pilha | **ok** | **ok** |
  | v3.0.1 (`62dbb07`, 05/2026) | estoura pilha | estoura pilha | estoura pilha | ok |
  | v3.1 (`8b48f0e`) | estoura pilha (run 3) | — | — | ok |
  | CI `5b1089c` (`114e664`) | ok | estoura pilha (run 4) | ok | ok |

  v2.12 (`b03d68d`) não compila aqui (submódulos SPIRV-Tools/Headers incompatíveis); não insistido. **Conclusão:** versão antiga não contorna com o DXIL atual. Com DXIL otimizado (receita R), v3.0a e o build de CI convertem os dois culpados conhecidos; outros shaders ainda podem cair (cada run achou um culpado novo).
- **Teste no jogo pausado** (até `2026-12-02`) até o tradutor otimizar o DXIL. Pasta `D:\victory-data\vkd3d` mantida (build de CI + DXVK); `run3-v3.1` guarda os dumps antigos.
- **Run 5 montado (`2026-12-02`, `run-belobug-vkd3d-5-release.log`, cidade):** `D:\victory-data\vkd3d\victory.exe` = `c171619` (`release --features ab`, SHA-256 `8a920a97…`, igual a `target\release`; o antigo virou `victory-old-3011.exe`), DLLs = build de CI `5b1089c` + DXGI do DXVK `3.1.1`. **`VICTORY_DXC_OPT=all`** (receita R em todos os shaders, não só nos `34%` do filtro: os dois culpados conhecidos só convertem otimizados; a chave do cache de shaders inclui o modo, então a 1ª carga traduz de novo sem tocar no cache seletivo); `RUST_MIN_STACK=64 MiB`; `VKD3D_SHADER_CACHE_PATH` na pasta. **Cuidado com o cache de pipelines:** o `host-pipelines.bin` em `cache-belobug\pipelines` é uma biblioteca do driver; o VKD3D gravaria a dele por cima e o próximo run nativo recriaria todos os PSOs. O bloco copia a pasta para `pipelines-nativo-bak` antes e a devolve depois que o jogo fecha. Se cair num shader novo: o `dump` da pasta guarda o DXIL sem `.spv`.
- **Leitura:** se o barco ficar mais rápido, é forte indício a favor do compilador do caminho Vulkan. Se ficar igual ou pior, não prova nada contra (a camada VKD3D/DXVK e o DXGI diferente podem comer o ganho; a lógica de pressão de memória passa a ler números do Vulkan). Logs do VKD3D/DXVK na própria pasta.

