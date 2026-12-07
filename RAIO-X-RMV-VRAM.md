# RAIO-X-RMV-VRAM.md — Raio-X de VRAM e Churn no AMD RMV (`v8` `4f61aac`)

> **Data:** `2026-12-01` · **Build:** `D:\victory-belobug` (`rdna1` @ `4f61aac`, `TRANSLATOR_VERSION=8`, `release --features ab`)
> **Cenário:** Barco (`making=0`), HD `1280x720`, perfil `series-s`, `PORT_CBV=1`, `INDIRECT_BATCH=2`, `VICTORY_TEXTURE_POOL=0`, `VICTORY_MESH_FREE_MB=64`
> **Evidências:** [capture-boat-v8.rmv](file:///D:/victory-data/capture-boat-v8.rmv) (snapshot `"boat"` em `375,338653s`, AMD RDTS `2026-10-02-1872`), prints do RMV UI e [run-belobug-rmv-release.log](file:///D:/victory-data/run-belobug-rmv-release.log) (`14,8 MB`, `0 ERROR`, `no room budget_mb=4993..4998 used_mb=4616..4867 texture_room_mb=0 targets_peak_mb=1600`).
> **Decodificação cruzada:** os números abaixo combinam os valores exatos da UI do RMV com a decodificação offline de todos os `89` chunks (`21.305.605` tokens até o snapshot; `340,6 MB` descomprimidos nos 3 streams) feita pelo parser RMT em scratch (`rmv_xray`), batendo 1:1 com os totais da UI (`9,78 GiB` / `8,67 GiB` / `1,11 GiB` / `20.783` allocs).

---

## 1. Resumo Executivo (os 4 achados principais)

1. **`Local (BAR)` de `256 MiB` está estourado em 200% (`513,02 MiB` pedidos) → `483,0 MiB` (ambos os `DescriptorHeap`s de 4M + gêmeos `Internal`) rebaixados para a RAM do sistema:**
   Com `PORT_CBV=1` + `raw_twins=true` (`4.194.304` descritores por heap), existem **2** `DescriptorHeap`s shader-visible vivos de `128,00 MiB` + **2** alocações `Internal` (`res_type=16`) de `128,00 MiB` no `Local (BAR)`. Como a RX 5600 XT sem ReBAR tem só `256 MiB` de BAR, **`483,0 MiB` (`120,75 MiB × 4`) estão fisicamente na RAM (`Host`) via PCIe 3.0** (`Local` ficou com `0,1 MiB`), visível na rosca *Committed Host memory* do RMV.
2. **Churn de `~1,30 GiB/s` (`~180 MiB/frame`) em `Invisible (VRAM)` causado por `mesh_scratch`:**
   No barco estável (`[330..375,34s]`), o processo faz **`~120` novos `CreateCommittedResource` por segundo** (`74,2/s` de `16 MiB` + `29,3/s` de `4 MiB` + `29,7/s` de `256 KiB`), gerando **`~4,8 GiB/s`** de atualizações na tabela de páginas do kernel WDDM (`pid=4`), **`130.400` esperas em `mapped()` (`16.070 ms`, `+336/s` no fim do run)** e **`882,7 MiB` de VAs já `VirtualFree`das ainda presas na PageTable** no snapshot. *Ressalva importante já provada:* apenas subir `VICTORY_MESH_FREE_MB=256` já foi testado antes no `#71` ([DIARIO-HISTORICO.md](file:///D:/projeto-contexto/DIARIO-HISTORICO.md#L93-L94)) — cortou o churn pela metade, mas gastou `+24 MiB` de VRAM e deu **`0` ganho de FPS** (`5,2` vs `5,3`).
3. **Os `~1,2 GB` de VRAM fora do contador explícito são estruturais, não um único vazamento:**
   Dentro dos `4.262,1 MiB` pedidos em `Invisible (VRAM)`, somam-se **`328,8 MiB`** de folga de alinhamento em alocações `Committed` unitárias (`206,0 MiB` só em `Texture`, dos quais `86,7 MiB` vêm de `8.554` texturas `<= 64 KiB`; `82,3 MiB` em `1.316` alocações de `64 KiB` para `GpuEvent`!), **`133,3 MiB`** livres dentro de pools de `ShaderPipeline` (`255,3 MiB` mapeados para `122,7 MiB` de PSOs), **`43,8 MiB`** em alocações vazias (ex.: `41,24 MiB` em `0x4fb2c0000`), **`55,2 MiB`** de `CommandBuffer`, **`152,5 MiB`** de buffers de cópia/indiretos/VB e **`8,7 MiB`** de metadados HTILE/DCC.
4. **`VICTORY_TEXTURE_MIP_DROP=1` (`>= 1024 px`) economizaria apenas `~187,4 MiB` aqui:**
   No perfil `series-s` em `720p`, `RenderTarget` (`840,8 MiB`), `Buffer`/`IndexBuffer` (`1.256,4 MiB`), texturas **`UAV` (`565,9 MiB`)** e texturas `< 1024 px` (`352,1 MiB`) compõem a enorme maioria da VRAM; restam apenas `348` texturas `1024–2047px` com mips (`246,1 MiB`) + `55` `>= 2048px` (`3,8 MiB` com mips).

---

## 2. Segmentos físicos e Visão de Heaps (`Heap overview`, snapshot `"boat"` @ `375,339s`)

- **Segmentos físicos reportados pelo driver (`GpuMemSegment`):**
  - `Local` (CPU-visível / BAR, SAM desativado): **`256,00 MiB`** (`phys_base=0x0`)
  - `Invisible` (VRAM exclusiva GPU): **`5.872,00 MiB` (`5,73 GiB`)** (`phys_base=0x1000_0000`) → Total VRAM = **`6.128,00 MiB`**
  - `Host` (RAM do sistema): **`16.275,4 MiB` (`15,89 GiB`)**

| Heap RMV | Total físico | Pedido (Virtual) | Bound | Unbound | Allocs | Ocorrência física na PageTable no `"boat"` |
|---|---:|---:|---:|---:|---:|---|
| **Local (BAR)** | `256,00 MiB` | **`513,02 MiB`** *(OVER)* | `512,38 MiB` | `0,6 MiB` | 21 | `Loc=0,1 MiB`, `Inv=0,0 MiB`, **`Sys=483,0 MiB`**, `Unm=29,9 MiB` |
| **Invisible (VRAM)** | `5,73 GiB` | `4,16 GiB` (`4.262,1 MiB`) | `3,67 GiB` (`3.755,1 MiB`) | `507,0 MiB` | 12.485 | `Inv=4.216,7 MiB`, **`Sys=31,1 MiB`**, `Unm=14,2 MiB` |
| **Host (RAM)** | `15,89 GiB` | `5,12 GiB` (`5.240,9 MiB`) | `4,50 GiB` (`4.610,8 MiB`) | `630,1 MiB` | 8.277 | **`Inv=77,1 MiB`**, `Sys=4.868,6 MiB`, `Unm=295,1 MiB` |
| **Total no snapshot** | — | **`9,78 GiB`** | **`8,67 GiB`** | **`1,11 GiB`** | **20.783** | Dentro das VAs vivas: **`VRAM=4.293,9 MiB`**, **`Sys=5.382,8 MiB`** |

**PageTable global do KMD (`pid=4`) no snapshot `"boat"`:**
- Total mapeado em VRAM no sistema: **`5.229,1 MiB`** (`Local=16,1` + `Invisible=5.213,0`).
  - Dentro de `VirtualAlloc`s vivas do `victory.exe`: **`4.293,9 MiB`** (`0,1` BAR + `4.293,8` Invisible).
  - Fora de `VirtualAlloc`s vivas: **`935,2 MiB`** (`16,0` Local + `919,2` Invisible) → **`882,7 MiB` sobrepõem VAs que o `victory.exe` já deu `VirtualFree`** (KMD VidMm atrasado para desmapear no churn de `5+ GiB/s`; `+2.741,4 MiB` continuaram sendo desmapeados nos 4,7s finais após o snapshot, e uma amostra `0x12ae60000` recebeu `Map` `72 ms` depois do `VirtualFree`), e **`52,4 MiB`** nunca foram alocados pelo processo (DWM/SO).

---

## 3. Detalhamento dos `Local (BAR)` e `DescriptorHeaps`

Alocações `>= 64 MiB` no `Local (BAR)` ao longo da sessão:
- `t=10,74s` / `10,85s`: `0x102530000` + `0x202530000` (`128 + 128 MiB`, liberados antes do snapshot)
- `t=12,16s` / `12,30s`: **`0x10a570000`** (`DescriptorHeap`, `4M` views c/ `raw_twins`) + **`0x20a570000`** (`Internal` gêmeo, `128 MiB`) — **vivos no snapshot** (`Sys=120,75 + 120,75 MiB`, `Unm=7,25 + 7,25 MiB`)
- `t=123,82s` / `123,98s`: **`0x11e570000`** (`DescriptorHeap` #2, `128 MiB`) + **`0x21e570000`** (`Internal` gêmeo #2, `128 MiB`) — **vivos no snapshot** (`Sys=120,75 + 120,75 MiB`, `Unm=7,25 + 7,25 MiB`)
- Os demais `5` `DescriptorHeap`s vivos (`2.048`, `256` e `2` descritores) somam `< 0,05 MiB` e ficaram em `Local`.

---

## 4. Breakdown completo de Recursos no Snapshot `"boat"` (sem deduplicação de implícitos)

> Nota: sem o filtro de `MarkImplicit` (que no D3D12 oculta `Image`/`Buffer` em favor do `Heap` wrapper), enxergam-se todos os `26.790` recursos de uso direto abaixo.

| Categoria (`RmtResourceUsageType`) | Qtd | Virtual (MiB) | VRAM física (MiB) | System física (MiB) | Unmapped (MiB) | Detalhes / Metadados / Slack |
|---|---:|---:|---:|---:|---:|---|
| **`Texture`** (total) | 10.016 | 1.355,2 | **1.331,4** | 23,6 | 0,1 | Core `1.355,2`, meta `0,0`; slack de alocação **`206,0 MiB`** (`13,2%`) |
| **`Buffer`** (`usage != IB/VB/RT`) | 5.664 | 4.474,6 | **704,5** | 3.586,0 | 184,1 | Em VRAM: `551,9` `0x0000` + `84,0` `0x0003` + `39,6` `0x0081` + `28,9` `0x0100`; slack `14,3` |
| **`IndexBuffer`** (`usage=0x0040`) | 46 | 560,0 | **551,9** | 0,1 | 8,0 | `31` `>= 16 MiB` (`492,0 MiB`) + `15` `1–16 MiB` (`59,9 MiB`) |
| **`RenderTarget`** | 301 | 844,6 | **840,8** | 2,9 | 1,0 | Core `843,9`, meta `0,8`; slack **`18,7 MiB`** |
| **`DepthStencil`** | 73 | 188,0 | **186,0** | 1,5 | 0,4 | Core `180,1`, **HTILE `7,9 MiB`**; slack **`7,5 MiB`** |
| **`ShaderPipeline`** | 3.679 | 122,3 | **122,7** | 0,1 | 0,5 | Em pools de `255,3 MiB` (`128 + 64 + 32…`) → **`133,3 MiB` unbound** |
| **`CommandBuffer`** | 1.322 | 819,9 | **55,2** | 703,4 | 61,3 | — |
| **`Descriptors`** | 7 | 256,0 | **0,0** | **241,5** | 14,5 | Os 2 heaps de `128 MiB` rebaixados para RAM |
| **`Internal`** | 4.308 | 257,6 | **0,0** | **247,6** | 14,6 | Inclui os 2 gêmeos de `128 MiB` dos `DescriptorHeap`s |
| **`GpuEvent`** | 1.317 | 0,0 | **0,0** | 0,0 | 0,0 | Consomem **`82,3 MiB`** (`1.316 × 64 KiB`) de VRAM como slack nas suas VAs (`pref=1`) |
| **Unbound em `Invisible (VRAM)`** | — | — | **~432,5** | — | — | `328,8 MiB` slack `Committed` + `133,3 MiB` pools + `44,9 MiB` (`43,8 MiB` físico) em 9 VAs vazias |

### Quebra de `Texture` (`10.016`) por uso e resolução (para avaliar `MIP_DROP` e pool)

| Subconjunto de texturas | Qtd | Virtual (MiB) | VRAM física (MiB) | Observação / economia estimada |
|---|---:|---:|---:|---|
| **`UAV` (`ShaderWrite`, sem RT/DS)** | 388 | — | **565,9** | Inclui `2× 32 MiB` `30×17×512` 3D; `MIP_DROP` não altera |
| **Sampled pura `>= 2048 px`** | 55 | 93,3 | **92,9** | Apenas `3,8 MiB` têm `mips > 1` → `MIP_DROP`: **`~2,8 MiB`** |
| **Sampled pura `1024–2047 px`** | 348 | 324,1 | **320,4** | `246,1 MiB` têm `mips > 1` → `MIP_DROP`: **`~184,5 MiB`** |
| **Sampled pura `512–1023 px`** | 587 | 194,0 | **188,7** | Intocada por `MIP_DROP >= 1024` |
| **Sampled pura `< 512 px`** | 8.507 | 154,7 | **143,9** | As `8.554` texturas `<= 64 KiB` usam `180,1 MiB` de alloc p/ `93,4 MiB` de dado (**`86,7 MiB` slack**) |
| **`Texture3D` pura** | 131 | 20,2 | **19,5** | Excluída de `MIP_DROP` |
| **Total Sampled pura (`MIP_DROP` total)** | **9.628** | **786,4** | **765,5** | Economia total estimada de `MIP_DROP`: **`~187,4 MiB`** |

---

## 5. Dinâmica no barco (`[330s..375,34s]`, `dur = 45,34s`)

- **Picos por janela de 30s (`VAlloc` / `PT_Map`):**
  - `[0..90s]` (menu/carga inicial): `67–671 MiB/30s`
  - `[120..150s]`: `21.792 MiB` Inv (`PT_Map 52,9 GiB`)
  - `[210..240s]`: `26.351 MiB` Inv (`PT_Map 58,9 GiB`)
  - **`[330..360s]` (barco):** `40.795` `VirtualAlloc` (`37.365 MiB` Inv), `40.902` `VirtualFree`, **`PT_Map 83,6 GiB` / `PT_Unm 61,3 GiB`**
  - **`[360..375,34s]` (15,34s antes do snapshot):** `23.561` `VirtualAlloc` (`22.772 MiB` Inv), `23.788` `VirtualFree`, **`PT_Map 51,4 GiB` / `PT_Unm 37,5 GiB`**
- **Origem exata nos últimos 45,34s (`Stream[1]`):**
  - `mesh_scratch` (Buffers `16 MiB` `74,2/s` + `4 MiB` `29,3/s` + `256 KiB` `29,7/s`) + `CommandAllocator` (`64 KiB` `179,1/s` em `pref=1` + `682/s` em `pref=2`).
  - **Motivo em [mesh_scratch.rs](file:///D:/victory-belobug/crates/victory-gpu/src/mesh_scratch.rs#L67-L87) e [host.rs](file:///D:/victory-belobug/crates/victory-gpu/src/host.rs#L572-L576):** com `VICTORY_MESH_FREE_MB=64` e `trim_free_floor()` cortando `FREE_CHUNKS` para `32 MiB` a cada 1s durante `no room`, os chunks excedentes de `16 MiB` são aposentados (`retiring = 176–196 MiB`) em vez de reusados, mantendo `mesh_chunks` em `~556 MiB` enquanto cria `~120` novos `Committed` buffers/s e gera `+336/s` esperas de `mapped()` no `host.rs`.

---

## 6. Implicações para a sequência de ação

1. **Passo imediato recomendado:** capturar **1 frame no RGP** (`capture-rdts.ps1 -Mode rgp`) sobre `v8` (`4f61aac`) — o RMV não mede tempo de execução nem stalls na GPU. Só o RGP confirma se os **`483 MiB` de `DescriptorHeap` na RAM (PCIe 3.0)** ou o churn WDDM estão gerando stalls de memória nos ~`110–130 ms` de GPU, ou se o tempo de GPU é dominado por ALU/fillrate/passes específicos (`RenderTarget`/`UAV`/compute).
2. **Alavancas rankeadas pelo RMV (para usar conforme o RGP confirmar):**
   - **Se RGP mostrar stall de memória/PCIe/descritores:** atacar o **`HostHeap` / `Local BAR`** (`2 × 4M` heaps estourando `256 MiB` → investigar por que há `2` heaps vivos de `128 MiB` + `128 MiB Internal`, já que o log mostra uso máximo em `slot=967.877`).
   - **Para VRAM (`texture_room_mb=0`) sem depender só de `187 MiB` de `MIP_DROP`:** avaliar `VICTORY_LEVELS_ON_DEMAND` ou subalocação de texturas `<= 64 KiB` (`86,7 MiB` slack em `8.554` Committed) + `D3D12_HEAP_FLAG_CREATE_NOT_ZEROED`.
   - **`VICTORY_MESH_FREE_MB=256` sozinho:** já testado e descartado em FPS no `#71` (`5,2` vs `5,3` fps, `+24 MiB` VRAM); só retestar em conjunto com `VICTORY_WAIT_RESIDENT` se RGP apontar bolha de submissão/VidMm na GPU.

---

## 7. Raio-X RMV na Cidade (`v9 + 1B + Data 32 MiB`, `capture-city-v9-1b.rmv`, `2026-12-06`)

Decodificação offline do stream completo de `D:\victory-data\capture-city-v9-1b.rmv` (snapshot `"captura-06-12"`, `49.299.226 B`; validador checado em `capture-boat-v8.rmv` com `43.679.639/43.679.639 B`, `0` misses em `233.902` `VFREE` e match `99–100%` com a Seção 1):

- **Totais virtuais:** `Local(BAR) 574,09 MiB` (`24` allocs sobre `256 MiB` físicos) · `Invisible(VRAM) 5.470,85 MiB` (`5.080` allocs) · `Host(RAM) 5.777,93 MiB` (`8.877` allocs).

| Fatia em `Invisible (VRAM)` | VA (`MiB`) | Bound útil (`MiB`) | Slack (`MiB`) | Comparação / origem |
|---|---:|---:|---:|---|
| **`Buf_32MiB`** (bypass pré-fix) | `1.376,00` | `1.376,00` | `0,00` | `43 × 32 MiB` (pico `2.381 MB` no log) por `SLOT_BYTES=16 MiB`; corrigido p/ `4 × 32 = 128 MiB` compartilhados (`scratch 206 MB`) |
| **`Img_CommittedTex`** (`> 64 KiB`, `2.257`) | `1.057,88` | `857,00` | **`200,87`** | `1.421` allocs caem em `256 KiB` (`0,25 MiB`) por granularidade do driver (~`89 KiB` perdidos/textura) |
| **`Img_RT_or_DS`** (`278` RT + `177` DS) | `988,29` | `956,78` | `31,51` | `RenderTarget 739,41 MiB` (`2×31,88`, `6×21,38`, `1×21,25`, `4×15,94`) + `DepthStencil 217,37 MiB` (`1×40,94`) |
| **`Buf_Other + Buf_16MiB`** (`670` + `6`) | `752,31` | `738,38` | `13,93` | Buffers reais de cena/frame (`frame_buffers 519`); exclui os `464 MiB` espelhados do pool `1B` |
| **`ImgPool`** (`1B`, `29 × 16 MiB`) | `464,00` | `464,00` | `0,00` | `23.227` texturas pequenas (`294,68 MiB` vivas + `169,32 MiB` células livres) vs `9.688` committed (`1.137,5 MiB`) no barco |
| **`Img_UAV_Tex`** (`349`) | `453,30` | `420,13` | `33,18` | Texturas UAV (`RT+DS+UAV = 1.376,91 MiB` bound / `1.441,59 MiB` VA dentro de `targets_mb`) |
| **`ShaderPipeline`** (`2.727` PSOs) | `255,94` | `100,88` | **`155,06`** | Arena potências-de-2 do driver (`128 MiB` c/ `114,74` livres, `64 MiB` c/ `20,05` livres, `32/16/8/4`) |
| **`CmdBuf / Internal_0f`** (`1.253 × 64 KiB`) | `78,38` | `78,38` | `0,00` | Memória de command buffers em VRAM |
| **`Empty_Unbound`** (`6` VALLOCs) | `44,75` | `0,00` | `44,75` | Reservas vazias do driver (`41,25 + 2,50 MiB` etc., igual ao barco) |
| **Total `Invisible (VRAM)`** | **`5.470,85`** | `4.991,55` | **`479,30`** | **`658,56 MiB`** driver puro (`479,30` slack + `179,26` shaders/CmdBuf) |

- **Alvo direto pós-fix `data_slots`:** estender o pool `1B` para texturas de **`64–256 KiB`** ataca diretamente os **`200,87 MiB`** de desperdício por alinhamento de `256 KiB` em `Img_CommittedTex` sem sacrificar texturas visuais.
