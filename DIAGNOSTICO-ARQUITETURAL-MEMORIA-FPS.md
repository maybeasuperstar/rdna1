# Diagnóstico Arquitetural — Memória, Texturas, VRAM/RAM e Caminho para 15–20 FPS (RX 5600 XT)

> Base de referência: `D:\victory-belobug` (branch `rdna1` @ `c171619`), RGP Frame `4926`, RMV snapshot `"boat"`, WPR `#130` (cidade) e histórico `#100–#138`.

---

## 1. Por que experimentos anteriores pareciam andar em círculos e eram descartados

Olhando o histórico (`#100–#138`), o problema não era falta de ideias válidas — era testar remendos isolados em cima de uma base de memória/VRAM quebrada, onde uma camada sabota a outra:

* **Pacote Paging Fence (`#102`):** `SCRATCH_LOCAL` + mini-pool de texturas pequenas + `LEVELS_ON_DEMAND` eram boas ideias, mas foram ligadas **sem** ensinar o `resource::room()` a contabilizar esses buffers. A VRAM passou dos `5,0 GB`, o WDDM despejou recursos ativos pra RAM, tudo ficou **2× mais lento** (`7,4 → 5,8 fps`) e o pacote inteiro foi revertido.
* **`VICTORY_TEXTURE_POOL=0`:** o `pool.rs` original foi feito pensando em GPU de 16–24 GB (blocos gigantes de `64 MiB`, segura até `768 MiB` vazios + `4 GiB` de reserva, zero compactação). Na 5600 XT de 6 GB ele estourava a VRAM; a solução rápida foi desligar (`=0`), o que jogou o jogo para **`CreateCommittedResource` individual por textura** (`10.016` alocações soltas, `206 MiB` desperdiçados só em alinhamento e centenas de milhares de `MakeResident` síncronos). Trocou-se um problema por outro.
* **Ganho mascarado pelo caos de memória (`#119`, `#122`, `#138`):** quando o sistema está sofrendo despejo de VRAM + paginação em SSD SATA (`17–41 ms` de ruído por frame), qualquer melhoria de `3–10 ms` (como `SCRATCH_LOCAL`, `TARGETS_SETTLE`, pular pipelines de RT) some no ruído ou outro regulador consome o espaço liberado — levando à conclusão de "sem ganho, descarta".

---

## 2. Diagnóstico real: "não tem mesh shader" não explica 5–7 fps

Os dados de RGP (`Frame 4926`), RMV e WPR mostram que o hardware tem silício para operar perto de 15–20 fps (`50–65 ms/frame`). Hoje a GPU passa **43% do frame completamente parada (zero waves ativas)** e o sistema inteiro trava por causa de **3 muros empilhados**, sendo os dois maiores VRAM/texturas e RAM.

### Falhas estruturais no código atual de memória e texturas (`crates/victory-gpu/src/`)

1. **Zero gerenciamento real de VRAM — 8 reguladores cegos brigando entre si** (`resource.rs`, `host.rs`):
   * **Não existe uma única chamada a `ID3D12Device::Evict()` no código inteiro**, nem `SetResidencyPriority`.
   * `targets_room_kept` (`resource.rs:1836–1876`) inventa uma **reserva fantasma de `~718 MB`** (`1,5× pico`) + `card_kept` (`136–512 MB`), travando a fila de texturas (`texture_room_mb=0`), enquanto `mesh_scratch`, render targets e UAVs **ignoram `room()`** e estouram o orçamento de `5,0 GB` mesmo assim.
   * Quando passa do orçamento na cidade (`5,1–5,9 GB`), o WDDM despeja recursos aleatórios para a RAM e **dobra o tempo de execução na GPU** (`heap passes` saltam para `67–85 ms`).
   * `over_cap` (`resource.rs:1306–1329`) só corta texturas *novas* (`≥97% → 256 px`), **nunca** reduz mip de textura já viva; e `tiles.rs` (`tiles.rs:41–44`) **nunca desmapeia tiles** depois de subir.

2. **Stall síncrono de `MakeResident` + cópia falsa (`mapped()`) em quase toda criação** (`host.rs:240–364`):
   * Quase todo recurso é criado `CREATE_NOT_RESIDENT`, chama `MakeResident` síncrono para **1 objeto por vez** e ainda chama `host::mapped()`, que submete uma cópia dummy na fila `Aside` e trava a thread em `WaitForSingleObject(INFINITE)`.
   * Somado ao `mesh_scratch` recriando `~120` chunks de `16 MiB` por segundo (`35.780` chunks num único run) e `TEXTURE_POOL=0`, isso gera **`227 mil MakeResident`**, **`155 mil mapped()`**, **`12,87 ms/frame` de GPU travada em `PagingFence`** e **`882 MiB` de VRAM zumbi** ainda mapeada em VAs já liberadas no KMD.

3. **`483 MiB` de `DescriptorHeap` vazando do BAR (`256 MiB`) para a RAM via PCIe 3.0**:
   * O código aloca **2 heaps de `4.194.304` slots + twins internos do driver (`512 MiB`)** em memória visível pela CPU, mas a 5600 XT só tem `256 MiB` de BAR (sem ReBAR).
   * Na prática, o heap 1 só pede `1,245M` views e o heap 2 pede `168k` (`#119`). Por exagero na alocação, **`483 MiB` são rebaixados para RAM do sistema** — todo descriptor que dá miss no L2 da GPU atravessa o PCIe 3.0, além de consumir `~483 MiB` de RAM compartilhada.

4. **Multiplicação de cópias na RAM (`16–19 GB` privados num PC de `16 GB` + SSD SATA único)**:
   * O mesmo dado chega a existir 3–4×: RAM do jogo + `~3,94 GB` de janelas `shared_buffer` de `4 MiB` (`shadow.rs`) + `~523 MB` de espelho `Card::staging` + `~640 MB` em VRAM + `512 MB` de snapshots de CPU (`POOL`, alocando `Vec` do tamanho inteiro mesmo para diff de 64 KiB) + `~1,1 GB` de command allocators + `1,45 GB` de heap Rust (1,1M blocos) + caches que **nunca liberam** (`PLACED_TEXTURES`, `PLACED_RAW`, arenas em `memory.rs`, `MEM_WRITE_WATCH` em `upload.rs`, render targets/UAVs que sobem de `1.027` para `2.202 MB` sem nunca diminuir).
   * Em `texture.rs:1498`, sujar **1 página** faz detile e re-upload da **cadeia inteira de mips** via CPU staging.
   * **Consequência direta (WPR `#130` e `#123`):** o Windows esmaga o working set para `5,77 GB`, gera **`11.866` hard page faults** no SSD SATA (`67,4 s` de espera acumulada) e faz `MapViewOfFile3` ficar **100–500× mais lento** — travando o streaming de texturas do jogo e causando texturas brancas/cinzas.

5. **Gargalos reais no caminho crítico escondidos atrás do ruído de memória**:
   * `HostHeap::kept` (`descriptor/host.rs:172`) tem **um `Mutex` por slot** + trava global `self.submitted` em `host.rs:5886` + `settle()` forçado a cada `1500 ms` (`host.rs:5959`). Dos `92,7 ms` de CPU em `tables()`, apenas `~1 ms` é `CopyDescriptors` — o resto é overhead/locks em Rust.
   * Na GPU: o `MeshCS` ainda roda com só **4–5% de ocupação** (`~21,7 ms` ativos) e o compute nativo do jogo (`28,8 ms`) tem vários shaders presos em VGPR (`≤ 4 waves/SIMD`, 35 ainda fazendo spill para scratch).

---

## 3. Plano arquitetural em 3 fases (ordem causal)

Para sair de `~150–180 ms` para `~50–65 ms` (15–20 fps) e estabilizar texturas, as melhorias precisam ser construídas como um sistema único na ordem causal:

| Fase | Foco estrutural | O que resolve (e por que destrava o restante) |
|---|---|---|
| **Fase 1 — Estancar VRAM & PagingFence (Fundação `vram/`)** | **1A.** Ring persistente para `mesh_scratch` / `indirect` / `place_copy` (zero `CreateCommitted`/`MakeResident`/`mapped()` em regime permanente).<br>**1B.** Orçamento + Ledger único (`GetResourceAllocationInfo`) acabando com a reserva fantasma de `718 MB`, com `SetResidencyPriority` + **`Evict()` real** para manter VRAM sempre `≤ 92%` (zero despejo cego do WDDM).<br>**1C.** Mini-pool `placed` de `4 KiB` (blocos de `8–16 MiB`, não `64 MiB`) para as `8.554` texturas `≤ 64 KiB` + liberar/evict RTs/UAVs/twins ociosos + **desmapear mips altos** sob pressão (ao invés de travar tudo em `256 px` só nas novas). | Recupera **`~600–900 MiB` reais de VRAM** (mais `~700 MiB` de folga fantasma), zera os **`12,87 ms` de `PagingFence`** e elimina o penalty de **2× na GPU** na cidade. |
| **Fase 2 — Tirar `DescriptorHeap` do PCIe + Cortar `2–3 GB` de RAM** | **2A.** Reduzir os `2 × 4M` `DescriptorHeap`s para caberem nos **`256 MiB` do BAR local** (tira `~483 MiB` do PCIe 3.0 e da RAM compartilhada ao mesmo tempo).<br>**2B.** Eliminar duplicações de RAM: `Card` upload ring em vez de `~523 MB` de L0 permanentes; snapshots esparsos por página em vez de `Vec` inteiro; limpar vazamentos (`PLACED_TEXTURES`, `memory.rs`, `upload.rs`); upload parcial só dos mips sujos em `texture.rs`.<br>**2C.** Cortar RAM nas janelas de `3,94 GB` (`shadow.rs`) preservando alinhamento de `4 MiB` e promoção para `Card` (sem repetir B3/F2a). | Tira o processo do sufoco de `16 GB` → derruba os **`11.866` hard faults no SSD** e o travamento de `MapViewOfFile3` (resolve texturas brancas/cinzas + stutters + devolve tempo real às threads do jogo). |
| **Fase 3 — Empurrar o frame até ~50–65 ms (15–20 fps)** | Com VRAM e RAM sob controle (sem ruído de 40 ms):<br>**3A.** Tirar locks/overhead em Rust de `tables()` (`~90 ms` de thread time) e da trava global `Host::submit` + `settle()` periódico (`1500 ms`) → zera os **`11,66 ms` de fome de submissão da GPU**.<br>**3B.** Otimizar ocupação do `MeshCS` (4–5%) e dos top compute shaders VGPR-bound (`wave32` / redução de scratch/VGPR na RDNA1) + reavaliar com sinal limpo o que antes sumia no ruído. | Transforma uma base limpa de `~10–12 fps` em **`15–20 fps`** reais. |

---

## 4. Aprofundamento técnico: `DescriptorHeap` no BAR e corte de RAM/Texturas

### 4.1 `DescriptorHeap` no BAR de `256 MiB` (`descriptor/host.rs`, `victory-shader/src/emit/shader.rs`)

* **Restrição crítica descoberta no código (`shader.rs:174–219`):** **`VICTORY_RAW_VIEWS=0` NÃO pode ser simplesmente desligado.**
  1. Em AMD, uma leitura raw através de um descritor tipado/estruturado/CBV lê fora dos limites (até 4 GiB) e derruba o dispositivo (`device removed`).
  2. **`VICTORY_PORT_CBV=1` depende de `raw_views()`** (`constants_raw()`, `shader.rs:206–219`) para ler CBVs alinhados a 16 bytes como raw SRV em `slot + RAW_VIEWS`.
* **Por que hoje estoura `512 MiB` num BAR de `256 MiB` (`descriptor/host.rs:1546–1718`):**
  * Cada slot `CBV_SRV_UAV` na RX 5600 XT ocupa **32 bytes**, e o driver AMD aloca uma cópia interna gêmea no BAR → **`64 bytes` de BAR por slot**.
  * `RAW_TWINS` é fixo em `1 << 21` (`2.097.152`) por causa de `debug_assert!(first.is_power_of_two())` (`shader.rs:196`).
  * `HostHeap::new` (`descriptor/host.rs:1702`) aloca `size = 2 * RAW_TWINS = 4.194.304` slots (`256 MiB` com o gêmeo do driver) **para CADA heap** — inclusive o **Heap 2**, que só pede **`168k` views** (e o Heap 1 pede **`1,245M`**). Dois heaps = **`512 MiB` = 200% do BAR**.
* **Desenho para caber no BAR de `256 MiB` mantendo `raw_twins` e `PORT_CBV=1`:**
  1. Trocar o offset global fixo potência de 2 (`RAW_TWINS = 1 << 21`) por **`add` de offset exato por heap** (lido de root constant ou do buffer `SLOT_STRIDES` já bindado nos shaders, ou offset compacto por heap; exige bump de `TRANSLATOR_VERSION`).
  2. Dimensionar cada heap pelo seu uso real + `dynamic_slots` ajustado (hoje `dynamic_slots` pede até `1.048.576` slots via `DYNAMIC << 2`, `descriptor/host.rs:1638`):
     * **Heap 1:** `1,245M` título + `~131k` dinâmicos = `1,376M` × 2 (twins) = **`2,75M` slots → `176 MiB`** (já contando o gêmeo do driver).
     * **Heap 2:** `168k` título + `~64k` dinâmicos = `232k` × 2 (twins) = **`464k` slots → `30 MiB`** (já contando o gêmeo do driver).
     * **Total:** **`~206 MiB` dentro de `256 MiB` de BAR** (`~50 MiB` de folga).
  3. **Efeito duplo:** tira `~483 MiB` de leitura de descritores do PCIe 3.0 de volta para VRAM BAR local **e** libera `~483 MiB` de RAM compartilhada L0 simultaneamente.

### 4.2 Corte real de RAM nas janelas (`shadow.rs`), `Card::staging`, snapshots e texturas

* **Janelas `4 MiB` (`shadow.rs:5934–5980`, `~3.940 MB` em L0):**
  * `Shadow::make_loose` aloca `host.shared_buffer(4 MiB)` — committed inteiro em RAM L0 mesmo quando **87% das páginas** do intervalo são buracos não mapeados na memória do jogo.
  * `WINDOW_TAILS` (F2a) falhou porque fragmentou/desalinhou os limites das janelas e quebrou a promoção para `Card`. B3 falhou porque os `87%` de buracos impedem mapeamento `SEC_COMMIT` contíguo.
  * **Solução estrutural compatível — `CreateReservedResource` + pool de tiles `64 KiB` (Tier 4 já confirmado na 5600 XT no `#130`):**
    * Cada janela continua tendo VA de GPU contíguo de `4 MiB` e mesmos limites/alinhamento (não quebra views nem `Card`), mas **só mapeia tiles físicos de `64 KiB` para páginas realmente mapeadas na memória do jogo** (o restante aponta para 1 tile zero compartilhado).
    * Como buffers `RESERVED` não suportam `Map()` direto na CPU, o upload de páginas sujas passa por um **upload ring compartilhado de `~32–64 MiB`** via `CopyBufferRegion`.
* **Eliminação do `Card::staging` permanente (`~523 MB`, `shadow.rs:116–138`):**
  * `Card::dirty` já rastreia exatamente os intervalos `(offset, len)` modificados. Usar o mesmo upload ring por frame (`CopyBufferRegion` direto da RAM do jogo → ring → `Shadow::buffer` na VRAM) elimina o espelho permanente em L0 (**`~450+ MB`** economizados).
* **Snapshots esparsos (`Shadow::writing` / `POOL`):**
  * Alocar cópias apenas das páginas sujas (`64 KiB`) em vez de `Vec` do tamanho inteiro da janela (`~200–500 MB` de commit economizados).
* **Tetos de caches/arenas sem liberação:**
  * Revisar retenção permanente de `host::Scratch` (`SPARE_KEPT = 1 GiB`), `host/send.rs` (`SPARE = 768 MiB`), `memory.rs` (`MOST = 3 GiB`) e `upload.rs` (`4 MiB` `MEM_WRITE_WATCH`).
* **Texturas & desmapeamento real de mips (`texture.rs`, `tiles.rs`, `resource.rs`):**
  * `texture.rs:1498`: rastrear páginas sujas por mip/slice em vez de refazer detile e staging da cadeia inteira (`first..mips`).
  * `tiles.rs:41–44`: manter índice reverso `HostTexture → Vec<(HeapId, Slot)>` para, sob pressão de VRAM (`> 90%`), desmapear tiles do mip 0/1 via `UpdateTileMappings(NULL)` e atualizar `MostDetailedMip` nos SRVs correspondentes — reduzindo VRAM dinamicamente sem recriar texturas e sem despejo cego do WDDM.
  * RTs/UAVs/Depth Twins (`resource.rs:2278`, `HostHeap::kept`): usar `SetResidencyPriority` + `ID3D12Device::Evict()` seletivo em RTs/UAVs ociosos (e/ou alias DS + Depth Twin, `~100–180 MB`) para conter o crescimento monotônico (`1.027 → 2.202 MB` na cidade) sem invalidar descritores.
