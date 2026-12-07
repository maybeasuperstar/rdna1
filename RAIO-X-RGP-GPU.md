# Raio-X de GPU (AMD RGP / SQTT) — Cena do Barco (`v8` `4f61aac`)

> **Arquivo analisado:** `D:\victory-data\capture-boat-v8.rgp` (`144,28 ms` úteis no Frame `4926`) + log `D:\victory-data\run-belobug-rgp-release.log` (`64.588` linhas), sobre `victory-belobug` branch `rdna1` @ `4f61aac` (`v8`, `release --features ab`, `PORT_CBV=1`, `INDIRECT_BATCH=2`, HD `1280x720`, Series S, RX 5600 XT).
> **Decodificação SQTT:** parser próprio GFX10 (`layout=1`, `SQTT_VERSION_2_4 = 7`), **`100%` validado** em ambos Shader Engines — SE 0 (`9.821.850` pacotes, `0` desconhecidos, **`2.672.131 / 2.672.131` `WaveEnd`s casados**) e SE 1 (`9.828.418` pacotes, `0` desconhecidos, **`2.671.423 / 2.671.423` `WaveEnd`s casados**). Clocks verificados via marcadores `REALTIME` (`100 MHz`) vs shader (`1.530,0 MHz` média, `~1.560 MHz` pico) e `ClockCalibration` (`QPC 10 MHz`).

## 1. Resumo executivo (por que dá ~`7 fps` / `144,28 ms` na GPU)

O frame de `144,28 ms` (`6,93 fps`) **não é limitado por fillrate bruto nem pela emulação de barycentrics (`GS`)**: a RX 5600 XT passa **`43,0%` do frame com ZERO waves ativas (`61,98 ms` de silêncio completo na SE 0)** e, quando ativa (`82,30 ms`), opera com apenas **`22,5%` de ocupação média (`161,8 / 720` slots de wave por SE)** — resultando em **`12,8%` (`92,3 / 720`) de ocupação média no frame inteiro**.

Os três gargalos reais medidos no hardware são:

1. **Serialização 1-a-1 do `mesh_indirect` (`55,56 ms` de parede = `48%` da execução em CB, com `23,29 ms` de GPU totalmente vazia):** os **`2.492`** draws indiretos de malha rodam em cadeia bloqueante (`[Convert(1,1,1) -> Bar(vs+ps+cs+pfp) -> MeshCS -> Bar(vs+ps+cs+pfp) -> Draw -> Bar(vs+cs)]`) reutilizando o mesmo offset 0 do chunk scratch a cada draw. Isso mantém o `MeshCS` com ~`4–5%` de ocupação (`21,73 ms` ativos para apenas `1.291,7 Mcyc`) e responde por **`72,2%` (`24,62 / 34,08 ms`)** de todo o tempo morto dentro de command buffers.
2. **Gaps entre submits na fila (`26,95 ms` na `Universal`, `18,7%` do frame):** divididos entre **`12,87 ms` de espera pós-submit (`WaitSem` em semáforo externo/KMD com `0` signals internos casados, parte junto com paginação/DMA)**, **`11,66 ms` de CPU atrasado** (`ExecuteCommandLists` chegou depois de a GPU esvaziar) e **`2,41 ms` de KMD/escalonador**.
3. **Compute passes nativos pesados limitados por VGPR (`28,80 ms` ativos, `8.640,1 Mcyc`):** passes de tela cheia (`v149–v256`) travados em ocupação baixa (`<= 4 waves/SIMD`), além de **`22,89 ms` de `VsPs`** distribuídos dentro e fora dos draws de malha.

---

## 2. Linha do tempo nas filas (`QueueEvent` — 5 frames capturados)

- **Contexto do log:** fora da janela de captura SQTT, o barco rodava em **`5,7–7,8 fps`** (`127,4–174,9 ms`, `3.480–3.802` draws, `46,8–58,9 on the GPU`); durante o dump SQTT, caiu momentaneamente para **`0,7 fps / 1.487,9 ms`** (`3.624` draws).
- **Hardware (`AsicInfo`):** AMD Radeon RX 5600 XT (`dev=0x731f`, `2 SE`, `18 CU/SE`, `2 SIMD/CU`, `20 wave/SIMD` = `720` waves/SE, `vgpr/simd=1024`, `core_clk=1560 MHz`, `mem_clk=875 MHz`).
- **Filas (`2.834` eventos):** `1 × Universal` (`1.322` CBs, `593,15 ms` somados) + `2 × Dma` (`233` CBs, `21,16 ms` somados); `1.555 CmdBufSubmit`, `1.078 SignalSem`, `196 WaitSem`, `5 Present`.
- **Consistência entre frames (`4922..4926`):** `span = 132,04–152,11 ms`; GPU ocupada (qualquer fila) **`117,32–120,37 ms`**; gaps entre submits **`14,72–32,60 ms`** (`Present 4925->4926 = 149,57 ms`).

### Decomposição calibrada dos `26,95 ms` de gaps na fila `Universal` (Frame `4926`)

| Origem do gap (QPC `10 MHz` vs GPU `100 MHz`) | Soma (`ms`) | `%` do frame | Principais ocorrências |
|---|---:|---:|---|
| **`WaitSem` pós-submit** (CPU já havia enviado; semáforo externo KMD/WDDM sem `Signal` interno) | **`12,87`** | `8,9%` | `+4,30 ms` (`[2,55..6,85]`), `+6,32 ms` do gap de `13,77 ms` (`dma_busy=true`), `+1,66 ms` (`[112,83..114,49]`), `+0,38 ms` |
| **CPU submission starvation** (`cpu_sub > prev_gpu_end`) | **`11,66`** | `8,1%` | `+7,46 ms` antes de `0x87562` (`[18,90..26,35]`), `+3,43 ms` antes de `0x874e2` (`[103,02..106,44]`), `+0,78 ms` antes de `0x87866` |
| **KMD / escalonador pós-submit** | **`2,41`** | `1,7%` | Pequenos intervalos sem `WaitSem` (`0,80 ms`, `0,26 ms`, etc.) |
| **Total gaps na `Universal` (`f_start..f_end`)** | **`26,95`** | `18,7%` | (`26,64 ms` considerando sobreposição com os `43` CBs `Dma = 2,54 ms`) |

---

## 3. Radiografia interna da GPU no Frame `4926` (`144,28 ms`, SE 0 e SE 1)

| Métrica SQTT | SE 0 | SE 1 | Observação |
|---|---:|---:|---|
| **Waves executadas** | `2.671.540` | `2.670.822` | Vida média ~`7.498–7.547` ciclos (`~4,9 us`) |
| **Tempo com ≥1 wave (`wave_active`)** | **`82,30 ms` (`57,0%`)** | **`83,32 ms` (`57,7%`)** | Execução real de shaders (além dos `2,54 ms` DMA) |
| **Tempo com 0 waves (`0_waves_idle`)** | **`61,98 ms` (`43,0%`)** | **`60,97 ms` (`42,3%`)** | `26,64 ms` inter-CB + `34,08 ms` intra-CB + `1,26 ms` borda |
| **Ocupação quando ativa (`waves/720`)** | `161,8` (`22,5%`) | `160,8` (`22,3%`) | Pico `720/720` apenas em clears/copies internos |
| **Ocupação no frame inteiro** | `92,3` (`12,8%`) | `92,8` (`12,9%`) | Margem massiva de ALUs ociosas |

### Decomposição dentro dos `263` CBs (`115,94 ms` span = `81,86 ms` ativos + `34,08 ms` `0-wave DEAD`)

| Classe de CB / Etapa (SE 0, ponderado por concorrência de waves) | Qtd | Span / Parede (`ms`) | `wave_active` (`ms`) | `0-wave_dead` (`ms`) | `%` do `0-wave_dead` intra-CB |
|---|---:|---:|---:|---:|---:|
| **Mesh CBs** (`16` CBs; `8.053` eventos, `7.980` barreiras) | `16` CBs | **`59,97`** | `35,35` | **`24,62`** | **`72,2%`** |
| **Non-Mesh CBs** (`247` CBs; `3.599` eventos, `3.096` barreiras) | `247` CBs | `55,97` | `46,51` | `9,46` | `27,8%` |
| **Dentro de barreiras** (todos os CBs; `11.076` barreiras) | `11.076×` | (`98,91` span) | (`79,44` drenando) | **`19,46`** | `vs+ps+cs+pfp` (`5.487×`: `14,56 ms` dead), `vs+ps+cs` (`1.621×`: `1,71`), `vs+cs` (`2.825×`: `1,49`), `waitOnEopTs` (`543×`: `1,45`), `outros` (`600×`: `0,25`) |

> **Por tipo de trabalho (`82,30 ms` ativos na SE 0, corrigindo waves `PS` que sobrepunham após `backbarrier` `vs+cs`):**
> - **Title Native Compute (fora `MeshCompute`/`Convert`):** **`28,80 ms`** (`8.640,1 Mcyc`, `669.280` waves).
> - **Cadeia `mesh_indirect` (`2.492` triplas `[Convert(1,1,1) -> MeshCS -> MeshDraw]`):** parede **`55,56 ms`** (`22,30 us/draw`) = **`32,27 ms` ativos** (`0,76 ms` `Convert` CS + **`21,73 ms` `MeshCompute`** em `54.688` waves / `1.291,7 Mcyc` + **`9,83 ms` `MeshDraw` `VsPs`** em `85.329` waves) + **`23,29 ms` `0-wave_dead`**.
> - **Graphics `VsPs` fora de `MeshCBs` (+ extras em `MeshCBs`):** **`12,17 ms`** (`362.850` waves em `1.708` eventos) + **`0,89 ms`** extras.
> - **Driver Internal (`Clear`/`Copy`):** **`5,91 ms`** (`4.727,5 Mcyc`, `1.431.132` waves — excelente saturação).
> - **Emulação de `Barycentrics` (`GS`, `bary_emul`):** **`1,63 ms`** (`245,0 Mcyc`, `15.055` waves; `1,1%` do frame — **não é gargalo**).
> - *Nota sobre estágio (`id14[3:0]` na SE 0):* `CS` = `2.059.758` waves (`16.957,3 Mcyc`, `84,7%` do trabalho); `VS/PS/GS` = `611.743` waves (`3.074,7 Mcyc`, `15,3%`).

---

## 4. Causa-raiz no código do gargalo #1 (`mesh_indirect` em `D:\victory-belobug`)

1. **`VICTORY_INDIRECT_BATCH=2` já funciona** para o *clamp* do título: `open_batch` (`crates/victory-gpu/src/indirect/batch.rs`) rodou apenas **`170` vezes** no Frame `4926` (`dims=(4,1,1)`).
2. O gargalo está logo abaixo, em [`draw.rs`](file:///d:/victory-belobug/crates/victory-gpu/src/draw.rs#L3555-L3740) (`indirect_mesh_fallback`, chamado em [`draw.rs#L4653`](file:///d:/victory-belobug/crates/victory-gpu/src/draw.rs#L4653) para cada um dos `2.492` draws `kind == MESH`):
   - Executa `mesh_indirect::record` (`Dispatch(1,1,1)`, `856 B` `.cs:v17/s40/w32`, `0,76 ms` de waves) escrevendo em `commands_buffer` (`Commands`, chunk `256 KiB`).
   - Emite `argbarrier` (`commands_buffer`: `UAV -> INDIRECT_ARGUMENT`), que gera `Bar(vs+ps+cs+pfp)`.
   - Executa `ExecuteIndirect(compute)` (**`MeshCS` sozinho** escrevendo em `data_buffer` `16 MiB` `UAV`).
   - Emite `databarrier` (`data_buffer`: `UAV -> SRV|IB`), novo `Bar(vs+ps+cs+pfp)`.
   - Executa `ExecuteIndirect(draw)` (**`MeshDraw` `VsPs`**).
   - Emite `backbarrier` (`data_buffer` `READ->UAV` + `commands_buffer` `INDIRECT_ARGUMENT->UAV`, `Bar(vs+cs)`) e chama `list.mesh_scratch_recycle()` ([`mesh_scratch.rs#L329-L334`](file:///d:/victory-belobug/crates/victory-gpu/src/mesh_scratch.rs#L329-L334)), **zerando `used = 0`** para o próximo draw reutilizar **o mesmo endereço 0 do mesmo buffer**.
   - **Efeito na GPU:** todas as `2.492` cadeias viram uma fila estritamente sequencial (`7.476` barreiras locais do fallback, impossível sobrepor `MeshCS(i+1)` com `Draw(i)` ou rodar múltiplos `MeshCS` juntos para encher as `36` CUs). Observação: `BARRIER_TEST=both` (`#38`) testou apenas pular barreiras do **título**, e o estudo `G2` (`#88–#89`) mediu apenas custo de CPU/dispatch direto, não esse bloqueio na GPU.

---

## 5. Top passes / shaders pesados (Frame `4926`, sem hashes)

### Resumo dos `3.252` pipelines (`CodeObject` ELFs)

- `Cs`: `1.805` (`1.617` wave32, `avg_vgpr=82,0`, `max=256`, **`35` com `scratch > 0`**) | `VsPs`: `1.120` (`.vs`: `1.120` w32, `avg_vgpr=27,7`; `.ps`: `50` w32, `avg_vgpr=80,9`, `max=256`, `scr=0`) | `Gs` (`bary_emul`): `327` (`0` w32, `avg_vgpr=31,6`, `scr=0`).

### Top 15 grupos isolados por barreira (SE 0, `ms` ponderado, após devolução de `PS` pós-`backbarrier`)

| Rank | Tempo (`ms`) | CB | Waves SE0 | `Mcyc` | Tipo / Perfil ELF |
|---:|---:|---|---:|---:|---|
| `#1` | **`5,43`** | `0x87334` | `4.887` | `745,0` | `ASYNC_GROUP(9 ev)` Compute (`max=(15,270,1)`, `70,2 KiB`, **`.cs: v256/s103/lds0/w32`** — limite máximo de VGPR!) |
| `#2` | **`2,54`** | `0x873c0` | `523` | `347,2` | `ASYNC_GROUP(34 ev)` Compute (`max=(4,4,1)`, `13,5 KiB`, `.cs: v63/s102/w64`) — poucas waves longas |
| `#3` | **`1,78`** | `0x878b6` | `82.208` | `1.502,6` | `ASYNC_GROUP(2 ev)` `DriverInternal` (Clear/Copy de alta ocupação, `~844 Mcyc/ms`) |
| `#4` | **`1,18`** | `0x87334` | `2.026` | `308,0` | Single Compute `(15,270,1)`, `161,2 KiB`, **`.cs: v197/s100/w32`** |
| `#5` | **`1,08`** | `0x87334` | `8.160` | `420,2` | Single Compute `(60,34,1)`, `56,9 KiB`, `.cs: v110/s56/lds18432/w32` |
| `#6` | **`1,06`** | `0x87334` | `8.120` | `337,0` | `ASYNC_GROUP(2 ev)` Compute (`max=(15,270,1)`, `48,4 KiB`, **`.cs: v149/s103/lds2048/w32`**) |
| `#7` | **`0,80`** | `0x87334` | `8.104` | `255,2` | Single Compute `(15,540,1)`, `35,6 KiB`, **`.cs: v150/s48/w32`** |
| `#8` | **`0,79`** | `0x87480` | `2.755` | `65,8` | `ASYNC_GROUP(176 ev)` Graphics **`GS` (`bary_emul`)** (`51,2 KiB`, `.gs:v30, .vs:v8, .ps:v167/w64`) |
| `#9` | **`0,79`** | `0x87334` | `8.144` | `250,7` | `ASYNC_GROUP(2 ev)` Compute (`max=(15,540,1)`, `34,4 KiB`, **`.cs: v160/s44/w32`**) |
| `#10` | **`0,76`** | `0x87470` | `448` | `257,7` | Single Compute `(20,45,1)`, `2,4 KiB`, `.cs: v95/s28/w32` |
| `#11` | **`0,62`** | `0x87524` | `24.944` | `531,8` | `ASYNC_GROUP(22 ev)` `DriverInternal` |
| `#12` | **`0,56`** | `0x87334` | `32.640` | `409,2` | Single Compute `(120,68,1)`, `7,1 KiB`, `.cs: v63/s52/lds1536/w32` |
| `#13` | **`0,54`** | `0x87334` | `2.049` | `114,9` | `ASYNC_GROUP(2 ev)` Compute (`max=(15,270,1)`, `68,4 KiB`, **`.cs: v216/s80/w32`**) |
| `#14` | **`0,54`** | `0x873a4` | `16.201` | `309,4` | Single `VsPs`, `10,9 KiB`, `.vs:v9/s28/w32, .ps:v41/s70/w64` |
| `#15` | **`0,39`** | `0x87378` | `2.048` | `189,5` | `ASYNC_GROUP(2 ev)` `VsPs` (`4,6 KiB`, `.vs:v6, .ps:v56`) |

*Nota sobre PSOs repetidos de malha:* os maiores somatórios individuais de `MeshCompute` somam **`2,19 ms`** (`196` ev, `v88`), **`1,84 ms`** (`452` ev, `v56`), **`1,80 ms`** (`199` ev, `v48`), **`1,39 ms`** (`78` ev, `v64`), **`1,25 ms`** (`152` ev, `v55`); e de `MeshDraw` `VsPs`, **`1,84 ms`** (`78` ev, `.ps:v122`), **`1,19 ms`** (`196` ev), **`1,00 ms`** (`24` ev). Em relação ao spill do **`Local(BAR)` (`513/256 MiB` no RMV)**: os `DriverInternal` e os passes de compute em `0x87334` atingem vazão normal sem estrangulamento generalizado nas waves, mas o **RMV + RGP juntos** apontam impacto indireto nos **`12,87 ms` de `WaitSem` externo/WDDM** + pressão de DMA/VRAM/RAM.

---

## 6. Ranking de alavancas por retorno esperado (RMV + RGP)

| Prioridade | Alavanca | Teto medido no Frame `4926` | Ganho realista estimado | Risco / Dependência |
|---:|---|---|---|---:|
| **1** | **Deserializar / agrupar `indirect_mesh_fallback`** (eliminar reciclagem no offset 0 entre draws consecutivos, subalocar/agrupar `N` `Convert` + `MeshCS` -> `1` barreira -> `N` `Draw` -> `1` `backbarrier`, permitindo sobreposição e maior ocupação no `MeshCS`) | `55,56 ms` (`23,29 ms` dead + `21,73 ms` `MeshCS` a ~`5%` occ) | **`~25–38 ms` (`+22% a +38%` FPS)** | Médio: exige provar ausência de hazard UAV/CBV entre draws do lote e não inflar VRAM dos chunks `Data` |
| **2** | **Cortar `WaitSem` WDDM (`12,87 ms`) + spill do `Local BAR` (`513/256 MiB`) + `CPU late` (`11,66 ms`)** (corrigir `2 × 4M DescriptorHeaps` quando pico é `< 1M`, `LEVELS_ON_DEMAND`, pool `< 64 KiB`, `WAIT_RESIDENT` / menos stalls de submissão) | `26,95 ms` gaps inter-CB + `483 MiB` `DescriptorHeaps` no BAR/RAM | **`~8–16 ms` (`+6% a +14%` FPS)** + menos RAM/VRAM e melhor *frame pacing* | Baixo–Médio: mexe em alocação/residência/descritores; precisa preservar estabilidade (ERR-018/ERR-031) |
| **3** | **Pressão de VGPR em `NativeCompute` (`#1 v256`, `#4 v197`, `#6–#13 v149–v216`) + `35` ELFs com `scratch > 0`** (passes adicionais DXIL/LLVM ou ajustes de tradutor mantendo `TRANSLATOR_VERSION`) | `28,80 ms` compute (subconjunto `v149+`) | **`~2–6 ms` (`+2% a +5%` FPS)** | Alto risco de regressão visual/hang; exige novo `shaders` pré-compilado se subir `TRANSLATOR_VERSION` |
| *Descartadas / Baixo teto* | Cortar **`GS` `bary_emul`** (`1,63 ms` totais = `1,1%`); `DriverInternal` clears (`5,91 ms` @ `~844 Mcyc/ms`); `MESH_FREE_MB=256` isolado (`#71`) | `1,63 ms` (`GS`) | `< 1%` | Sem retorno que justifique o risco |
