# Raio-X de RAM do VIctory (rdna1) — dono de cada byte, duplicações e novo modelo de memória

Fonte: leitura do código em `D:\victory-belobug\crates` (somente leitura) + `D:\projeto-contexto\{ROADMAP,DOCUMENTACAO,DESIGN-JANELAS-RAM}.md` + log `D:\victory-data\run-belobug-lod-ab-release.log`. Números "medido" vêm dos docs/logs; "estimativa" é minha e está marcada. Caminhos abreviados: `gpu/` = `crates/victory-gpu/src/`, `hle/` = `crates/victory-hle/src/modules/`.

## 0. Resposta curta

1. O PC mantém **a memória do título inteira** (o "console de 8–10 GB") e **mais** um espelho para a placa. Não há um backing único: só 185 MB (port 1) usam `OpenExistingHeapFromAddress1` na base; todo o resto é cópia.
2. O que existe de reaproveitável **já está escrito** (`gpu/inplace.rs`, `gpu/port.rs`, `hle/xmem.rs::arrange`), mas está limitado por três regras do D3D12/Windows (seção reservada recusada, abrir heap trava páginas, tile mapping em heap de host derruba o device). A proposta abaixo contorna as três com **seções SEC_COMMIT em blocos** (o heap é a seção, não trava nada) em vez de uma seção reservada de 4,7 GB.
3. Maior retorno estimado: (A) espelho das janelas/buffers do título 2,4–3,0 GB; (B) memória do driver (alocadores de lista, WC) 2–4 GB; (C) cópias de dois lados + `send_spare` + snapshots ~1–1,5 GB. O restante (~7 GB) é o próprio título, que só encolhe se paginar menos (hot set), não por corte direto.
4. Lição do F1 (#84): cortar memória nossa sem tirar leituras do título **não rende**, porque o Windows enche o working set do título com o que sobra. Só vale cortar o que também **elimina leituras/refreshes** de memória do título (in place) ou que é grande e estável.

## 1. Mapa de duplicação (quem aloca, tamanho, vida, por quê)

| # | Cópia | Quem aloca | Tamanho / escala | Vida | Por quê existe |
|---|---|---|---|---|---|
| 1 | **Memória do título** (referência) | `XMemVirtualAlloc` → `VirtualAlloc2` (`hle/xmem.rs:87-180`); page pool = seção pagefile (`hle/xmem.rs:659-679`) | ~7 GB "do título" (DOCUMENTACAO §9.9 l.617); pool de páginas em seções reservadas 3977+297+220+185 MB (DOCUMENTACAO l.594) | processo todo; o título só chama `XMemAllocatePhysicalPages` 3x no começo e nunca libera (log: `allocated_mib=702 calls=3 freed_mib=0 sections_gone=0` até o fim do run; `hle/xmem.rs:733-751`) | é o que o código x86 do título lê/escreve |
| 2 | **Janelas fora de buffers** ("loose") | `Shadow::make_loose` (`gpu/shadow.rs:5898`) → `Host::shared_buffer` (`gpu/host.rs:10429`: `CreateCommittedResource`, heap CUSTOM L0 WRITE_BACK, UAV) | grade de **4 MiB** (`WINDOW`, `shadow.rs:5608`); 574–788 janelas = 2,4–3,3 GB; só 2,08 de 2,98 GB chegaram a ser copiados (DOCUMENTACAO l.617); 513/782 janelas eram "cauda zerada" (shadow.rs:5640-5670) | até `let_go_idle` (`shadow.rs:3237`) — só solta o que **só a tabela** segura; ~717/742 são mostradas por slots, logo ficam | o D3D12 não lê VA do título; a placa lê a cópia |
| 3 | **Cópia de buffer do título** | `Shadow::new` (`shadow.rs:3425`) via `register` (`gpu/resource.rs:2982`), no primeiro uso, tamanho = buffer inteiro | 174 MB do heap grande + buffers menores; "title buffers' copies 33 MB snapshotados/frame" no release (log) | vida do buffer | idem |
| 4 | **Cópia de dois lados** (VRAM + lado CPU em RAM) | `Card` (`shadow.rs:116-150`), `card_room_for` (`shadow.rs:440`); limites 16 MiB min / 512 MB max para <=12 GB (`shadow.rs:186-203`) | log: **83 cópias, 523 MB na VRAM** (+523 MB `staging` L0 em RAM, mais `before` twin em VRAM) | vida do buffer | shaders leem VRAM; CPU escreve staging |
| 5 | **Snapshot "before"** (comparar o que a GPU escreveu) | `Shadow::writing` (`shadow.rs:3540-3600`): `before.get_or_insert_with(\|\| pooled(total))` = `Vec::with_capacity(len inteiro)`; pool até 512 MB (`shadow.rs:1379-1395`, `snapshots_kept()=1024` l.1371) | medido 204 MB; mas o **commit** é o tamanho cheio da cópia, mesmo se só 64 KiB foram tocados (`with_capacity` reserva e comita tudo) | por submissão, devolvido a `POOL` (`shadow.rs:3900`) | achar bytes que o shader mudou |
| 6 | **Staging de textura** | `texture.rs::Staging` + `pool.rs` (blocos de 64 MB, `pool.rs:30,37`: 8 staging mantidos) | 46–58 MB (medido) | por lista | destile CPU → buffer → textura VRAM |
| 7 | **Texturas host** | `resource.rs`/`pool.rs` heaps 64 MB; refletem "5.737 MB de memória do título inteira" para "664 MB na placa" (log lod, linha `textures from the first level viewed`) | ~2,7 GB VRAM (e RAM quando acima do budget: shared 5,5 GB) | até `let_go_idle` | só a VRAM; **a fonte (title memory) continua na RAM** |
| 8 | **Alocadores/listas do driver** | `HostList` (`gpu/list.rs`, pool `IDLE_MOST=(512, 256 MiB)` `list.rs:317`; `CreateCommandAllocator` `host.rs:4387,4410`) | ~1.095 alocadores ≈ 536–1079 regiões de 16 MB + 85 de 32 MB = **5,0–5,2 GB WC** (DOCUMENTACAO l.601-603); `LIST_POOL=0` deu −0,8…−1,0 GB | ~630 listas do título vivas desde a carga | cada lista do título tem host list com 2 alocadores que sobem ao pico |
| 9 | **Upload / scratch / send** | `Host::upload_buffer` (`host.rs:9384`), `host/send.rs:119` (`SPARE`), `mesh_scratch.rs` | `send_spare` 544, `mesh` 212 (retiring 148), `scratch` 142, `spare` 124 MB (#81) | spare + `bury_lag` | enviar faixas ao card/scratch de malha |
| 10 | **Heap do processo** | alocações pequenas do Rust | 1,45 GB em 1,1 M blocos (839 MB em 79 grandes) (DOCUMENTACAO l.617) | processo | fragmentação, `Vec`/`BTreeMap`/`Arc` por janela e por página (`copied: vec![0; pages]` por cópia, `shadow.rs:3430`) |
| 11 | **Diretório de páginas por endereço** | `memory.rs` (arenas, diretório por página de 64 KiB) | pequeno no barco ("6 pages (0 MB)" no log) | vida do processo | RT BVH |
| 12 | **Heap de descritores com write-watch** | `descriptor.rs:2000-2005` (`MEM_WRITE_WATCH`) | pequeno | vida | rastrear escritas do título |

Contas do #81: commit 28,5 GB ≈ 7,4 base + 16,1 privados + 5,5 compartilhados (GPU/DXGI). A fatia **compartilhada** (L0) é nossa e é a única inflável por design; a **privada** de 16,1 GB tem ~7 GB que são do título.

## 2. Como a memória do título é reservada

- **Memória "normal" do título** (`hle/xmem.rs:87-180`): `VirtualAlloc2` com `MEM_ADDRESS_REQUIREMENTS` (faixa de 4 GiB…2^40 ou <4 GiB) e, quando não é placeholder, `MEM_WRITE_WATCH` (`xmem.rs:131-139`) → o kernel mantém um bit sujo por 4 KiB (consumido por `watch.rs`). Reserva e commit seguem o que o título pediu (`kind & MEM_COMMIT`). **Sem large pages** (grep `MEM_LARGE`: zero ocorrências) e sem `PAGE_GUARD`/`VirtualProtect` nesse tipo; guardas só no pool (abaixo).
- **Page pool** (`kind & PAGES_64K && !MEM_COMMIT`, `xmem.rs:112-122`): vira **placeholder** (`MEM_RESERVE_PLACEHOLDER`). `XMemAllocatePhysicalPages` (`xmem.rs:659-704`) cria **uma seção pagefile-backed por chamada**, com `SEC_RESERVE` (`SEC_COMMIT` só no Wine, l.676). Páginas são fatias de 64 KiB; `XMemMapPhysicalPages` faz `VirtualFree(MEM_PRESERVE_PLACEHOLDER)` + `MapViewOfFile3(MEM_REPLACE_PLACEHOLDER)` (`xmem.rs:1779-1830`) e comita por `VirtualAlloc(MEM_COMMIT)` na visão (`xmem.rs:1833-1840`), uma vez por página (bitmap `committed`, `xmem.rs:396-433`). ~100.000 visões de 1 página (comentário `xmem.rs:~420`). Uma "janela" fixa da seção inteira (`Section::window`) serve ao DirectStorage (`hle/dstorage.rs:1712`).
- **Visões de seção não têm write-watch**: `watch.rs` (cabeçalho, l.1-27) põe **guardas read-only** de 64 KiB e trata o primeiro write no handler vetorial (`MANY_VIEWS=64`, `watch.rs:2965`); `titlewrite.rs` evita o fault em parte. Medido: 590 write faults por frame, ~5 µs cada (`titlewrite.rs:1-15`).
- **Reuso do pool**: nenhum — `table.next_page += n*FRAMES` (`xmem.rs:~712`) nunca reusa números; páginas liberadas só voltam com a seção inteira (`xmem.rs:396-402`). Nos logs `freed_mib=0`, então hoje isso **não** vaza.

## 3. Backing único: o que o código já tem e o que o impede

**Já usa `OpenExistingHeapFromAddress`?** Sim, mas desligado ou minúsculo:
- `gpu/inplace.rs:240-242`: as 3 aberturas (`OpenExistingHeapFromAddress`, `…Address1` via `ID3D12Device13`, `OpenExistingHeapFromFileMapping`). `VICTORY_INPLACE` (`inplace.rs:76`) é **0 por padrão**.
- `gpu/port.rs` (renderer port 1, `VICTORY_PORT_CONSTANTS=1`, ligado nos runs atuais): mapeia de novo o trecho do pool em **VA nossa** (`MapViewOfFile` em `port.rs:~175`) e abre `OpenExistingHeapFromAddress1` nele; buffers colocados no heap → sem cópia, sem refresh, sem compare, sem copy-back. Limite: `wanted` exige `end <= 4 GiB` (`port.rs:109`) e `MOST=512 MB` por região (`port.rs:69`) → **185 MB** no log ("1 regions … in place (185 MB)").
- `hle/xmem.rs::arrange` (l.1161) reordena fatias para ficarem **em ordem de endereço** (para "um trecho de uma seção"), só para páginas frescas (`not_fresh=0` no log). Porta VA→seção contígua já resolvida para o port.
- Um `MapViewOfFile3` com placeholders já é o mecanismo base de todo o pool.

**Regras medidas (gpu/inplace.rs:12-47) que travam a extensão:**
1. `OpenExistingHeapFromFileMapping` **recusa SEC_RESERVE** (o pool de hoje) e aceita `SEC_COMMIT`; nesse caso "o heap é a seção", **não trava nada** (256 MiB: 0,2 ms, sem working set).
2. `OpenExistingHeapFromAddress[1]` **trava todas as páginas** (256 MiB: 70 ms + 256 MB de working set) e, enquanto aberto, o título não pode decommitar/proteger/unmap nelas (erro 87). Por isso o port abre numa **visão nossa** (`port.rs` cabeçalho).
3. **Tile mapping em heap de host remove o device** (`inplace.rs:34-36`) → não dá para montar um buffer contíguo sobre fatias dispersas; o buffer precisa estar dentro de **um** heap contíguo.
4. Heap de host = CUSTOM L0 write-back; buffer precisa de `ALLOW_CROSS_ADAPTER`; textura só row-major, 1 nível. A placa lê por PCIe 3.0 (~12 GB/s), sem ReBAR.
5. DXGI conta o heap aberto como "compartilhada" (+0,4–0,5 GB no INPLACE=1, DOCUMENTACAO l.596) — conta do orçamento, **não** RAM extra.

Resultado do censo (DOCUMENTACAO l.594): das janelas, só 12% eram "privada commitada inteira" (abríveis); 44% view memory com páginas não mapeadas; 48% privada não commitada. O pool é o grosso e está bloqueado por (1) e pelos "buracos".

## 4. Como a GPU escreve de volta (granularidade)

- **Declaração**: `Shadow::writing(address,len)` (`shadow.rs:3540`) guarda `pending` por faixa e tira snapshot só das partes ainda não cobertas (`before`).
- **Granularidade**: peças de **64 KiB** (`PIECE`, `shadow.rs:1476`; `watch::PAGE=64 KiB`); diff em blocos de 32 B (`DIFF_CHUNK`, `shadow.rs:1404`); merge a nível de dword (`dword_runs`/`word_runs`, `shadow.rs:2319-2420`), por 3+ threads (`land.rs`, `Pool`). Kernel: 4 KiB (`KERNEL_PAGE`, `watch.rs:~28`).
- **Duas rotas**: (i) cópia só em RAM: snapshot por CPU, `find_all` (`shadow.rs:1829`) compara `before` com a cópia, `copy_back_with` (`shadow.rs:3658`) mescla em memória do título; (ii) cópia de dois lados: compute pass nosso compara VRAM atual × `Card::before` em VRAM, busca só as peças diferentes (`Card`, `shadow.rs:116-165`).
- **Cortes já feitos**: `VICTORY_WC_NO_BACK` (`gpu/wc.rs`: memória write-combined do título ~3 GB nunca volta; `Fate` decide), `PORT_CONSTANTS` (nada para 185 MB). Medido no release atual: **37 MB comparados / 33 MB snapshotados por frame** + 21 MB buscados da placa; o custo (390 MB/frame) é história.
- **Premissa frágil do in place**: nada lê memória que um submit não rodado ainda escreve (`inplace.rs:60-75`): incompatível com `VICTORY_LATE_WAIT`.

## 5. Causas estruturais do estouro, ranqueadas (GB economizados — estimativa)

R = RAM privada/commit; S = compartilhada DXGI.

1. **Espelho das janelas + cópias de buffer do título (2, 3):** 2,4–3,3 GB (R+S). Duplica memória do título; 40–60% do conteúdo nunca é lido (cauda/prefixo de células de 4 MiB). *Economia possível: 2,4–3,0 GB com in place; ~1,0–1,5 GB só afinando (já falhou: #91 TAILS, B3.0).*
2. **Memória do driver associada às listas (8):** 5,0–5,2 GB WC, dos quais `LIST_POOL=0` só tirou 0,8–1,0 GB; o resto está nos ~630 alocadores das listas do título, que sobem ao pico de uso. *Estimativa 2–4 GB* trocando "uma host list por lista do título" por **anel de alocadores por frame em voo** (reset por fence), tamanho dimensionado pelo pico do frame (cada lista grava poucos KB…MB; o pico hoje é multiplicado por 630). Maior fatia **sem** relação com o título e sem acesso do título (logo o Windows não consegue "encher" o working set com ela).
3. **Fonte de texturas na RAM depois do upload:** 5,7 GB de memória de título "inteira" por trás de 0,66 GB de texturas na placa (log). É a segunda cópia de textura na PC (a console só tem uma). Dropar depois do upload exige que o título nunca releia (empacotamento de níveis no mesmo espaço, `tiles.rs:5-30`; hash de conteúdo em views não vigiáveis, `texture.rs:1-12`). *Teto 3–4 GB; risco alto; não recomendado antes de 1/2.*
4. **Cópia de dois lados (4):** 523 MB de staging L0 extra + `before` VRAM. *0,3–0,5 GB* usando anel de upload por frame em vez de staging cheio.
5. **`send_spare`+scratch+spare+mesh retiring (9):** 0,5–0,9 GB; F1 provou que cortar sozinho não rende (#84).
6. **Heap do processo (10):** 1,45 GB em 1,1 M blocos; alocador por arena / `mimalloc` e vetores `copied` por página podem dar 0,3–0,6 GB (estimativa).
7. **Snapshots (5):** commit inflado por `Vec::with_capacity(len)` mesmo com 64 KiB tocados (204 MB residentes; commit maior). Trocar por snapshot por peça/sparse. 0,2–0,5 GB de **commit**.

Ordem de retorno × risco: 2 (driver) > 1 (in place por blocos) > 7+4+6 > 5 > 3.

## 6. Proposta: novo modelo de memória

### 6.1 Princípios
- **Uma verdade por byte do título**: backing em **seção `SEC_COMMIT` em blocos** (ex.: 16 MiB), com *view* para o título (VA do console) e *heap* D3D12 aberto sobre a **seção** (`OpenExistingHeapFromFileMapping`) → nada trava, não precisa de visão extra, o título pode desmapear à vontade.
- **Granularidade de commit controlada**: seção por bloco criada **no primeiro map** de qualquer fatia dela (commit lazy por 16 MiB, não por 64 KiB, nem 4,7 GB de uma vez). Resolve o veto do #84/§9.9 ("SEC_COMMIT commitaria 4,7 GB").
- **Fatias contíguas**: `XMemAllocatePhysicalPages` devolve números de página que **nós** escolhemos; estender `arrange` (`xmem.rs:1161`) para dar ao título fatias do mesmo bloco em ordem de endereço de VA (só viável se a ordem de map for conhecida; senão `AllocatePhysicalPages` já aloca por demanda no primeiro map).
- **Buffers colocados por bloco** (`place`, `inplace.rs`), sem tile mapping (regra 3), com `bias` (já existe em `Placed`).

### 6.2 Módulos
- **Novo `crates/victory-gpu/src/vmem/`** (não editar `shadow.rs`, que passa de 280 KB e tem teto de 640 KiB): `chunks.rs` (tabela VA→bloco, `BTreeMap<u64, Chunk{handle, view, heap, state}>`), `director.rs` (política: orçamento de L0, quais blocos abrir, LRU), `stats.rs`.
- **`hle/xmem.rs`**: trocar o criador de seção do pool (`XMemAllocatePhysicalPages`, l.659-704) por **seção por bloco on-demand**; `Slice` passa a `(chunk, index)`; manter `PAGE_FREE` sem reuso.
- **`gpu/shadow.rs`**: `make_loose`/`Shadow::new` chamam `vmem::try_place(start,len)` antes de qualquer cópia (hoje `port::place_for` + `inplace::place_for`, l.5898-5905) → `Shadow::placed` (já existe, sem snapshot/refresh).
- **`gpu/host.rs`**: sem mudança de API; `sysmem.rs` conta `Placed` separado.
- **`gpu/list.rs`** (item 2 do §5): `AllocatorRing` por fence com `reset` depois de a GPU terminar; dimensionar por p95 do frame; abandonar `IDLE_MOST`. Isolado do resto: **pode ser feito antes e independentemente**.

### 6.3 Migração por etapas (cada uma com chave de A/B no `VICTORY_AB`, 1 run cada)
1. **E0 (offline, 0 risco):** log do que mapeia hoje por bloco de 16 MiB: % do bloco com páginas mapeadas, hot/cold, quantos blocos tocados. Valida o commit extra de `SEC_COMMIT` em blocos (conta, sem mudar nada).
2. **E1 (médio, independente):** anel de alocadores (§6.2) — alvo 2–4 GB. Critério: WC cai ≥1,5 GB, fps ≥ base.
3. **E2:** seção `SEC_COMMIT` em blocos **só para o trecho já em port 1** (hoje 185 MB abaixo de 4 GiB): troca `OpenExistingHeapFromAddress1` por `OpenExistingHeapFromFileMapping` e remove a visão extra; confirma que "compartilhada +0,4 GB" some e que o heap não trava páginas.
4. **E3:** estender a todo o pool **acima de 4 GiB** (tirar `end<=LOW`, `port.rs:109`) com `MOST` subindo para o bloco; janelas dentro dos blocos viram buffers colocados; fallback para cópia quando houver buraco **não mapeado** (hoje 44%): preencher buracos com "página zero" de um bloco-zero compartilhado ou aceitar buraco não lido (buffer não lê fatia não mapeada → lê o que a seção tiver; é o mesmo conteúdo que o título teria).
5. **E4 (opcional):** memória privada não-pool (`VirtualAlloc2` de 0x42000, ~3 GB "heaps do título") passa a ser **seção em placeholder** (como o pool) em vez de privada — perde `MEM_WRITE_WATCH`, mas in place não precisa dele; as guardas só valem p/ o que ainda é cópia.
6. **E5 (alto risco):** soltar fonte de texturas já subidas (§5.3).

### 6.4 Riscos (e o que a evidência diz)
- **PCIe/ReBAR:** leitura de geometria e UAV em L0 via PCIe 3.0 x16 (~12 GB/s). Em ~130 ms/frame são ~1,5 GB/frame de teto. O port 1 já roda assim para 185 MB. Risco concreto: escrita UAV/atomics em L0 por bloco grande; manter cópia VRAM (dois lados) para os poucos buffers UAV pesados (`card_for`).
- **Device removal:** nunca `UpdateTileMappings` em heap de host (`inplace.rs:34-36`). O modelo não usa.
- **Hard faults:** L0 aberto não paga working set nosso se for seção (regra 1), mas a GPU lendo página de seção **trimada** força o VidMm a trazê-la (hard fault dentro do submit). O mapa de blocos precisa de `VirtualLock`/`MEM_RESIDENT` apenas para o conjunto quente; blocos frios ficam fora do heap aberto.
- **Orçamento DXGI:** heap aberto conta como compartilhado (budget ~7,4 GB; 80% = freio, `host/shared_pressure.rs`). Abrir 4–5 GB de blocos **sozinho** estoura o freio; o diretor precisa limitar o aberto a ~1,5–2 GB e tratar o resto como cópia/lazy.
- **Premissa "ninguém lê o que o submit não rodado escreve"** (`inplace.rs:60-75`): precisa do `LATE_WAIT` desligado (base atual).
- **Comissão:** 28,5 de ~35 GB; cada bloco SEC_COMMIT extra adiciona commit imediato. Medir com E0.

## 7. O que NÃO fazer (evidência)
- Cortar spare/scratch/send sozinhos (F1, #84): Windows enche o working set do título; churn derrubou o fps (6,2 → 4,8).
- Grade fina de janelas (`WINDOW_KB=1024` + `TAILS=1`): mais janelas sobrepostas (+1,5–2 GB, #91/B3.0).
- `SEC_COMMIT` da pool inteira de uma vez, ou abrir `OpenExistingHeapFromAddress` em memória que o título ainda desmapeia (trava; erro 87).
- Tile mapping em heap L0 (remove o device).

## 8. Lacunas (o que eu não consegui provar)
- Não há medição de quanto do "privado 16,1 GB" é seção mapeada vs privada pura; a soma de §9.9 (~7 GB "do título") é resíduo, não medida.
- Não há dado de **commit por bloco de 16 MiB** do pool; E0 resolve.
- O log atual não imprime `freed_still_held_mib` depois da carga (a última linha é a do início, 702 MB); como o título não chama alloc/free depois, `freed=0`.
- O custo real de leitura PCIe por frame em L0 para as janelas grandes é desconhecido (só 185 MB testados).


## 9. Curva de RAM nos runs 2A–3A2 (2026-12-06, offline, só leitura de log)

Fonte: linha de 10 s `vram: process memory` (privado, working set, non_local), `card memory ledger`, `texture pools/zombies/kept cleanup`; sampler de sistema `mem-f0.csv` (único com RAM livre do sistema). Scripts em `/mnt/project-files/analise-ram-curva/`. Runs: 2A, 2B, 2C, 3A2 + 3B (`p3-2`), 3P e 20 runs antigos com a mesma linha.

**Veredito: patamar alto, não vazamento.**
- Privado: ~4,5 GB no boot, ~8 GB no menu, salta +6–7 GB em 10–20 s na entrada da cena (t≈100–140 s) e fica em 17–18 GB. 2B (469 s) fica em 18,1 GB de t=320 em diante. 2A/2B/2C/3A2 sobem igual (3A2 16,7 GB aos 133 s).
- Run longo `c1-spin100` (94 min): 17,0–18,0 GB o tempo todo, 18,8 GB no fim (non_local sobe a 6,4 GB nos últimos 8 min). O lado CPU cresce 6,66→6,91 GB em 90 min (~+3 MB/min); L_used +0,23 GB. Creep desprezível para runs de minutos.
- **Decomposição empírica:** `privado ≈ R + L_used (ledger da placa) + non_local_used`, com **R = 6,6 GB** (médias por run 6,3–7,0; picos 6,0–7,3) em 12 runs, em qualquer estado (Normal/Tight/Critical). R é o título (~6 GB, `used_mb=6018` de `limit_mb=7776`) + heap nosso. É ajuste, não prova de API (mem-f0.csv: privado 17,8 vs 6,6+5,3 VRAM+6,7 compartilhada = 18,6; sobra ±0,7 GB).
- No cenário típico (2B, t=469 s): privado 18,1 = R 6,8 + VRAM 5,45 + compartilhada 5,85. **A placa responde por ~11 GB dos 18**; o working set é só 4–12 GB (o SO apara o que não é tocado).
- O Critical **não** causa o salto: c2-spin300 e c3 (só Tight) têm o mesmo privado (17,05 GB) e non_local 5,7 GB. O que sobe é a **cena**.
- O 3A2 não é anômalo no log do jogo: 2A/2B/2C/0B/421 também têm 60–90 s abaixo de 5 fps após a entrada da cena (10–12 de 17 janelas de 5 s); o 3A2 é a cauda (1 frame de 36,6 s).

**"Swap 30 GB" do breakpad é commit, não paginação.** `swap.total=40,78 GB` = limite de commit (RAM 16,67 + pagefile ~24); `swap.free=10,67` = commit disponível; commit do sistema 30,1 GB. Nunca esgotou (sobram 10,7 GB). O problema é a RAM **física**: `mem-f0.csv` fase 0 MB de lastro: avail média 585 MB (mín 275), commit do sistema 30,4 GB, **outros processos 13,5 GB de commit** (constante), pages_in média 7,4 mil/s (~29 MB/s, pico 110 MB/s de saída na rampa), faltas do jogo 20 mil/s, pagefile 12%. Com +2 GB de lastro: WS do jogo cai a 3,6 GB e faltas sobem a 44 mil/s (fps não mudou — conclusão do F0).
- O breakpad de 3A tem free 10,7 GB (crash no boot); 3B (`p3-2`) e P (`p3-3p`) morreram em 92 s e ~80 s com privado 9,5 e 10,6 GB, **antes da rampa** — não há dado de RAM livre desses runs, nem prova de que tinham menos RAM que o 3A2.

**Quem segura (o que o log mede):**
| Item | MB | Onde | Obs |
|---|---|---|---|
| Título (memória virtual dele) | ~6000 | R | `used_mb=6018` |
| Texturas "inteiras" por trás da placa | 5567 no título p/ 684 na placa | dentro de R | fonte continua na RAM |
| VRAM (ledger) | 5250–5450 | local | targets 1300–1600, texture_pool 1456, committed_textures 580–660, frame_buffers 503–523, scratch 140, slack ~1170 |
| non_local (compartilhada) | 5000–6500 | L0 | **composição NÃO medida no log**; sobe 1,1→5,5 GB na entrada da cena |
| Texturas ociosas "só slots seguram" | 1200–1425 (14–17 mil slots; 800–1000 MB pooled + 411–422 MB committed lidos "never") | VRAM/L0 | KEPT_CLEAN desligado; "never" são lidas bindless (encerrado) |
| Staging de textura | 128 | L0 | pequeno |
| Zumbis de textura | 0 | — | não é vazamento |

**Cortes (MB estimados, risco):** ver mensagem da thread; a ordem é (1) fechar apps em segundo plano e logar RAM livre (0 código), (2) contador de bytes L0 por categoria na linha de 10 s + avail/commit do sistema (código pequeno, risco ~0), (3) anel de alocadores de lista (2–4 GB de non_local, estimativa antiga de §5 item 2, não remedida). Resolução menor NÃO entra (usuário fica em 1280x720).
