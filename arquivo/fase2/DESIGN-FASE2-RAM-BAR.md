# Design Arquitetural — Fase 2: `DescriptorHeap` no BAR (`256 MiB`) e Corte de `1,4–2,0 GiB` de RAM (RX 5600 XT)

> **ARQUIVO MORTO da Fase 2 (encerrada em `2026-12-05`).** Conclusões, estacionados e fatos medidos estão em [FASE2-ACHADOS.md](../../FASE2-ACHADOS.md); este arquivo guarda o contrato original e a Fase 0 offline (§6).
>
> **ATUALIZAÇÃO 2026-12-05 (Fase 0 offline do 2.2 e do §3.4): ambos ESTACIONADOS (teto < 5% do frame), sem bump do tradutor (`TRANSLATOR_VERSION` segue 8).** Ver §6. Não implementar sem fato novo.

> **Status:** Arquitetura aprovada em `2026-12-03` · **Revisado em `2026-12-04` pós-Fase 1** — pronto para implementação em 2 pacotes limpos (`Pacote 2.1`: corte de RAM + texturas parciais + telemetria de RAM/faults, zero bump de shader; `Pacote 2.2`: `DescriptorHeap` no BAR de `256 MiB`, `TRANSLATOR_VERSION = 8 → 9`).
> **Base de código:** `D:\victory-belobug` (branch `rdna1` @ `9dc769a` pós-encerramento da Fase 1 em `2026-12-04`, `crates/victory-gpu/src/` e `crates/victory-shader/src/`).
> **Objetivo:** Liberar **`~1,55–1,85 GiB` de DXGI Shared (`L0`)** e **`~1,4–2,0 GiB` reais de RAM física/commit** para estancar os `11.866` hard page faults no SSD SATA (`MapViewOfFile3` 100–500× mais lento → texturas brancas/cinzas), **e** trazer os `DescriptorHeap`s de volta do PCIe 3.0 para o BAR local de `256 MiB` (`512 → 196,5–204,5 MiB`).
> **Insumos (ler antes do 1º pacote):** [FASE1-ACHADOS.md](../../FASE1-ACHADOS.md) (base com pools ligados `VICTORY_TEXTURE_BLOCKS=1` + `VICTORY_STAGING_POOL=1`, invariantes §2, RAM medida §3: memória compartilhada da DXGI ~6 GB com ou sem pool, privado 17–18 GB, ~700 MB sem dono no boot) · [estrutural/raio-x-ram.md](../../estrutural/raio-x-ram.md) (mapa de bytes em RAM) · [estrutural/wpr-placar-city.md](../../estrutural/wpr-placar-city.md) (hard faults/disco) · [DESIGN-JANELAS-RAM.md](../../DESIGN-JANELAS-RAM.md) (janelas L0, F0–F3) · [DESIGN-MODULO-B-VMEM.md](../../DESIGN-MODULO-B-VMEM.md) (B0–B5: o que já falhou em RAM). O run de base da Fase 2 precisa logar privado, memória compartilhada e hard faults desde o início.

---

## 1. Restrições críticas verificadas no código (o que NÃO fazer e o que é obrigatório)

1. **NÃO usar `CreateReservedResource` + `UpdateTileMappings` em L0 para as janelas `4 MiB` (`~3,94 GB`):**
   * `inplace.rs:28–32` já provou neste mesmo PC/driver que `UpdateTileMappings` em heap L0 acessível por CPU causa **`device removed`**.
   * Mesmo `CUSTOM / L0 / NOT_AVAILABLE` perde `Map()` (`Shadow::data`), cria contenção de fila multi-thread em `Shadow::loose()` (`shadow.rs:5861–5935`) e é não-testado em `gfx1010`. Nunca usar pool `DEFAULT` (`L1`) porque roubaria `tex_quota` da Fase 1.
   * `B3` (`vmem` `SEC_COMMIT`) já foi descartado no `#134` pelos `87%` de buracos não mapeados nas janelas do pool.
2. **NÃO desligar `VICTORY_RAW_VIEWS` (`=0`):**
   * `VICTORY_PORT_CBV=1` (`emit/shader.rs:206–219`, `emit/lower.rs:7509`) depende de `raw_views()` para ler CBVs alinhados a 16 bytes via raw twin; e em AMD leitura raw através de descritor não-raw derruba o dispositivo (`emit/shader.rs:178–180`).
3. **Offset estático não-potência-de-2 NÃO cabe no BAR de `256 MiB`:**
   * Mesmo trocando `Bin::Or` por `Bin::Add` com um `RAW_TWINS` global compacto (`1.376.257`), Heap 1 + Heap 2 somam `4.427.780 × 64 B = 270,3 MiB > 256 MiB` BAR.
   * **Obrigatório:** passar **`(view_heap_limit, raw_offset)` por heap** via root constants (`USER_DATA` `b0` ou parâmetro dedicado no `SetDescriptorHeaps`).
4. **NÃO remover o espelho CPU `Shadow::data` de `Card`:**
   * `Card::before` (`shadow.rs:392`, `host.rs:4671`) guarda apenas **hashes de 128 bits** por peça de 64 KiB, não bytes inteiros. `word_runs`, `card_merge_relay` e `land_card` precisam dos bytes `held` em `Shadow::data`.
   * **O que É 100% seguro remover:** o recurso D3D12 `Card::staging: ID3D12Resource` (`523 MB` em DXGI `L0`), porque `VICTORY_SEND_OWN=1` (**padrão ligado**, `host/send.rs:25–28, 242`) já envia via `send::Memory`.
5. **Política de tamanho de arquivo (`cargo xtask policy`, teto `640 KiB`/arquivo) e censo de root DWORDs:**
   * `crates/victory-shader/src/emit/lower.rs` já está em **`623.001 B` (~`608,4 KiB` de `640 KiB`, folga de ~`31,6 KiB`)**. Qualquer helper novo do Pacote 2.2 em `victory-shader` **deve ir em módulo filho** (ex.: `emit/heap_bounds.rs`).
   * O censo de root DWORDs da Fase 1 ([FASE1-ACHADOS.md §2.5](../../FASE1-ACHADOS.md#2-invariantes-que-valem-para-a-fase-23-quebrar--crash-ou-regressão)) confirmou pior caso `VS+PS = 42`, `MS+PS = 37`, `CS = 50`: as 2 root constants `(view_heap_limit, raw_offset)` por heap cabem com folga (`≤ 54`).
6. **Fantasmas `< 10 MB` explicitamente fora de escopo:**
   * `memory.rs` (`"6 pages (0 MB)"` medidos), `upload.rs` (desprezível sem RT builder), `PLACED_TEXTURES` / `PLACED_RAW` (`< 2 MB`), `CardWork::fetched` (`~21 MB` buffer único).
7. **`residency::limited_host_ram()` exige `VICTORY_RESIDENCY=1` (desligado no bloco oficial):**
   * Em `residency.rs:116–122`, `limited_host_ram()` retorna `false` sem `VICTORY_RESIDENCY=1`, que **não** faz parte do bloco oficial de run. Os tetos da Fase 2.1 que dependem de RAM limitada (`≤ 32 GiB`) **devem** usar detecção de RAM física independente de `VICTORY_RESIDENCY` (ex.: `small_host_ram()`) ou serem aplicados como padrão direto, apertando ainda mais sob `shared_pressure::active()`.
8. **Preservar invariantes da Fase 1 no tradutor e nos pools:**
   * `track_read` (`emit/lower.rs:8002, 8051, 8084`) continua recebendo o `title_index` anterior ao `raw_twin` ([FASE1-ACHADOS.md §2.5](../../FASE1-ACHADOS.md#2-invariantes-que-valem-para-a-fase-23-quebrar--crash-ou-regressão)).
   * Manter a base com pools ligados (`VICTORY_TEXTURE_BLOCKS=1` + `VICTORY_STAGING_POOL=1`) no bloco oficial de run.
   * Não reviver ideias já descartadas: `B1` (`VICTORY_ALLOC_RING`, reprovado no `#132`) nem `B3`/`B4` (`#134`).

---

## 2. Hierarquia de locks (100% compatível com `arquivo/fase1/DESIGN-FASE1-VRAM.md §2`)

* **Nível 3 (`TEXTURES` / `PLACED_TEXTURES` / `LOOSE`):** `STAGING` (`texture.rs:135`) sempre adquirido fora de `Staging::last` (`texture.rs:1245`) e fora de qualquer lock `vram::*`.
* **Nível 5 (`HostHeap::kept` / `RETIRED[part]`):** `Staging::refresh_timed` segura `Staging::last` ao chamar `watch::writes` / `watch::title_memory_reading`, sem nunca adquirir `STAGING` ou `PLACED_TEXTURES` por dentro.
* **Nível 6 (FOLHAS — nunca adquirem locks acima e sempre fazem `drop` de `ID3D12Resource`/`Vec` FORA do lock):**
  * `shadow::PAGE_POOL` (`64 MiB`), `pool::STAGING`, `host::send::SPARE`, `host::SPARE`, caps de `RelayFetch`.
* `Shadow::merging` / `Shadow::before` / `Card::dirty` permanecem abaixo de `Host::submitted` e nunca cruzam para `LOOSE` ou `HostHeap`.

---

## 3. Especificação técnica — Pacote 2.1 (Corte de RAM + Texturas parciais, ZERO bump de shader)

### 3.1 Deletar `Card::staging` (`ID3D12Resource`) + espelho CPU esparso (`shadow.rs`, `host.rs`, `host/send.rs`)
* **Alvo:** `523 MB` em DXGI `shared` (`L0`) + `MakeResident`/`mapped()` no staging de `Card` + commit de páginas não tocadas.
* **Mudanças exatas:**
  1. Remover `Card::staging: ID3D12Resource` (`shadow.rs:120`, criação em `shadow.rs:5595–5616, 5817–5852, 5959–5987`). Rotear fallback `VICTORY_SEND_OWN=0` (`host.rs:4728, 4742`) pelo caminho `send::own()` (`host/send.rs:242`).
  2. Respaldar `Shadow::data` para buffers `Card` com um **espelho apenas-CPU esparso** via `VirtualAlloc(None, len, MEM_RESERVE, PAGE_NOACCESS)` + commit sob demanda por página de `64 KiB` (`MEM_COMMIT`, `PAGE_READWRITE`) na primeira escrita em `copy`/`placed_copy`/`card_merge` (mantendo bitmap de páginas commitadas; pular páginas nunca tocadas e pular buffers `WC_NO_BACK` que não passam por `word_runs`).
  3. **Segurança `relay`:** o endereço virtual base `self.data` permanece fixo durante toda a vida do `Shadow`, preservando `self.merging` (`RwLock`) e `send::take` sob `Host::submitted` sem race condition. Liberar via `VirtualFree(MEM_RELEASE)` no `Drop` do `Shadow`.
* **Economia esperada:** **`523 MiB` removidos de DXGI `shared` (`L0`)** + **`~200–350 MiB` de RAM física/commit** + fim de `MakeResident`/`mapped()` em staging de `Card`.

### 3.2 `SparseSnapshot` de `64 KiB` + `PAGE_POOL` (`64 MiB`) + `Shadow::copied` preguiçoso (`shadow.rs`)
* **Alvo:** `Shadow::POOL` (`512 MiB`, `shadow.rs:1358–1415`) + `Shadow::before` (`Vec::with_capacity(self.len)`, `shadow.rs:64, 3605–3607`) que respondem por grande parte dos `839 MB` em 79 blocos grandes do heap Rust.
* **Mudanças exatas:**
  1. Substituir `before: Mutex<Option<Vec<u8>>>` por `SparseSnapshot { pages: Vec<Option<Box<[u8; 65536]>>> }` (indexado por `offset / PIECE`), alimentado por `PAGE_POOL: Mutex<Vec<Box<[u8; 65536]>>>` limitado a **`64 MiB` (`1024 × 64 KiB`)** com `drop` fora do lock.
  2. Atualizar os 7 pontos de leitura (`Shadow::writing` `3632/3646/3655`, `find_all` `1846/1856`, `copy_back_with` `3721`, `relay_merge` `3800`, `merge_under_writes` `4081`, `placed_copy` `4741`, `land_back` `5108–5118`) — todos já iteram em `PIECE` de `64 KiB`. Em `wide_back` (`SNAPS`), emitir `(src, dst, len)` por página presente.
  3. Tornar `Shadow::copied: Mutex<Vec<u64>>` (`shadow.rs:3457`, hoje `vec![0; pages]` = `8 KiB` por janela de 4 MiB logo na criação) preguiçoso (`Vec::new()` até o primeiro toque, como `landings` em `shadow.rs:32`).
* **Economia esperada:** **`~350–450 MiB` de commit** (`~150–250 MiB` de RAM residente) + zero `NtAllocateVirtualMemory` grandes.

### 3.3 Tetos reais em `host/send.rs::SPARE`, `host.rs::SPARE` (`Scratch`) e `RelayFetch::buffer`
* **`host/send.rs::SPARE` (`host/send.rs:119–130, 154, 173`, `544 MiB` medidos):**
  * Reduzir `kept()` de `768 MiB` para **`128 MiB`** (**`64 MiB`** sob `small_host_ram()` — detecção de RAM `≤ 32 GiB` independente de `VICTORY_RESIDENCY=1` — ou sob `shared_pressure::active()`).
  * Trocar `.next_power_of_two()` (`l.154`, que desperdiça até 50% por buffer) por arredondamento em **múltiplos de `4 MiB`**.
* **`host.rs::SPARE` (`Scratch`, `host.rs:2110–2112, 2193–2200`, `266 MiB` medidos):**
  * Reduzir `SPARE_KEPT` sob `small_host_ram()` / padrão (`1 GiB → 128 MiB`) e `SPARE_MOST` (`128 MiB → 32 MiB`), sem depender de `VICTORY_RESIDENCY=1`, apertando ainda mais sob `shared_pressure::active()`.
* **`RelayFetch::buffer` (`host.rs:5188–5191`):**
  * Substituir crescimento monotônico (`total.next_multiple_of(16 MiB)`) por teto configurável (`32–64 MiB`) ou chunking com shrink quando ocioso.
* **Nota (lição F1 `#84` / [estrutural/raio-x-ram.md](../../estrutural/raio-x-ram.md)):** cortes só de *spares* podem ser reabsorvidos pelo working set do título; no Pacote 2.1 o peso real vem de `Card::staging` (`−523 MiB` L0) + `SparseSnapshot` (`−350–450 MiB` commit), enquanto o ganho direto de latência na GPU vem junto no Pacote 2.2 (`DescriptorHeap` no BAR).
* **Economia esperada:** **`~400–550 MiB` de DXGI `shared` (`L0`) / RAM**.

### 3.4 Detile/upload parcial por mip + cap de `STAGING` (`texture.rs`, `pool.rs`)
* **Desacoplado da Fase 1C `tiles.rs` (2B, estacionada na Fase 1):** o detile/upload parcial por mip vale para **todas** as texturas sem depender do 2B; manter a checagem de tiles apenas como guarda opcional quando `tiled` estiver presente:
  1. Reusar os spans exatos `(mip, slice)` já calculados em `Staging::held_levels` (`texture.rs`) a partir de `victory_formats::texture::Layout`:
     * `mip < tail`: `[slice_base + m.offset, slice_base + end)` (`end = slice_size` para `mip == 0`, senão `mips[mip - 1].offset`).
     * `mip >= tail`: `[slice_base, slice_base + alignment.min(slice_size))`.
  2. **Mascaramento opcional de mips desmapeados:** quando `tiled` estiver ativo, expor `tiles::Tiled::has_tiles(mip)` (`tiles.rs:603`) como `pub(crate)` e mascarar `0..tiled.first_shown()` (ou checar `tiled.has_tiles(mip)`) **antes** de ler (`copy_mapped`), hashear ou detilar.
  3. **Caminho write-watch (`texture.rs`):** intersectar páginas sujas de `watch::writes` com os spans `(mip, slice)` para gerar `dirty_mask`; `detile_masked` pula subrecursos limpos; `PreludeUpload::record` grava `CopyTextureRegion` **somente** para subrecursos sujos (ou todos em `first_upload`), respeitando `!tiled || tiled.has_tiles(mip)`.
  4. **Caminho hash / guarded-view (`texture.rs`):** substituir `hash: Option<Digest>` único (`texture.rs:98`) por `mip_hashes: Vec<Digest>` em `Last`; só detilar/subir mips cujo digest mudou. Chamar `keep_whole` apenas quando todos `first..mips` foram detilados.
  5. **Cap de `STAGING` (`texture.rs`) e `pool::staging_most()` (`pool.rs:58–68`):**
     * *Nota:* `pool::STAGING_KEPT = 2` (`128 MiB`, `pool.rs:58`) **já foi entregue na Fase 1 (`23b970f`)**. No lugar disso, revisar o teto de pico `pool::staging_most()` (`pool.rs:62–68`, hoje **`1 GiB`** via `VICTORY_STAGING_POOL_MB`, por exemplo reduzindo para `256–512 MiB` sob `small_host_ram()`).
     * Cap LRU de **`128 MiB`** no mapa `STAGING` (`texture.rs`) sob `small_host_ram()` / `shared_pressure::active()` (independente de `VICTORY_RESIDENCY=1`; evict de entradas com `Arc::strong_count == 1`, `drop` fora do lock).
     * Para `once` (`PICKING`) ou texturas grandes (`>= 16 MiB`), soltar o `Staging` logo após `PreludeUpload::record`, preservando apenas `HashMap<usize, Last>` leve (`mip_hashes` + `asked`) para pular re-uploads idênticos sem pinar buffers de 64 MiB em RAM.
* **Compactação leve em `HostHeap` (`descriptor/host.rs:162, 193`):**
  * Bitpack de `twins` (`Vec<AtomicBool>` → `Vec<AtomicU64>`, 8× menor) e `next.1` (`Vec<bool>` → bitset). *Economia menor (~1–2 MB), já que o Pacote 2.2 encolhe os heaps.*
  * *(Opcional pós-medição: `mimalloc` como `#[global_allocator]` apenas se a fragmentação do heap Rust continuar alta após `SparseSnapshot`.)*
* **Economia esperada:** **`~150–300 MiB` de RAM/L0** + redução direta de CPU em `detile`.

### 3.5 Telemetria incondicional de RAM privada e page faults no log padrão (Pacote 2.1)
* **Problema atual:** `process_private_mb()` (`vram/mod.rs:228–236`) só é emitido em `report_reads` (`vram/mod.rs:158–231`), que retorna cedo quando `VICTORY_READ_TRACK=0` (`!tracking()`, padrão de run).
* **Mudança:** mover/duplicar `process_private_mb`, `non_local_used_mb`, working set e contador de `PageFaultCount` (`GetProcessMemoryInfo`) para a linha periódica incondicional de 10 s do ledger (ou `shared_pressure`), garantindo medição desde o boot em todos os runs da Fase 2 sem precisar ligar o detector de leitura.

---

## 4. Especificação técnica — Pacote 2.2 (`DescriptorHeap` no BAR de `256 MiB`, `TRANSLATOR_VERSION = 9`)

### 4.1 Matemática exata do BAR na RX 5600 XT (`gfx1010`)
* `step = 32 B` (`descriptor/host.rs:1445`) × `2` (gêmeo interno `Internal` do driver AMD) = **`64 B/slot` em `Local (BAR)`**.
* `SLOT_STRIDES_BYTES` (`24 MiB` × 2 = `48 MiB`) está em `UPLOAD` (Host RAM), **não** no BAR.
* Pico real de `dynamic_slots` na cidade (`run-belobug-b01-r30-release.log`, `PORT_CBV=1`, `LATE_WAIT_LISTS=48`): **`69.886` slots/frame** (`~88k` vivos no ar).
* **Dimensionamento por heap (mantendo `raw_twins` e `VICTORY_PORT_CBV=1`):**
  * **Heap 1 (`title_count = 1.245.184`):** `1.245.184 + 131.072 (2^17) + 1 = 1.376.257` × 2 (twins) = **`2.752.514` slots → `168,00 MiB` no BAR**.
  * **Heap 2 (`title_count = 167.936`):** `167.936 + 65.536 (2^16) + 1 = 233.473` × 2 = **`466.946` slots → `28,50 MiB` no BAR** (ou `36,50 MiB` com `2^17`).
  * **Total no BAR:** **`196,50–204,50 MiB` dentro de `256 MiB` (`51,5–59,5 MiB` de folga)** — recupera **`~483 MiB`** do PCIe 3.0 / RAM L0!

### 4.2 Mudanças exatas em `victory-shader` e `victory-gpu`
1. **Módulo filho novo `crates/victory-shader/src/emit/heap_bounds.rs`** (não inchar `emit/lower.rs`, já em `623.001 B` / `640 KiB`):
   * Em vez de constantes globais fixas (`VIEW_LIMIT` e `RAW_VIEWS = 1 << 21` com `Bin::Or`), ler **`(view_heap_limit, raw_offset)`** de 2 dwords em root constants (no bloco `USER_DATA` `b0` / root parameter dedicado — cabe dentro do limite `≤ 54` confirmado pelo censo da Fase 1: pior caso `VS+PS = 42`, `MS+PS = 37`, `CS = 50`).
   * `raw_twin` (`emit/lower.rs:8102–8140`) passa a emitir `UMin(index, view_heap_limit)` + **`Bin::Add(clamped, raw_offset)`** (e `heap_handle_at` em `emit/shader.rs` usa o `view_heap_limit` dinâmico).
   * **Teste obrigatório:** garantir em teste unitário que `track_read` (`emit/read_track.rs`) continua recebendo o `title_index` pré-`raw_twin` após a troca de `Bin::Or` por `UMin + Bin::Add`.
   * Remover `debug_assert!(first.is_power_of_two())` (`emit/shader.rs:216`) quando modo dinâmico estiver ativo.
   * **`SLOT_STRIDES` / `READS_COUNT` (`emit/shader.rs:41–65`):** manter fixos em `1 << 21` (`24 MiB × 2 = 48 MiB` em `UPLOAD`, preservando `READS_COUNT = SLOT_STRIDES_COUNT` e evitando risco desnecessário neste pacote); o encolhimento por heap com clamp dinâmico (~`28 MiB` extra em L0) fica como otimização opcional posterior.
   * Incrementar **`TRANSLATOR_VERSION = 8 → 9`** (`crates/victory-shader/src/lib.rs:30`) e refletir no `host_settings()` de `shader_cache.rs:86–156`.
2. **`victory-gpu` (`descriptor/host.rs`, `draw.rs`, `pipeline/host.rs`):**
   * `HostHeap::new` (`descriptor/host.rs:1734–1855`) dimensiona cada heap pelo próprio `count + dynamic_for_heap(count) + 1` (× 2 se `raw_twins()`), guardando `self.null_slot` e `self.raw_offset` na instância do `HostHeap` (inclusive para fallback heaps de `2048` slots em `draw.rs`, eliminando qualquer risco de out-of-bounds).
   * `dynamic_slots` (`descriptor/host.rs:1719–1731`): `131.072` (`2^17`) para heaps grandes (`>= 512k`) e `65.536` (`2^16`) para heaps menores, com override via `VICTORY_DYNAMIC_SLOTS`.
   * Corrigir `draw.rs` para checar `n > heap.dynamic` em vez da constante fixa `DYNAMIC`, monitorando fragmentação `too_long` (`descriptor/host.rs:208`).
   * Em `SetDescriptorHeaps` (`draw.rs`, `compose.rs`, `host.rs`, `tiles.rs`, `pipeline/host.rs`), atualizar os 2 root constants `(null_slot, raw_offset)` do heap ativo.

---

## 5. Validação offline e runs de teste

### Bateria offline obrigatória (por pacote)
* `cargo check --workspace --all-targets --features diagnostics`
* `cargo test -p victory-shader --lib -- --test-threads=1` *(obrigatório no Pacote 2.2)*
* `cargo test -p victory-gpu --lib -- --test-threads=1`
* `cargo clippy --workspace --all-targets`
* `cargo xtask policy` *(garantir `< 640 KiB`/arquivo, especialmente `emit/lower.rs`)*
* `cargo build --release -p victory --features ab`

### Runs de validação do usuário
* **Pré-requisito de bloco em todos os runs:** manter a base pós-Fase 1 com pools ligados (`VICTORY_TEXTURE_BLOCKS=1` + `VICTORY_STAGING_POOL=1`, mesmo com `VICTORY_TEXTURE_POOL=0`).
* **Run Pacote 2.1 (sem recompilar shaders):** medir queda de DXGI `shared` (`~6,56 → ~5,0–5,5 GB`), private commit (`~16–18 → ~14,5–16 GB`, agora visível desde o boot no log padrão via §3.5), `PageFaultCount` e `MapViewOfFile3` (texturas brancas/cinzas).
* **Run Pacote 2.2 (`TRANSLATOR_VERSION = 9`):** rodar antes `victory.exe shaders <game dir>` com `VICTORY_CACHE_DIR`, `VICTORY_DISPLAY_MODE` e `VICTORY_PORT_CBV=1` (regra `ERR-030`); confirmar no RMV `Local (BAR)` ocupado em `~196–205 MiB` com **`0 MiB` de `DescriptorHeap` despejado em System RAM**, zero erros de `dynamic_slots` e `0 ERROR`.
* **Captura RGP/WPR (pendência da Fase 1 + fechamento da Fase 2):** fazer **1 captura RGP/WPR** num run da Fase 2 para fechar a pendência de `PagingFence` (`12,87 ms/frame`) da Fase 1 junto com os hard page faults (`11.866`) e a latência de `MapViewOfFile3` no WPR.

---

## 6. Fase 0 offline do Pacote 2.2 e do §3.4 (`2026-12-05`) — veredito: estacionados

**Base de medida:** `rdna1` @ `a1ce1f4`, HD 1280x720, frame ~188 ms (5,0–5,6 fps). Logs: `D:ictory-data
un-belobug-f0.log` e `run-belobug-f2-p21.log` (janelas de fps 5,0–5,6, n = 8–9 amostras por janela). RGP: `capture-boat-v8.rgp` (barco, antes do P2).

**Teste de 1 GiB (`#[ignore]`, não commitado; patch em `arquivo/fase2/patches/vram-commit-1gib-test.patch`):** `host.uav_buffer(1 GiB)` (DEFAULT, committed, residente) soma **+1026–1027 MiB** no `PagefileUsage` e +1033–1039 MiB no commit do sistema; WorkingSet +0–1,5 MiB. **VRAM comitada conta no privado, sem usar RAM física.** Só o tipo buffer committed foi medido. Consequência: levar os heaps para o BAR não reduz commit.

**GPU × CPU (frame de ~188 ms):** CPU de preparo na thread de envio 79–98 ms (41–53%); thread de envio esperando a fila de 48 listas 43–84 ms (23–45%); fila com lista nossa 69–78% do frame; ~90% da ociosidade da placa ocorre com a thread de envio trabalhando. Gargalo alternado; a fase 4 do f0 (9,5 mil draws) é presa na fila da placa. A fila ocupada é só teto da GPU: no RGP v8 a GPU executava waves em 57% do frame.

| Pacote | Teto (ms/frame · fps) | Fonte | Veredito |
|---|---|---|---|
| 2.2 (heaps no BAR) | 2–5 ms (1–3%) · +0,06 a +0,15 fps; limite duro sem cache 26 ms, não crível | conta sobre `RAIO-X-RGP-GPU.md` §3 (2,67 M waves, concorrência 161,8); ΔL ≈ 0,8 µs, cadeia 2 = **premissa, não medida** | estacionado |
| §3.4 (detile parcial) | ≤ 6,8 ms (≤ 3,6%) · +0,2 fps; realista < 2 ms | linhas `fps, ms/frame` (textures 5,3–6,8 ms de parede) e `texture refreshes per frame, all threads` (8,8–10,4 ms de tempo de thread) | estacionado |

**§3.4:** `Staging::refresh` roda no preparo da submissão (thread de envio + pool `wide_each`, `host.rs:9227/9235`); a thread própria (`texture/ahead.rs`, `UPLOAD_AHEAD`) está desligada. Os picos de 100–620 ms do p90 vêm de "title memory to hold still", não do detile.

**Lacuna:** nenhuma captura tem latência de `s_load` de descritor (o RGP não tem rastreio por instrução). Para reabrir o 2.2: um RGP com instruction timing num dos 10 shaders pesados (a opção se liga no Radeon Developer Panel, não no `capture-rdts.ps1`).
