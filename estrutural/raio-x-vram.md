# Raio-X de VRAM e residência — VIctory `rdna1` (RX 5600 XT, 6 GB)

Todas as referências são `crates/victory-gpu/src/<arquivo>:<linha>` em `D:\victory-belobug`. Números de RMV vêm de `D:\projeto-contexto\RAIO-X-RMV-VRAM.md` (snapshot "boat"). Nada foi executado; é leitura de código.

## 0. Modelo mental (o que torna este problema diferente)

O título (Xbox) vive em memória própria (VirtualAlloc). Ele cria recursos "em endereço" (`resource.rs:3152` `create_at_address`: endereço GPU = endereço CPU). A camada mantém, para cada recurso do título:
- **Texturas que o título preenche** (`fills()`, `resource.rs:1587`: sem flag RT/DS/UAV): a cópia "de verdade" fica na RAM do título, em layout tiled de console. A cópia de host na VRAM é descartável e refeita (detile na CPU para staging UPLOAD em `texture.rs:1224-1455`, depois `CopyTextureRegion` no prelude da lista, `texture.rs:889-1113`).
- **Texturas RT/DS/UAV**: só existem no host. Não há cópia de reserva (`resource.rs:1587` comentário).
- **Buffers do título**: shadow em RAM L0 (`shadow.rs:1-15`, `host.rs:10429` `shared_buffer` = CUSTOM/WRITE_BACK/L0) e, se grande, um "lado da placa" em VRAM (`shadow.rs:377-392`, `508`).

Logo: "textura fria em sysmem" já existe de fato (é a RAM do título). O que falta é gerência de VRAM, não de dados.

## 1. Inventário de alocações D3D12

| Classe | Heap / tipo | Onde | Tamanho / pooling | Dono e vida | Crítica p/ VRAM? |
|---|---|---|---|---|---|
| Texturas do título (`fills`) | DEFAULT; **committed** (base atual) ou **placed** em heaps de 64 MiB se o pool está ligado | `resource.rs:2687-2790`, `pool.rs:647-700` (`BLOCK=64 MiB`, `pool.rs:30`) | Base roda com `VICTORY_TEXTURE_POOL=0` (AGENTS.md:103; DIARIO #~213), então cada textura é um committed com `CREATE_NOT_RESIDENT` + `MakeResident` + espera de mapeamento (`host.rs:240`, `263`, `341`) | `Resource.host.made` por textura; solta por `let_go_idle` (`resource.rs:2277`) ou quando o título libera | Parte: só as amostradas no frame |
| Texturas "levels on demand" | `CreateReservedResource` + pool de heaps 64 MiB, tile de 64 KiB | `tiles.rs:1-60`, `174`, `994`; chave `VICTORY_LEVELS_ON_DEMAND=1` | **Desligado por padrão** (`tiles.rs:75-80`); nunca medido no belobug (grep em ROADMAP/DIARIO: zero resultado) | `tiles::POOL` (`tiles.rs:131`) | Sim, é a ferramenta certa, mas inativa |
| Render targets / DS / UAV-textures | DEFAULT committed, com clear value, 1:1 com o recurso do título | `resource.rs:2687-2790` (committed em `2770-2790`) | RMV: RT 841 MB, DS 186 MB, UAV 566 MB; o contador `targets` do código é "tudo que não é `fills`" (`resource.rs:1845`) | Vida = vida do recurso do título; **nunca** evictados (`let_go_idle` só toca `fills`, `resource.rs:2319`) | **Sim, tier 1** |
| Gêmeos de profundidade ("depth twins") | DEFAULT committed, R32/R16/R8 UAV, mesmo tamanho/mips da DS | `resource.rs:457-640` | Um gêmeo colorido por DS que o título usa como DS+UAV; mais um "plane twin" se há stencil, mais buffer de passagem (`uav_buffer`, `resource.rs:546`). Ligado por padrão (`VICTORY_DEPTH_TWINS`, `resource.rs:483`) | Junto da DS | Sim, mas é **duplicata** da DS |
| Cópia da placa de buffers do título | DEFAULT UAV buffer (`uav_buffer`, `host.rs:10573`) | `shadow.rs:508`, `634` | Mín 16 MiB, teto **512 MiB** em placas ≤ 12 GiB (`shadow.rs:224-257`, teste `6075-6102`); mais "before twin" de mesmo tamanho para os escritos por shader (`shadow.rs:120-130`, `CARD_BYTES[1]`) | `Shadow.card` | **Sim**: o skinning foi de 50,5 para 4,5 ms com isso (`shadow.rs:168-175`) |
| Scratch de mesh-as-compute | DEFAULT UAV committed; chunks 4 MiB..64 MiB (dados) e 256 KiB (comandos) | `mesh_scratch.rs:36-60`, `95-139`, `host/local.rs:55-110` | `FREE_CHUNKS` global (cap `VICTORY_MESH_FREE_MB`, `mesh_scratch.rs:151-160`), mas cada `HostList` mantém seus próprios chunks até o reset (`mesh_scratch.rs:14-17`, `264-275`); RMV: ~120 `CreateCommittedResource`/s, 556 MiB estável | Lista; devolvido no reset; excedente via `retire` | Sim durante o frame; o volume é excessivo |
| Buffers de indirect args / lotes | DEFAULT UAV | `host.rs:1317-1328` (`SPARE_BATCH_MAX=64`), `host.rs:7686-7710` (`indirect_scratch`, dobra de tamanho por lista, mín 64 KiB) | Por lista; lotes em pool global | Lista | Sim, pequeno |
| Staging de textura (upload) | UPLOAD, mapeado; pool de blocos 64 MiB | `pool.rs:391-420`, `texture.rs:959`, `1911` | RAM do sistema (não conta no DXGI local) | Piece devolvida quando a última lista que a nomeia reseta | Não (RAM) |
| Shadows de buffers/janelas | CUSTOM L0 WRITE_BACK | `host.rs:10429`, `shadow.rs:391`, `555` | RMV: Host 4,6 GB bound | `Shadow`/janelas, `let_go_idle` (`shadow.rs`, `host.rs:578`) | Não (RAM) |
| Heaps de descritores shader-visible | `CreateDescriptorHeap` (driver decide pool) | `descriptor/host.rs:1583-1660`, tamanho `2*RAW_TWINS = 4.194.304` (`1549-1560`, `1706`) | 128 MiB cada x 2 heaps vivos + 2 "Internal" gêmeos = 483 MiB que vão para RAM porque o BAR tem 256 MiB (RMV §1) | Um por heap do título (`descriptor.rs:97`), criado tarde | Descritores: leitura PCIe por sample (ver 2.5) |
| Pipelines (PSO) | driver | RMV: 3679 PSOs, 255 MiB em pools, 133 MiB livres dentro dos pools | driver | Biblioteca de pipelines (`pipeline::trim_library`, `host.rs:581`) | Não controlável hoje |
| Alocadores de comandos / GpuEvent | driver | RMV: 1316 x 64 KiB = 82 MiB de folga | Um alocador por `HostList` | Lista | Pequeno |
| Buffers RAM "mapped card" (GPU_UPLOAD) | `D3D12_HEAP_TYPE_GPU_UPLOAD` | `host.rs:10491-10530` | Indisponível: sem ReBAR (`mapped_card_memory` retorna false) | — | — |

Observação: só existe uma família de heaps "placed" ativa (blocos de textura, desligados na base) e outra "reserved" (tiles, desligada). Todo o resto é `CreateCommittedResource`, que no WDDM significa 1 chamada de kernel por recurso, folga de alinhamento de 64 KiB e paginação individual.

## 2. Como o orçamento é calculado e imposto

### 2.1 Fonte
`Host::video_memory()` (`host.rs:10351`) chama `QueryVideoMemoryInfo` LOCAL e NON_LOCAL a cada consulta (`host.rs:10384-10391`), devolvendo `[budget, usage, shared_budget, shared_usage]`. `video_memory_groups` (`host.rs:~10400`) loga "the layer reserves none": **não há `SetVideoMemoryReservation`, nem `RegisterVideoMemoryBudgetChangeNotification`, nem `SetResidencyPriority`, nem `Evict`/`EnqueueMakeResident`** (grep em todo o crate: só aparecem `MakeResident` em `host.rs:348` e um uso de benchmark em `indirect.rs:1954-1961`). Residência é "criar NOT_RESIDENT, `MakeResident`, depois esperar uma cópia numa fila própria" (`host.rs:263-340`) — o oposto de gerência: é só a espera do paging fence do VidMm, 130k esperas e +336/s segundo o RMV §5.

### 2.2 Quem impõe: oito reguladores independentes, todos acionados por `sweep()` (1x/s, `host.rs:539-582`)
Cada um relê `video` e aplica um limiar próprio:
- Fila de textura: `resource::room()` (`resource.rs:1777-1809`): `used − texture_room + card_kept + targets_kept < 90% do budget` (`room_percent`, `2026`); piso incondicional `min(2 GiB, budget/4)` (`1761`).
- Reserva de targets: `targets_room_kept()` = `1,5 x pico`, mín 256 MiB, máx 3072 MiB (`1835`, `1961-1964`). Settle desligado por padrão (`1873-1876`).
- Reserva de cópias de buffer: `card_room_kept()` (`shadow.rs:326-337`), até 1 GiB menos o já feito.
- Evicção de textura por ociosidade: `vram_keep()` (`host.rs:168-185`): 85%/93% do budget (já contando as duas reservas, `resource.rs:2301-2305`), idle 600 s / 5 s / 3 s.
- Cap de resolução na criação: `over_cap` (`resource.rs:1306-1330`): máx 1024 px, 512 a partir de 92%, **256 a partir de 97%**, com `video_memory_percent` (`1285`) usando `used/budget` cru (sem descontar as reservas).
- Pool de blocos: `pool::spares` 85% (`pool.rs:71-76`).
- Chunks de mesh: `trim_free_floor` a ≥100%, `trim_free` a RAM alta (`host.rs:569-577`, `shared_pressure.rs:57-63`, limiares 80/90/100).
- Recusa de cópia de buffer: 97% ou 80% (`shadow.rs:455-485`); janelas 80% (`shadow.rs:~560`).

Pontos fracos reais:
1. **Só a fila de textura é freada.** Mesh chunks (`mesh_scratch.rs:50`, `host/local.rs`), `uav_buffer` genérico e RTs são criados sem teste de espaço. A textura é o "amortecedor": tudo que cresce rouba dela (RMV: used 5.119 MB > budget 5.054 MB, `texture_room_mb=0`).
2. **Reservas fantasma somadas ao uso** (`resource.rs:1802-1805`): em torno de 718 MB de targets (#119, comentário `1869-1874`) mais até 512 MB de cópias de buffer. Com a linha em 90% (~4,55 GB), sobram ~3,3 GB reais para o resto.
3. **Unidades misturadas**: `used` é DXGI real; `texture_room` e `targets` são estimativas de `GetResourceAllocationInfo` (`resource.rs:2527-2538`). O erro de folga (RMV: 329 MiB de slack de alinhamento + 133 MiB de pools de PSO + 44 MiB vazios) não entra.
4. **Cap de resolução reativo e com histerese zero**: quando `used/budget ≥ 97%` (o estado normal medido), toda textura nova nasce com no máximo 256 px por lado (`1311-1316`). `base_level` fixa isso na criação; um upgrade posterior é "grown" = recriar tudo (`resource.rs:1454`, `1715`, `REPLACED` `1480`), duas cópias vivas por um instante (`2284-2294`). Hipótese forte para "personagens brancos/borrados" e churn; não medido aqui.
5. **Sem prioridades**: RT, textura quente e textura de chão têm a mesma prioridade para o VidMm (nunca `SetResidencyPriority`). Quando o budget é excedido, o VidMm demove o que quiser (Paging Fence #101, +300–600 MB sobre o budget: o experimento mostrou o custo).
6. **Evicção por idade, não por uso real**: o título escolhe textura por índice (bindless). A fila (`draw.rs:2545-2720`, `heap_textures`) admite "as mais recentemente escritas primeiro", e não há feedback de GPU sobre o que foi amostrado no frame (grep por feedback: nada). Idle = "nenhuma lista/slot a segura" (`resource.rs:2265-2273`), portanto texturas fora de vista continuam nos descritores e ficam vivas. Não existe noção de "visível agora".

### 2.3 Duplicatas e desperdícios concretos
- **Depth twins** (`resource.rs:457-640`): cada DS+UAV vira DS + gêmeo colorido + (stencil) plano extra + buffer de passagem. Medido só como contador (`TWINS`, `host.rs:9840`); o RMV dá DS = 186 MB total, o gêmeo é do mesmo tamanho: ordem de 100–180 MB. Pode ser aliasado com a DS num heap `ALLOW_ALL_BUFFERS_AND_TEXTURES` (DS e UAV-color não são usados simultaneamente? depende do uso; a camada já copia entre eles, então não).
- **Alias de memória do título perdido**: o título coloca recursos em endereços que ele mesmo escolhe. Em consoles isso é usado para aliasar alvos transitórios. A camada cria um committed por recurso (`resource.rs:2770-2790`) e indexa alvos por endereço inicial (`TARGETS_AT`, `1485`, inserção `2970-2974`, que **sobrescreve** em colisão). Se o título sobrepõe alvos, o host paga a soma, o console paga a união. **Não verificado**: ninguém contou sobreposição. Isso é a medição de Fase 0 mais barata e potencialmente o maior ganho (ver §4).
- **Folga de 64 KiB** em committed pequenos: 86,7 MiB em 8.554 texturas ≤ 64 KiB, 206 MiB no total (RMV §4). O pool resolveria, mas está desligado (e o pool usa 64 KiB por padrão, `pool.rs:483-497`, `VICTORY_POOL_SMALL` off por causa de falhas de GPU do dia 25/11).
- **Heap de descritores**: `size = 2 * raw` fixo em 4.194.304 views (`descriptor/host.rs:1706`) mesmo com título ~1,0 M slots; só a metade baixa tem slots do título+dinâmico (`dynamic_slots` até 2^20, `1635-1648`) e a alta guarda gêmeos "raw" dos slots do título. A parte realmente usada fica perto de 3 M views (~96 MiB). Economia possível ~32 MiB por heap, mas é RAM (não conta no budget local) — baixa prioridade para VRAM; relevante para latência de leitura de descritor via PCIe (RMV §1, fora do foco).
- **Mips**: textura >1024 px perde os maiores mips (`over_cap`, `base_level`), formatos BC são preservados (`pc_format` só troca depth, `resource.rs:254-261`). O RMV mostra só ~187 MiB de ganho adicional em mips; a VRAM ocupada por textura de fato é 1,15–1,3 GB.
- **Texturas 3D UAV 30x17x512** 2 x 32 MiB (RMV §4): candidatas a formato menor, não investigado.

### 2.4 O que está em VRAM e não precisa estar
- **Cópias de placa de buffers** (≤ 512 MiB + twins): precisam estar em VRAM *se* shader lê muito (skinning). Cópias grandes que nenhuma passada crítica lê podem ficar em L0; hoje o critério é só tamanho ≥ 16 MiB (`shadow.rs:224-243`).
- **Mesh chunks livres** (`MESH_FREE_BYTES`): até 128 MiB livres + o que cada lista segura. Fluxo real: 556 MiB e 176–196 MiB em "retiring" (RMV §5).
- **Textura em bloco livre** (`texture_room`) é descontada na regra (certo), mas só se o pool estiver ligado.
- Heaps de descritores, PSO pools, command buffers: driver decide; 483 MiB de descritores já foram para L0 por falta de BAR (RMV §1).

### 2.5 O que não pode sair da VRAM
RTs/DS/UAV-textures em uso no frame, depth twins enquanto a passada de profundidade roda, cópias de placa de buffers lidos por shader pesado (skinning, indirect mesh), scratch de mesh/indirect do frame, texturas amostradas nesta cena. Descritores já estão em L0 e custam por sample.

## 3. Fluxo de streaming de textura

1. O título escreve páginas de textura em sua memória (streaming, DirectStorage). A camada vê isso por write-watch (`watch.rs`, `texture.rs:1-12`) ou hash de conteúdo.
2. O título escreve um slot de descritor apontando para a textura (bindless). `descriptor/host.rs` espelha; se a cópia de host não existe, o slot espera (`resource.rs:~1620`, `host_waits`).
3. `heap_textures` (`draw.rs:2640-2720`) roda por lista: 96 MiB/frame em placas ≤ 6 GiB (`staging_budget_per_frame`, `draw.rs:5676-5685`), liberada só se `resource::room()` diz sim; senão "textures picked by index: the card has no room" (`draw.rs:2674`). É a fila que mostra "11–15k esperando".
4. `hosted()` (`resource.rs:1615-1760`) cria a cópia: nível de base por `held_only` (primeiro nível que as views mostram, `1254`, `1335`), `over_cap`, e opcionalmente prefill do `texstore` (`1693`). Formato BC é preservado.
5. Upload: staging UPLOAD (RAM) preenchido por **detile na CPU** (`texture.rs:1224-1455`, `layout.detile`), cópia GPU na prelude (`texture.rs:889-1113`). Todo o chain é re-detilado quando muda uma página (atalho documentado, `texture.rs:11`).
6. Resultado: staging (RAM) + memória do título (RAM) + host copy (VRAM). Quando os mips grandes chegam (streaming "do menor para o maior") a cópia é **recriada** com mais níveis e a antiga espera 1 s + 4 frames (`resource.rs:2284-2294`).
7. Saída: `let_go_idle` solta a cópia ociosa (3–600 s conforme % do budget); o próximo uso refaz tudo do zero (detile + upload).

Texturas reservadas/tiled: existem (`tiles.rs`, ~1587 linhas) mas estão desligadas (`VICTORY_LEVELS_ON_DEMAND`, off). Exigem Tiled Resources tier 2 (`tiles.rs:75-92`); não está verificado que o driver do 5600 XT reporta tier ≥ 2. A tabela do RMV mostra 8.554 texturas pequenas e 303 grandes: o benefício esperado vem das ~1.600 cópias com níveis sem memória mapeada (run 189: 2,2–3,0 GB, `tiles.rs:14-20`), medido em outra GPU/engine versão. O RMV atual só mostra 1,1–1,3 GB de textura, o que sugere que `held_only` + `over_cap` já cortaram boa parte disso.

## 4. Causas estruturais

1. **Não há gerente único.** Os oito reguladores acima leem o mesmo `video` por caminhos separados, com limiares de 68 a 100% e unidades diferentes. O resultado é histerese acidental (RMV: ~100% sempre) e os custos viram-se contra a textura.
2. **Tudo é committed**, na base: 20,8 mil alocações vivas (RMV §2), 120 novas/s, 5 GiB/s de updates de page table, folga de 329 MiB e 882 MiB de VA já liberada presa na page table. O pool que corrigiria isso foi desligado por fragmentação interna (DIARIO linhas 190-215, "TEXTURE_POOL=0 sozinho: VRAM -0,8–1,5 GB"). A causa é o pool ser first-fit com blocos de 64 MiB que só são devolvidos inteiros vazios (`pool.rs:~140-360`, `give`/`reclaim`): sem compactação, uma textura viva segura 64 MiB.
3. **Alvos e UAVs não têm ciclo de vida de frame.** São 1:1 com o recurso do título; nenhum alias transitório, nenhum alvo ocioso é solto (a evicção só vê `fills`). Os 1,4–1,5 GB de alvos mais ~700 MB de reserva viram o maior bloco fixo do orçamento.
4. **Scratch de mesh por lista.** O desenho do `MeshScratch` (`mesh_scratch.rs:21-23`) dá a cada `HostList` seus próprios chunks até o reset; com 48 listas no ar (PLANO-GPU-FPS linha 120) isso gera pico proporcional a (listas x 2 pools x 4–16 MiB). Um alocador linear por frame ring serviria com ~1/3 do volume (a Parte A do #101 mostrou -77% de chunks).
5. **Residência = espera, não política.** `NOT_RESIDENT` + `MakeResident` + `mapped()` por alocação (`host.rs:240-340`); depende de uma fila própria que segue o paging fence do VidMm.
6. **Sem telemetria de uso real de textura.** Bindless sem feedback de GPU: a fila admite por "recência de escrita", a evicção por "idade sem referência de lista". Um conjunto de trabalho estimado de verdade nunca existe; por isso 11–15 mil texturas esperam enquanto texturas fora de cena ocupam VRAM.
7. **Cap de resolução cego** (97% -> 256 px) e permanente por cópia.

## 5. Proposta: `VramManager` único

### 5.1 Módulos
Novo diretório `crates/victory-gpu/src/vram/`:
- `vram/budget.rs`: único dono de `QueryVideoMemoryInfo` (+`RegisterVideoMemoryBudgetChangeNotification`), amostra 1x/frame (hoje: por chamada, `host.rs:10351`), calcula `hard_cap = budget − margem(3%)`, `soft_cap = 92%`, publica o estado (`Normal/Tight/Critical`) para todos. Substitui os limiares em `resource.rs:1777-2034`, `host.rs:168-185`, `shared_pressure.rs`, `pool.rs:71`, `shadow.rs:455-485`.
- `vram/ledger.rs`: contabilidade por classe (`Targets`, `FrameBuffers`, `HotTextures`, `ColdTextures`, `MeshScratch`, `Misc`) com bytes **reais** (`GetResourceAllocationInfo` + folga), contadores já existentes (`HOST_TEXTURES`, `KINDS`, `CARD_BYTES`, `MESH_CHUNK_BYTES`) viram assinantes. Tira as "reservas" somadas ao uso: cada classe ganha um teto (quota) em vez de uma folga fantasma.
- `vram/classes.rs`: prioridades `Targets (0) > FrameBuffers (1) > HotTextures (2) > ColdTextures (3) > Scratch ocioso (4)`; aplica `SetResidencyPriority` (via `ID3D12Device1`, alta para tier 0–1, normal/baixa para os demais) e `Evict` seletivo nos heaps de textura frios quando `Tight` (no lugar de esperar o VidMm demover aleatoriamente).
- `vram/frame_ring.rs`: substitui `mesh_scratch.rs`/`take_batch_buffer`/`indirect_scratch` por 1 heap persistente (ex.: 3 frames x tamanho = pico medido de `mesh_indirect::bytes`) e alocador linear por frame. Zero `CreateCommittedResource` no estado estacionário.
- `vram/tex_pool.rs`: sub-alocador de texturas sobre **reserved resources + tile pool** (reaproveitando `tiles.rs`: `take`/`give_back`, `tiles.rs:131-232`), 64 KiB tile fungível = sem fragmentação externa; mips sem memória não ocupam tile; as pequenas (≤ 64 KiB) ficam em um heap placed com alinhamento 4 KiB (`pool::small_placement`) ou no tile packed.
- `vram/streaming_policy.rs`: política única de "quente/frio": uma textura é quente se a última lista que a referenciou foi há < N frames **ou** se um buffer de feedback de GPU (contador por slot, escrito pelo shader traduzido em `victory-shader`) diz que foi amostrada. Cold = solta do tile pool, volta a ser só RAM do título.
- `vram/target_alias.rs`: (ver 5.3 item B).

### 5.2 Prioridades e orçamento (6 GB, budget ~5,0 GB)
| Classe | Alvo de quota | Fonte |
|---|---|---|
| Targets (RT+DS+UAV+twins) | ≤ ~1,3 GB (hoje 1,5 + 0,72 de reserva) | RMV §4, `resource.rs:1961` |
| FrameBuffers (cópias de placa, BVH, descritores se vierem para L) | ≤ 0,6 GB | `shadow.rs:224-257`, RMV |
| Scratch (mesh, indirect, batch) | ≤ 0,2 GB, fixo | ring |
| Overhead driver (PSO, cmd) | ~0,25 GB fixo | RMV §3 |
| Texturas | o que sobra: ~2,2–2,4 GB (hoje 1,15–1,3 GB) | cálculo |

### 5.3 Itens e economia estimada (VRAM, MB; confiança)
| # | Item | Economia estimada | Observações |
|---|---|---|---|
| A | Eliminar reservas fantasma: quota por classe em vez de `targets_kept + card_kept` somados ao `used` (`resource.rs:1802`) | **500–700** de espaço utilizável pela fila (não é memória liberada, é espaço que hoje fica reservado: o #119 mediu 718 MB) | Média-alta. Baixo custo: troca só a regra de `room`. |
| B | Aliasing de alvos transitórios espelhando o aliasing do título (heap placed único por "região de endereço do título" onde há sobreposição; `ResourceBarrier` aliasing, `host.rs:7136-7225` já tem a emissão de barreiras de aliasing) | **0–500** (depende totalmente da sobreposição real; Fase 0 mede) | Alta variância; maior risco. Só confirmado depois de contar sobreposições de `[address, address+size)` dos RT/DS no log. |
| C | Frame ring para scratch de mesh/indirect | **300–400** (556 → ~150–250 MiB) e zero churn de committed | Média-alta. O #101 Parte A já mediu -77% de chunks; o que reprovou foi o pacote total (`+300–600 MB` acima do budget), não o ring. |
| D | Tile pool para texturas (ativar e estender `tiles.rs`) em vez de committed/pool 64 MiB | **200–330** de folga (206 slack + parte dos 133 MiB não usados em heaps) e fim de ~10 k committed (WDDM) | Média. Requer tier 2 no 5600 XT (não verificado); risco de fault já visto com placement (`pool.rs:470-483`). |
| E | Corrigir `over_cap` por classe/quota (histerese e piso 512 px para texturas de personagem) | **0 MB**, mas elimina "branco/256 px" por pressão cega | Qualidade, não VRAM. |
| F | Soltar RT/UAV ociosos (sem uso em N frames) e recriar sob demanda (conteúdo só se o alvo for "efêmero") | **50–200** (UAV 566 MB, vários são persistentes de cena; não investigado qual) | Baixa confiança; requer tag de efêmero por recurso. |
| G | Fundir gêmeo de profundidade com DS (mesmo heap, aliasing) | **~100–180** | Baixa-média; exige entender uso simultâneo. |
| H | Texturas pequenas e command allocators (folga 64 KiB) | **~90–170** (86,7 + 82) | Média. Subproduto de D e de pool de alocadores. |
| I | Heaps de descritores com tamanho real (`descriptor/host.rs:1706`) | ~32/heap em L0 (RAM, não VRAM) | Baixa prioridade. |
| J | Texturas frias em sysmem via política de feedback | **+300–800** de conjunto de trabalho útil (reduz as 11–15 k esperando); não libera VRAM | Alta variância. Exige instrumentar shaders. |

Total realista de espaço novo para texturas: A (500–700) + C (300–400) + D/H (200–330) = ~1,0–1,4 GB, o suficiente para zerar `texture_room_mb=0`; B e J podem dobrar isso mas dependem de medição.

### 5.4 Passos de migração (cada um atrás de flag, A/B pelo `ab.rs` que já existe)
0. **Fase 0, só log (sem mudar comportamento):** (a) soma e união dos intervalos de endereço dos targets (item B); (b) quais UAV-textures são persistentes; (c) `TiledResourcesTier` do 5600 XT; (d) `video_memory_percent` vs ledger para ver quanto da diferença é folga. Uma única run no barco.
1. `VramBudget` + ledger: leitura única/frame; log unificado; nenhum reguladores mudado.
2. Trocar `room()`/`targets_room_kept`/`card_room_kept` por quotas (item A). Mantém `VICTORY_TEXTURE_ROOM_PERCENT` como override.
3. `frame_ring` para mesh/indirect (item C) com fallback ao caminho atual.
4. `SetResidencyPriority` por classe + `Evict` das cópias frias (barato, sem mexer em recursos).
5. Texturas em tile pool (item D) começando só pelas ≥ 1 MiB (`tiles::floor`, `tiles.rs:104-111`), depois as pequenas.
6. Alias de alvos (item B) só se a Fase 0 mostrar sobreposição relevante.
7. Política quente/frio por feedback (item J).

### 5.5 Riscos
- **Device lost por página não mapeada** já ocorreu (noite de 25/11, `pool.rs:97-110`, `host.rs:220-260`): qualquer heap novo precisa manter o protocolo `NOT_RESIDENT`+`MakeResident`+espera, ou o equivalente por fence do ring; manter `VICTORY_WAIT_RESIDENT` ligado.
- **Tile pool**: tier 2 não verificado; comportamento do driver Navi10 com `UpdateTileMappings` em fila (custo CPU); `tiles.rs` nunca foi testado no belobug.
- **Aliasing**: barreiras erradas viram artefato e hang; só avançar com medição.
- **Quotas rígidas**: se o ledger subestimar, o VidMm demove (o que o #101 mostrou: +300–600 MB acima do budget, fps de 7,4 para 5,8). Manter margem de 3–5%.
- **Feedback de shader**: mexe em `victory-shader`; custo de ALU/atomics num kernel que já é o gargalo.
- **A medição histórica é frágil**: RMV foi tirado com `VICTORY_TEXTURE_POOL=0` e `MESH_FREE_MB=64` (RMV cabeçalho); muitos números (folga de 206 MiB, 120 alocações/s) são consequência dessa configuração.

## 6. Ressalvas honestas
- Os valores "551,9 MiB" aparecem idênticos em `Buffer(0x0000)` e `IndexBuffer` no RMV (§4): são quase certamente os mesmos 46 buffers contados duas vezes; a tabela não deve ser somada.
- `VICTORY_TEXTURE_MIP_DROP` do RMV não existe no código; o mecanismo real é `VICTORY_TEXTURE_MAX`/`over_cap` (`resource.rs:1306`) e `held_only` (`1254`).
- Não verifiquei em log se o cap de 256 px dispara; é consequência lógica de `used/budget ≥ 97%`, e o RMV registra `used` > `budget`.
- A hipótese de sobreposição de alvos no endereço do título é inferida do desenho (`create_at_address`, `TARGETS_AT`), não de dado medido.
