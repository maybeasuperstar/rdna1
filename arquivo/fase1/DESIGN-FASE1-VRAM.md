> **ARQUIVO MORTO da Fase 1 (encerrada em `2026-12-04`).** Conclusões, invariantes e estacionados estão em [FASE1-ACHADOS.md](../../FASE1-ACHADOS.md); este arquivo só guarda o detalhe. Seções citadas como "§N" referem-se a este arquivo ou aos irmãos nesta pasta.

# Design Arquitetural — Fase 1: Fundação `vram/`, Ring Persistente e Texturas (RX 5600 XT)

> **Contrato congelado da Fase 1 (`vram/`, §1–§4).** Diário por pacote (`§5`), medições/logs de runs (`§6.1`–`§6.10`) e critérios do run de fechamento (`§7`) estão em **[HISTORICO-RUNS-FASE1.md](HISTORICO-RUNS-FASE1.md)**.
>
> **Fase 1 ENCERRADA em 2026-12-04 — ver §9 (base com pool ligado; próximo: Fase 2/RAM).**
>
> **Status (`2026-12-04`):** Pacote 1 (`5d4dda3`), 1b (`794807c`) e **Série 2A (`23b970f`) commitados** em `D:\victory-belobug` (`rdna1`, `crates/victory-gpu/src/`). "VRAM ≤ 97 %" **ainda aberto**: o detector de leitura por índice ([DESIGN-DETECTOR-LEITURA.md](DESIGN-DETECTOR-LEITURA.md)) está implementado offline e rodou 3 vezes em modo 1; até a etapa 2 não solta memória (com pool ligado: `Critical`, `used` 101–102 %), etapa 3 parqueada; 2B (`tiles.rs`) e `Twin` ocioso adiados.
> **Objetivo:** Estancar o despejo cego de VRAM pelo WDDM (`5,1–5,9 GB > ~5,0 GB`), zerar os `12,87 ms/frame` de `PagingFence` (`~227k MakeResident` / `~155k mapped()` / `~882 MiB` VRAM zumbi no KMD), eliminar reservas fantasmas (`~718 MiB` `targets_room_kept` + `~136–512 MiB` `card_room_kept`) e preparar `tex_pool`/`tiles.rs` sem conflito entre reguladores.

---

## 1. Restrições críticas verificadas no código (invariantes obrigatórias)

1. **`Evict()` em recurso presente em `HostHeap::kept` causa GPU page fault (`0x887A0006`):**
   * D3D12 não rastreia residência por slot de descritor bindless e `RELAY=2` mantém até 48 listas em voo.
   * **`SetResidencyPriority`** (`ID3D12Device1`) é 100% seguro em qualquer recurso (sem unmap de VA).
   * **`ID3D12Device::Evict()`** só é permitido após o portão de 3 passos: (a) removido de todos os `HostHeap::kept` (substituído por `neutral_for`/nulo), (b) `Arc::strong_count == 1 && references == 1`, (c) fence aposentado (`sub <= FINISHED`). Na reativação: `EnqueueMakeResident` + `queue.Wait` antes de re-expor em qualquer descriptor/lista.
2. **Alias direto `DepthStencil ↔ Twin` corrompe dados:**
   * `HostList::twin_copy` (`host.rs:7095–7101`) e `pass_plane` (`host.rs:7132`) acessam ambos simultaneamente.
   * Economia segura no lugar de alias: mover `Twin.through` (`resource.rs:528–550`) para o `frame_ring`, criar `Twin` **sob demanda** no primeiro uso UAV (`twin_use(..., unordered=true)`) em vez de eagerly em `hosted()` (`resource.rs:1697`), e liberar quando `behind == 0` e ocioso.
3. **Barreira whole-resource em `frame_ring`:**
   * `ResourceBarrier` transiciona o `ID3D12Resource` inteiro; `UNORDERED_ACCESS` e `INDIRECT_ARGUMENT` não decaem para `COMMON` no fim de `ExecuteCommandLists`, e `HostList`s são gravadas em paralelo.
   * O `frame_ring` deve ser dividido em **3 rings persistentes isolados por classe de estado** (`Data`, `Commands`, `CopyBetween`), com todo `HostList` que usar um ring retornando-o a `COMMON` em `HostList::close()`.
4. **Fontes ocultas de `PagingFence` fora de `mesh_scratch`:**
   * `HostList::take_batch_buffer` (`host.rs:1326`) e `HostList::between` (`host/place.rs:324`) ainda chamam `host.uav_buffer()` (com `not_resident()` + `mapped()` síncrono). Ambos entram no `frame_ring`.
5. **Causa raiz dos `10.359` uploads em mips não mapeados do `#102` (`tiles.rs`):**
   * `tiles::POOL` (heaps de `64 MiB`) não entrava na contabilidade física do `room()`; quando `room()` retornava `false`, `tiled.uploaded` (`tiles.rs:381–383`) recusava até tiles já livres em `tiles::POOL` (0 bytes novos de VRAM); e `PreludeUpload::record` (`texture.rs:892–920`) continuava gravando `CopyTextureRegion` em mips sem tiles.
6. **Índice reverso de slots para `tiles.rs` já existe (`custo zero` no `keep()`):**
   * `HostHeap::placed.slots_at(start)` (`descriptor/host.rs:229, 771`) + `levels_changed(memory)` (`descriptor/host.rs:301`) + `HostHeap::texture_views_remade()` (`descriptor/host.rs:2258–2299`) + `tiles::show_from` (`descriptor/host.rs:4495–4515`, `tiles.rs:653–683`) já reescrevem `MostDetailedMip`/`MipLevels`/`ResourceMinLODClamp`.

---

## 2. Hierarquia rígida de locks (ordem total livre de deadlock)

Nunca adquirir um lock de nível superior segurando um de nível inferior:

1. `Host::submitted` (`host.rs:44`) — submit / `sweep()` / `settle()` (`relay_worker` nunca adquire `submitted`).
2. `LINE` (`host.rs:2942`).
3. `TEXTURES` / `TARGETS_AT` / `PLACED_TEXTURES` (`resource.rs:1472, 1485, 3240`) e `LOOSE` (`shadow.rs:5850`; `LOOSE_MAKING` `5931` sempre fora de `LOOSE`).
4. `Resource.host.made` (`resource.rs:1225`) / `HostHeap::made` (`descriptor/host.rs`).
5. `MADE_LATE` (`descriptor.rs:1457`) / `FLIPS` / `NEW_PENDING` / `HostHeap::away` / `HostHeap::kept` / `RETIRED[part]`.
6. **FOLHAS (`vram/*` — nunca chamam D3D12 creation, `retire`, nem locks acima):**
   * `vram::budget` (estado atômico + mutex folha para refresh DXGI)
   * `vram::ledger` (**`AtomicU64` lock-free** por classe)
   * `vram::frame_ring` (mutex folha apenas para bump `head`/`tail` + fila de leases; fallback `uav_buffer_local` e `retire` sempre executados fora do lock)

---

## 3. Especificação dos módulos (`crates/victory-gpu/src/vram/`)

### 3.1 `vram/budget.rs` — Orçamento único e máquina de estados
* Dono exclusivo de `IDXGIAdapter3::QueryVideoMemoryInfo(LOCAL)` + `RegisterVideoMemoryBudgetChangeNotificationEvent` (usando `Host::adapter: Option<IDXGIAdapter3>`, `host.rs:59, 1101`).
* Amostrado 1×/frame (`present`/`sweep`) + refresh imediato quando o evento DXGI sinalizar queda de orçamento.
* Limiares e histerese (`VramState`):
  * `hard_cap = budget - (budget * 3 / 100)` (`budget - 3%`)
  * `soft_cap = budget * 92 / 100` (`92%`)
  * `Normal`: `< 90%`
  * `Tight`: entra `>= 92%`, sai `< 87%`
  * `Critical`: entra `>= hard_cap`, sai `< 92%`

### 3.2 `vram/ledger.rs` — Contabilidade física sem contagem dupla
* Contadores `AtomicU64` medindo **apenas bytes físicos reais** (`GetResourceAllocationInfo` ou tamanho do `ID3D12Heap`):
  * `Targets`: RT + DS + UAV + `Twin` (`resource.rs:363, 457`). Sem reserva fantasma; cota informativa `~1,5 GiB` (nunca bloqueia criação de RT).
  * `FrameBuffers`: `Shadow::card` + `CARD_BYTES[1]` (before-twin) + `WINDOW_CARD_BYTES` + `BY_ADDRESS_CARD_BYTES` (`shadow.rs:260, 273, 551`).
  * `Scratch`: `frame_ring` fixo (`~160 MiB`) + buffers de overflow temporários (creditados no `Drop` em `bury()`).
  * `CommittedTex`: texturas `fills` não-pooled e não-tiled (`GetResourceAllocationInfo.SizeInBytes`).
  * `TexPoolHeaps`: `blocos × 16 MiB` (`PoolHeld` apenas submétrica interna, nunca somada).
  * `TilePoolHeaps`: `heaps × 64 MiB` (`STATS[3]`; `TiledGiven` `STATS[2]` apenas submétrica interna, nunca somada).
* `TotalTexVram = CommittedTex + TexPoolHeaps + TilePoolHeaps`.
* Auto-calibração do overhead do driver (PSOs, command buffers, alinhamento):
  * `driver_slack = (dxgi_local_used.saturating_sub(ledger_total)).min(512 MiB)`.
  * **Desvio aprovado (`2026-12-04`, revisão do run 2A.2):** teto **512 MiB → 1,5 GiB**. Dado: `used − ledger` sem dono ficou estável em **1.047–1.156 MB** nos runs `fase2a`, `2a1` e `2a2` (zumbis refutados: vivos ≈ 0 MB), contra 157→524 MB no run sem pool. Sem dono plano nesses ~1,13 GB, o teto de 512 MB escondia ~2/3 dele de `tex_quota`.
* Cota dinâmica de texturas:
  * `tex_quota = hard_cap.saturating_sub(Targets + FrameBuffers + Scratch + driver_slack)`.

### 3.3 Matriz de substituição dos 8 reguladores antigos
| Regulador antigo | Ação |
|---|---|
| `resource::targets_room_kept()` (`resource.rs:1836–1876`) + `VICTORY_TARGETS_SETTLE` | **DELETAR** (substituído por `Targets` real + `hard_cap`) |
| `shadow::card_room_kept()` (`shadow.rs:336–347`) | **DELETAR** (substituído por cota `FrameBuffers`) |
| `resource::room()` (`resource.rs:1778–1814`) | **SUBSTITUIR** por `vram::budget::admit_texture(bytes)` (`TotalTexVram + bytes <= tex_quota && total + bytes < hard_cap`) |
| `shadow::card_room_for()` (`shadow.rs:450–523`) | **UNIFICAR** em `vram::budget::admit(VramClass::FrameBuffers, size)` mantendo teto por classe |
| `resource::over_cap()` (`resource.rs:1306–1329`) | **SUBSTITUIR** por `VramState` com histerese (`Normal`/`Tight`/`Critical`), piso `512 px` antes de `Critical` |
| `host::vram_keep()` (`host.rs:168–183`) + `resource::let_go_idle()` (`resource.rs:2278–2400`) | **UNIFICAR** limiares em `VramState` + excesso sobre `tex_quota` |
| `pool::spares()` (`pool.rs:71–76`) | **UNIFICAR** em `VramState::Normal` |
| `host::shared_pressure` local (`VRAM_PRESSURED`/`VRAM_HIGH`) | **MOVER** sinais de VRAM local para `vram::budget`; manter apenas RAM/non-local em `shared_pressure` |

### 3.4 `vram/residency.rs` — Prioridade e `Evict()` seguro
* Cast opcional `Host::device.cast::<ID3D12Device1>()` na criação de recursos VRAM:
  * `Targets` → `D3D12_RESIDENCY_PRIORITY_HIGH` (`0xA0000000`)
  * `FrameBuffers`, `Scratch`, `HotTextures` → `D3D12_RESIDENCY_PRIORITY_NORMAL` (`0x78000000`)
  * `ColdTextures` → `D3D12_RESIDENCY_PRIORITY_LOW` (`0x50000000`)
* `Evict()`/`EnqueueMakeResident` apenas para recursos que passem pelo portão de 3 passos (§1.1).

### 3.5 `vram/frame_ring.rs` — Ring persistente por classe de estado (Fase 1A)
* **3 buffers persistentes** (`DEFAULT`, `ALLOW_UNORDERED_ACCESS`, `CREATE_NOT_ZEROED`, inicial `COMMON`, sem `not_resident`/`mapped()` após criação, contabilizados 1× em `ledger::Scratch`):
  * **`Data` (`128 MiB`, alinhamento 256 B):** `mesh_scratch` direto e indireto (`ScratchPool::Data`).
  * **`Commands` (`16 MiB`, alinhamento 256 B / 4 B):** `mesh_scratch` (`ScratchPool::Commands`), `HostList::indirect_scratch`, `HostList::batch_place` (`take_batch_buffer`, `host.rs:1326`).
  * **`CopyBetween` (`16 MiB`, alinhamento 256 B):** `HostList::between` (`host/place.rs:324`) e `Twin.through` (`resource.rs:528–550`).
* **Reciclagem por fence (zero stall de CPU, zero `bury_lag`):**
  1. Em `HostList`: `frame_ring::alloc(class, bytes, align)` faz bump de `tail` e guarda `RingLease` na lista.
  2. Em `HostList::close()`: se a lista usou algum ring, emite barreira retornando-o a `COMMON` (como `indirect_common` / `batches_common`).
  3. Em `Host::submit` (`late=true/false`): `frame_ring::stamp(leases, *submitted)` carimba o valor do fence nos leases. Listas resetadas sem submissão soltam seus leases imediatamente.
  4. Em `relay_worker` (logo após `host.fence.GetCompletedValue()` / `bury(last)`), caminho síncrono de `Host::submit` e `Host::sweep()`: `frame_ring::reclaim(completed)` avança `head` sobre todos os leases concluídos contíguos.
* **Overflow:** nunca bloqueia gravação; aloca `uav_buffer_local(size)` fora do lock, debita em `ledger::Scratch`, anexa à lista via `keep()` e credita no `Drop` em `bury()`.

### 3.6 `vram/tex_pool.rs` + `tiles.rs` dinâmico (Fase 1C)
* **Pool compacto para `8.554` texturas `≤ 64 KiB` (`tex_pool.rs`):**
  * Blocos de **`16 MiB`**, `SPARE_KEPT = 1`, `ahead = 0` (ou `1`), `ALLOW_ONLY_NON_RT_DS_TEXTURES | CREATE_NOT_ZEROED`, 1× `resident()+mapped()` por bloco de `16 MiB`.
  * Substituir `REST = 2500 ms` por fence (`freed_sub <= host::submissions().1`). Manter `Ripe` + `show_new_later()` obrigatórios (mitigação da corrida bindless de 25/11).
  * Elegibilidade `4 KiB`: `fills(desc)`, `TEXTURE2D`, `SampleDesc.Count == 1`, sem RT/DS/UAV, `clear_value.is_none()`, não-XOR, e validação estrita `GetResourceAllocationInfo(Alignment=4096)` retornando `SizeInBytes <= 65536 && Alignment == 4096`. Gate `VICTORY_TEX_POOL_4K` para validação isolada na `gfx1010` (histórico de 25/11 em 2 BC multi-mip).
* **`tiles.rs` corrigido + desmapeamento dinâmico de mip 0/1:**
  * Contabilizar `TilePoolHeaps` (`STATS[3]`) no `ledger`; permitir `give_locked` quando `free_tiles >= needed` mesmo com `room == false`; pular `CopyTextureRegion` em `PreludeUpload::record` quando `!tiled.has_tiles(mip)` e não reenfileirar `staging.waiting` sem sala/tiles livres.
  * Protocolo de desmapeamento sob `Tight`/`Critical`:
    1. Elevar `Tiled::shown` (`tiles.rs:266`) → chamar `descriptor::host::levels_changed(memory)` → `HostHeap::texture_views_remade()` reescreve slots via `placed.slots_at(start)` e `tiles::show_from` (`MostDetailedMip`).
    2. Carimbar `sub = host::submissions().0` e aguardar `host::submissions().1 >= sub`.
    3. Executar `UpdateTileMappings(..., D3D12_TILE_RANGE_FLAG_NULL)` nos mips descartados e devolver os tiles via `give_back` (`tiles.rs:217`).

---

## 4. Plano de execução em 2 pacotes e verificação

### Pacote 1 — Fundação 1B + Ring 1A + `Twin` sob demanda
* Criar `crates/victory-gpu/src/vram/{mod,budget,ledger,residency,frame_ring}.rs` (módulos novos respeitando teto `640 KiB`/arquivo de `cargo xtask policy`).
* Unificar os 8 reguladores em `resource.rs`, `shadow.rs`, `host.rs`, `host/shared_pressure.rs`, `pool.rs`.
* Migrar `mesh_scratch.rs`, `indirect.rs`, `host.rs` (`indirect_scratch`, `batch_place`), `host/place.rs` (`between`) e `Twin.through` para `vram::frame_ring`.
* Tornar criação de `Twin` preguiçosa (`twin_use(..., unordered=true)`) com liberação quando ocioso.
* **Validação offline obrigatória:**
  * `cargo check --workspace --all-targets --features diagnostics`
  * `cargo test -p victory-gpu --lib -- --test-threads=1`
  * `cargo clippy --workspace --all-targets`
  * `cargo xtask policy`
  * `cargo build --release -p victory --features ab`
* **1º run do usuário:** verificar zeramento de `PagingFence`/churn de chunks, eliminação de `texture_room_mb=0` fantasma, VRAM estabilizada `<= 92–97%` sem despejo WDDM e zero regressão visual.

### Pacote 2 — Texturas 1C (`tex_pool` + `tiles.rs` dinâmico)
* Implementar `vram/tex_pool.rs` (`16 MiB` + `VICTORY_TEX_POOL_4K`) e correção/desmapeamento dinâmico em `tiles.rs` + `texture.rs`, ambos plugados ao `vram/ledger.rs`.
* Mesma bateria offline + **2º run do usuário** validando `tex_pool` (`64 KiB` vs `4 KiB`) e `tiles.rs` dinâmico sobre a base já estável do Pacote 1.

---

## 5. Estado atual e mapa do histórico ([HISTORICO-RUNS-FASE1.md](HISTORICO-RUNS-FASE1.md))

* **Código (`D:\victory-belobug`, `rdna1` @ `23b970f`):** Pacotes 1 (`5d4dda3`), 1b (`794807c`) e Série 2A (`23b970f`: pool ≤ 64 KiB + `VICTORY_STAGING_POOL`, `zombies.rs`, medição A, `driver_slack` 1,5 GiB) commitados e verdes (513 testes `victory-gpu`, 0 avisos `clippy`, `xtask policy` 307 arquivos). Desligados por padrão: `VICTORY_QUOTA_FLOORS`, `VICTORY_KEPT_CLEAN`, `VICTORY_POOL_DRAIN`, `VICTORY_POOL_SMALL`. *(`VICTORY_TEXTURE_POOL=0` desliga os dois pools sem as chaves novas.)*
* **Conclusões medidas:** `MakeResident` **−80 %** (440k/114 s → ~32k/15 s); com `VICTORY_QUOTA_FLOORS=1`, `used` caiu **114 → 96 %** do budget (máx. 98,1 %, 21 % `Critical`), **sem ganho de FPS** (`5,27 vs 5,32 fps` em janela comparável — VRAM não limita FPS) e com mais textura branca; zumbis ≈ 0 MB; `kept` prende **10.186 texturas (872 MB)** **100 % lidas só por índice** (`never`); **137/139 `Twin`s** ociosos > 100 frames (~112 MB); **2B (`tiles.rs`)** e **`Twin` ocioso** pendentes após o detector ([DESIGN-DETECTOR-LEITURA.md](DESIGN-DETECTOR-LEITURA.md)).

| Seção (`HISTORICO-RUNS-FASE1.md`) | O que prova / números-chave | Quando ler |
|---|---|---|
| [§5](HISTORICO-RUNS-FASE1.md#5-estado-da-implementação-2026-12-04) | Detalhe de 1/1b/2A–2A.4, flags e adiados (`Twin`, 2B) | Ao mexer em `vram/`, `pool.rs`, `data_slots` ou `VICTORY_*` |
| [§6.1](HISTORICO-RUNS-FASE1.md#61-1º-run-run-belobug-fase1-vramlog-pacote-1) | 1º run: anel `Data` 128 MiB teve 71 % de recusa; reservas zeradas | Ao ajustar `frame_ring::Data` ou `release_on_landing` |
| [§6.2](HISTORICO-RUNS-FASE1.md#62-run-ab-run-belobug-fase1b-slots-ablog-victory_ab60victory_data_slots) | A/B: `Data` slots cortam Scratch (623→258 MB) e `Critical` (21/23→3/21) | Ao avaliar `VICTORY_DATA_SLOTS` ou surto de texturas |
| [§6.3](HISTORICO-RUNS-FASE1.md#63-origens-das-esperas-de-makeresidentmapped-fim-do-run-ab) | Origens de 301k `MakeResident` (98,8 s): ~82 % textura/staging + budgets | Ao otimizar `MakeResident`/`mapped()` ou `TEXTURE_POOL` |
| [§6.4](HISTORICO-RUNS-FASE1.md#64-run-de-fechamento-run-belobug-fase1c-fixolog-pacote-1b-modo-fixo-21-min-02320253) | Fechamento 1b: 0 `Critical`, `used` ≤ 94,2 %, 137/139 `Twin` ociosos | Ao retomar `Twin` ocioso ou revisar baseline sem pool |
| [§6.5](HISTORICO-RUNS-FASE1.md#65-run-fase2a-pool-run-belobug-fase2a-poollog-2a-245-min-11521216) | 2A: `MakeResident` 440k→75k; bloco parcial preso 1,8 GB; `Critical` 16 min | Ao mexer em `pool.rs` ou `let_go_idle` |
| [§6.6](HISTORICO-RUNS-FASE1.md#66-run-fase2a1-pool-2-run-belobug-fase2a1-pool-2log-2a1-11-min-12541305-janela-fechada-pelo-usuário) | 2A.1: pool ≤ 64 KiB = LRU 1,4 GB; `unaccounted` ~1,12–1,16 GB | Ao mexer no gate ≤ 64 KiB ou `host.rs` aliasing |
| [§6.7](HISTORICO-RUNS-FASE1.md#67-run-fase2a2-pool-run-belobug-fase2a2-poollog-2a2-11-min-13231334-janela-fechada-pelo-usuário) | 2A.2: zumbis ≈ 0 MB; `kept` 1,28–1,79 GB; dreno = 5,25 GB churn | Antes de religar `VICTORY_POOL_DRAIN` ou mudar `zombies.rs` |
| [§6.8](HISTORICO-RUNS-FASE1.md#68-run-fase2a3-kept-run-belobug-fase2a3-keptlog-2a3-95-min-14131422-janela-fechada-pelo-usuário) | 2A.3: `idle_held_visible=0` (regra 240f vazia); `blind` 0,93–1,72 GB | Ao mexer em `HostHeap::clean_slots` ou `CLEANED_EPOCH` |
| [§6.9](HISTORICO-RUNS-FASE1.md#69-run-fase2a4-run-belobug-fase2a4log-2a4-com-victory_quota_floors1-55-min-14401445-janela-fechada-pelo-usuário) | 2A.4: `kept` 872 MB é 100 % `never` (só índice); piso dá textura branca | Ao ligar `VICTORY_QUOTA_FLOORS` ou integrar detector |
| [§6.10](HISTORICO-RUNS-FASE1.md#610-comparação-2a3-sem-piso--2a4-victory_quota_floors1--janela-do-mundo-2026-12-04-leitura-dos-logs-por-subagente) | 2A.3 × 2A.4: `used` 114→96 %, `5,27 vs 5,32 fps` (VRAM não limita FPS) | Ao avaliar impacto de FPS da cota de VRAM |
| [§7](HISTORICO-RUNS-FASE1.md#7-run-de-fechamento-do-pacote-1-modo-fixo-sem-victory_ab--executado-ver-64) | Critérios originais do run de fechamento do Pacote 1 | Para conferir metas originais de `scratch_mb` e esperas |

---

## 8. Estouro na carga e LOW guiado pelo detector (`2026-12-04`, implementado offline, aguarda 1 run)

**Estouro na carga (causa):** `Sample.used` (DXGI) é amostrado 1×/frame e os portões não somavam o que já fora admitido depois. Pior: `driver_slack = used − ledger_agora` encolhia a cada bloco admitido e **alargava `tex_quota` na mesma medida** (cota nunca fechava), e o `ledger` lia `pool::blocks_bytes()` por `try_lock` (sob o lock do pool devolvia a contagem antiga). O pool foi de 39 para 80 blocos em ~30 s, `Normal → Critical` no mesmo frame.
**Correção:** `Sample.ledger` = total do ledger no instante da amostra; `used_efetivo = used_amostra + max(0, ledger_agora − ledger_na_amostra)` (`budget::effective_used`/`Sample::pending`) em `admit_texture`, `admit_hot_texture`, `admit_frame_buffer` e `pool::room_for_block`; o estado efetivo é o pior entre o da amostra e o que o `used` efetivo dá (`budget::gate`); `driver_slack` usa o ledger **da amostra**; `pool::blocks_bytes()` lê um atômico espelho (`Pool::sync`). Telemetria (linha `card memory ledger`): `admissions_refused_by_pending`, `pending_mb_max`. Teste: `admissions_without_a_new_sample_stop_at_the_soft_cap`.

**LOW (§3.4), `VICTORY_READ_LOW=1`, padrão desligado** (`vram/low.rs`, `vram/residency.rs::set_many`): `SetResidencyPriority(LOW)` em lote, só no sweep (`resource::let_go_idle`, depois de soltar o lock da tabela; nunca no relay), só em `Tight`/`Critical`. Placed: vale para o HEAP — bloco do pool só é LOW se todas as peças seguradas forem `gpu_cold` (livres/em repouso não contam; bloco vazio não entra); committed: por recurso; tiled/Targets/Twins nunca. Candidata = textura ociosa só segurada por slots (`kept`) com todos os slots frios pelo cartão (`by_card`, ≥ `VICTORY_READ_COLD_S`, 30 s) e sem espera. Volta a NORMAL quando um slot recebe bandeira, quando a textura/bloco deixa de ser fria, quando o estado volta a `Normal` ou a chave desliga (fase A/B). Teto `VICTORY_READ_LOW_MAX_MB` (1024), mais frios primeiro; nada de LOW novo com `shared_pressure::critical()`. **Sem `Evict()`** e sem neutralizar (Invariante 1).
**A/B no mesmo run:** `VICTORY_AB=60,VICTORY_READ_LOW` (a chave listada deixa de ler a variável própria; a fase 0 é desligada). Cada virada loga `residency LOW (VICTORY_READ_LOW) active/inactive`.
**Telemetria (linha `texture reads`):** `low_on`, `low_resources`/`low_mb`, `low_blocks`/`low_blocks_mb`, `low_made`, `low_back_to_normal`, `low_then_read` (bandeira depois do LOW = falso frio), `low_refused_by_ceiling`, `set_priority_us`/`_max_us`/`_calls`/`_objects`, `non_local_used_mb`, `process_private_mb`.
**Limite conhecido:** textura lida só por PS "só-discard" (buraco A, 196 PS) não gera bandeira: pode parecer fria e `low_then_read` não a conta.

## 9. Encerramento da Fase 1 (`2026-12-04`)
- **Base: pool de texturas/staging LIGADO** (`VICTORY_TEXTURE_BLOCKS=1`, `VICTORY_STAGING_POOL=1`). A RAM extra do pool é pequena (staging ~128 MB; memória compartilhada da DXGI em cena +0,1 a +0,14 GB contra o run sem pool), abaixo do limiar de ~1 GB; o privado do processo não foi registrado nos runs sem pool, então essa parte da comparação não existe.
- **Meta "VRAM ≤ 97 %" não atingida** com o pool ligado: a carga do mundo entra em `Critical` e fica (`used` ~96–98 %). O salto vem de targets e frame buffers (sem portão), não só do pool; o `used` efetivo não disparou. VRAM em `Critical` não limitou o fps nas medições anteriores.
- **Fila `hot`, etapa 3 e LOW: sem ganho mensurável**; ficam desligados (`READ_LOW` custou ~85 ms num lote de `SetResidencyPriority`). Commit `ed26306` (detector) e o commit de encerramento (used efetivo + `READ_LOW`), todas as chaves desligadas.
- **Próximo:** Fase 2 (RAM: privado do processo ~17–18 GB, zona do #126).
