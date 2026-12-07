# DESIGN-MODULO-B-VMEM.md — uma única cópia da memória do título (`vmem/`)

> **Data:** `2026-12-03` · **Estado:** **B0 + B1 implementados (#131, offline, não commitados)** — ver §9; B2–B5 só desenho. Base: `rdna1` @ `c171619` + árvore não commitada #118–#129 (`D:\victory-belobug`).
> **Fontes:** [PLANO-REFATORACAO-ESTRUTURAL.md](PLANO-REFATORACAO-ESTRUTURAL.md) §2/§5 (Fase 0, #130), [estrutural/raio-x-ram.md](estrutural/raio-x-ram.md), [estrutural/wpr-placar-city.md](estrutural/wpr-placar-city.md), [DESIGN-JANELAS-RAM.md](DESIGN-JANELAS-RAM.md), DOCUMENTACAO §9.9 (censo `b3-inplace`), e leitura de `gpu/inplace.rs`, `gpu/port.rs`, `gpu/shadow.rs` (`loose`/`make_loose`/`Shadow::placed`), `gpu/list.rs` (`IDLE`, `recycle`, `fresh_list`), `hle/modules/xmem.rs` (`XMemAllocatePhysicalPages`, `Section`, `map`/`unmap`, `arrange`, `XMemVirtualAlloc`).
> *est.* = estimativa sem medição.

## 0. Resumo

Hoje a placa nunca lê a memória do título: lê **cópias** em memória L0 (janelas de 4 MiB e cópias de buffers), que a CPU mantém em dia (guardas, write-watch, refresh, snapshot, compare, copy-back). No mundo isso é **3.940 MB** de janelas (mediana #130), travados pelo VidMm, enquanto o título roda com working set de 5,8 GB, 441 MB livres e 11.866 hard faults em 244 s.

O Módulo B troca a cópia pelo original: **a memória do título passa a viver em seções `SEC_COMMIT` por bloco (chunk)**, e cada chunk que a placa lê vira **um heap D3D12 aberto sobre a seção** (`OpenExistingHeapFromFileMapping`), com buffers *placed* dentro dele. Nada é copiado, vigiado ou devolvido para essa memória; o título continua livre para mapear/desmapear (o heap é a seção, não uma view, e não trava páginas na abertura).

Pacotes (um run cada, exceto onde dito):

| Pacote | O que é | Risco | Ganho *est.* |
|---|---|---|---|
| **B0** | contadores de layout (só log, `VICTORY_PLACAR=1`) — vai junto no run do B1 | nenhum | decide B3/B4 |
| **B1** | anel de command allocators (independente do resto) | baixo | −0,4–0,6 GB do driver |
| **B2** | page pool em chunks `SEC_COMMIT`; port 1 passa a `OpenExistingHeapFromFileMapping` (prova) | médio | ~0 (prova); −185 MB de view nossa |
| **B3** | pool inteiro: late binding de páginas + janelas/buffers do pool *placed* + diretor de orçamento | alto | −1,2–1,8 GB de cópias |
| **B4** | memória privada gráfica do título (`XMemVirtualAlloc`) também em chunks de seção | alto | −1,5–2,3 GB de cópias |
| **B5** | limpeza: remover `INPLACE`, `port` antigo, guardas/watch do que ficou placed | baixo | CPU (watch/refresh) |

**Teto do módulo *est.*: −2,5 a −3,5 GB de L0 travada + 0,4–0,6 GB do driver**, sem perder a latência atual (as janelas já são L0: a placa já lê por PCIe hoje).

## 1. Números de partida

| Fato | Valor | Fonte |
|---|---|---|
| Janelas L0 (cópias) | **3.940 MB** mediana, máx 4.412, de 4.989 MB "nossos" na compartilhada | #130 |
| Compartilhada total / budget | 6.564 / 7.475 MB → **folga ~0,9 GB** | #130 |
| Não nossa (allocators/heaps do driver) | 1.653 MB; parte dos allocators ~1,09–1,15 GB com `LIST_REUSE_MOST=16` | #130, `list.rs:317-336` |
| Page pool do `xmem` | 4 seções (`3977+297+220+185 MB`), **4.679 MB**, 286–288 de 294 chunks de 16 MiB tocados e cheios | #130 |
| Custo de `SEC_COMMIT` no pool | **~130 MB** de commit a mais (veto antigo de 4,7 GB caiu) | #130 |
| Views do título | ~100 mil, mostram ~10 GB → **cada página em ~2,2 endereços** | #130 |
| Censo das janelas por tipo (run `b3-inplace`, 2.760 MB) | privada commitada inteira **12 %** · view do pool **com buracos 41 %** · privada não commitada inteira/guardada **46 %** · "um run de seção" e "espalhada" **0** (o `cover` devolve `Holes` antes de olhar o resto) | DOCUMENTACAO §9.9 |
| Commit | 28,5 de ~35 GB | raio-x RAM |

Aplicando o censo ao número de hoje: **~1,6 GB das janelas são do pool, ~2,3 GB de memória privada**. Por isso o módulo tem duas metades (B3 pool, B4 privada): só o pool não chega à meta.

## 2. Regras que o desenho respeita

Medidas (cabeçalho de `inplace.rs`, probe na RX 5600 XT):

1. `OpenExistingHeapFromFileMapping` aceita **só `SEC_COMMIT`** e abre **a seção inteira** (não há offset/tamanho) → **a granularidade do heap é o tamanho da seção**. Daí os chunks.
2. Abrir não trava nada (256 MiB: 0,2 ms, sem working set); views podem ser desmapeadas/remapeadas/protegidas com o heap vivo.
3. Um buffer *placed* vive dentro de **um** heap. **Tile mapping em heap de host remove o device**: nunca. Logo, um buffer só é placed se o trecho que ele cobre estiver em **um** chunk, contíguo.
4. Buffer precisa de `ALLOW_CROSS_ADAPTER`; textura só row-major 1 nível (texturas **ficam fora** do B).
5. O heap aberto **conta inteiro** na memória compartilhada do DXGI (`b3-inplace`: +0,4–0,5 GB). Acima de ~100 % do budget vem OOM `0x8007000E` e device removed (ERR do `err017-wait5000`). **O que se abre precisa de diretor com teto.**
6. `OpenExistingHeapFromAddress[1]` trava as páginas e bloqueia `VirtualFree`/`Protect`/unmap do título (erro 87): **não usar** para nada novo; o B2 tira o port 1 dele.

Lições que valem aqui:

- **F1 (#84):** cortar memória nossa sem tirar trabalho do título não rende (o Windows enche o working set). O B tira trabalho junto: some o refresh/guardas/compare/copy-back da memória placed.
- **`INPLACE=1` (b3-inplace):** cobria só 12 %; não repetir "abrir por endereço". O B cobre o pool e a privada **mudando o backing**, não abrindo o que existe.
- **Premissa do in place** (`inplace.rs:60-75`, `port.rs:46-51`): nada nosso na CPU lê, na submissão, memória que uma submissão ainda não rodada escreve. O port 1 já vive com isso na base; o B herda a mesma regra e os mesmos contadores (`port::filled`/`copied`). **Verificar no B3** o estado de `VICTORY_LATE_WAIT` no bloco de run atual (há thread `victory-late-wait` no WPR).
- **Não repropor:** `INPLACE` como estava, `WINDOW_TAILS`, `WINDOW_KB`, `RAM_PRESSURE_MB`, `LIST_POOL=0`, ReBAR, Paging Fence #101.

## 3. Arquitetura

### 3.1 Conceitos

- **Chunk:** uma seção `SEC_COMMIT` de `C` bytes (padrão 16 MiB, `VICTORY_VMEM_CHUNK_MB` ∈ {4, 16, 64}), criada **sob demanda** no primeiro uso de qualquer página dela. É a unidade de backing, de heap e de orçamento.
- **Estado de um chunk:** `Backed` (seção existe, título usa) → `Open` (heap D3D12 aberto, buffers placed vivos) → `Closed` (heap solto pelo diretor; o que estava placed volta a cópia na próxima pergunta). `Open ↔ Closed` muitas vezes; `Backed` até o fim do processo (o título nunca libera, `freed_mib=0`).
- **Placement:** `(chunk, offset, len)` + `ID3D12Resource` placed; é o `inplace::Placed` de hoje (`buffer`, `heap`, `gpu`, `bias`), sem mudança de forma. `Shadow::placed` (`shadow.rs:3409`) já o recebe; nada de `bind/views/draw` muda.

### 3.2 Onde mora cada parte

O `hle` já chama o `gpu` (`victory_gpu::title_memory_section/_view/_remapped/_unmapping`), então a regra é: **o `hle/xmem.rs` cria e mapeia seções; o `gpu/vmem/` abre heaps, decide e conta.**

```
crates/victory-gpu/src/vmem/            (novo; shadow.rs 283 KB e host.rs 533 KB não crescem)
  mod.rs        API pública ao resto do gpu e ao hle (abaixo)
  chunks.rs     registro: chunk id → {section, bytes, kind(pool|private), base VA (privada), heap Option, pins, last_frame}
  layout.rs     funções puras: VA → (chunk, offset); "este pedido é um run de um chunk?"; late binding (pool)
  director.rs   orçamento: teto de abertos, LRU por frame, fechar/reabrir; lê o ledger do placar
  place.rs      place(start,len,window) → Option<Placed>; remapped/unmapping → solta placements tocados
  stats.rs      linha de log por 5 s (B0 e depois)
crates/victory-hle/src/modules/xmem/    (xmem.rs tem 113 KB; o código novo vai em filho)
  chunks.rs     criação de seções por chunk, arena de VA para a "janela da seção" do DirectStorage
```

API (`gpu::vmem`):

```rust
pub fn chunk_made(handle: usize, id: u32, bytes: u64, kind: Kind, base_va: Option<usize>); // hle → gpu
pub fn chunk_view(at: usize, len: usize, id: u32, offset: u64);  // substitui title_memory_view para chunks
pub(crate) fn place(start: u64, len: u64, window: bool) -> Option<Placed>; // shadow chama antes de copiar
pub(crate) fn tick(frame: u64);  // sweep: diretor + log
// remapeamento: os ganchos existentes (title_memory_remapped/unmapping/splitting, watch.rs:3390-3640)
// chamam vmem::place::forget(at, len), como port::forget faz hoje.
```

Ordem de tentativa em `make_loose` (`shadow.rs:5908`) e no registro de buffer (`shadow.rs:5553-5560`): **`vmem::place` → cópia de hoje**. `port::place_for` e `inplace::place_for` saem no B5.

### 3.3 Pool (B2/B3)

Hoje: `XMemAllocatePhysicalPages` cria **uma seção `SEC_RESERVE` por chamada** e dá números de página `first + i*FRAMES` ligados fixo a `Slice{section, index}`; `map` faz uma view por run de slices consecutivas; `commit_shown` comita na primeira view.

Novo:

1. **Seções por chunk:** a chamada só reserva números. A seção de um chunk é criada (`SEC_COMMIT`, `C` bytes) quando a primeira página dele é mapeada **ou** escrita pelo DirectStorage. `Slice` passa a `{chunk: Arc<Chunk>, index}`; o loop "uma view por run consecutivo" de `XMemMapPhysicalPages` já corta naturalmente na troca de chunk. `commit()`/`commit_shown` somem (a seção já é commitada).
2. **Late binding (generaliza `arrange`, `xmem.rs:1165`):** número de página → slice é decidido no **primeiro uso**, não na alocação. Política *VA-colour*: na primeira view, a página recebe o slot `(VA mod C)/PAGE` do chunk associado ao bloco `VA / C` (cria-se o chunk e a associação se for o primeiro). Ocupado ou sem associação livre → qualquer slot livre (cai em cópia depois, como hoje). Isso faz uma janela de 4 MiB alinhada cair **num único chunk, contígua**, quando o título mapeia páginas frescas. Páginas escritas pelo DirectStorage antes de mapear ficam no slot "qualquer" (B0 mede quantas).
3. **"Janela da seção" do DirectStorage** (`Section::window`, `xmem.rs:421`): uma arena de VA reservada do tamanho do pool, com a view de cada chunk no seu lugar (`MapViewOfFile3` em placeholder). Mantém a aritmética `base + index*PAGE` e o ganho de não mapear por escrita.
4. **Placement no `gpu`:** `place(start,len)` pede ao mapa de views (`inplace::views`) o `cover`; aceita se o trecho que será lido for **um run de um chunk**: pedido com tamanho → `[start, end)`; pedido sem tamanho (root view, lê até o fim da célula) → `[start, fim da célula)`. Buracos **fora** desse trecho não impedem (ninguém lê; a cópia de hoje tem zeros lá). Um pedido posterior mais baixo na mesma célula reconfere; se não for run, a janela placed é solta e refeita como cópia (mesmo caminho do `forget`).
5. **Remapeamento:** `title_memory_unmapping/remapped` → `vmem::place::forget(at,len)` solta placements cujo trecho foi tocado (como `port::forget`); a próxima pergunta decide de novo (placed se ainda for run, senão cópia). B0 mede a taxa disso.
6. **Aliases:** a página em ~2,2 endereços é natural aqui: o placement é por **(chunk, offset)**, qualquer endereço que mostre o mesmo run reaproveita o mesmo heap.

### 3.4 Memória privada gráfica (B4)

Hoje: `XMemVirtualAlloc` = `VirtualAlloc2` privado com `MEM_WRITE_WATCH`, reserva grande e commit parcial (46 % das janelas estão em privada "não commitada inteira ou guardada").

Novo (só para reservas com bit gráfico, `flags & GRAPHICS`, fora do WC que a CPU não lê de volta — decidir no B0):

- A reserva vira **placeholder**; cada bloco alinhado de `C` bytes que o título comita vira um chunk (`SEC_COMMIT`) com view no lugar (`MapViewOfFile3` + `MEM_REPLACE_PLACEHOLDER`). Commit de um intervalo grande numa chamada → um chunk do tamanho do intervalo arredondado (para buffers grandes caberem num heap).
- `VirtualFree(MEM_DECOMMIT)` do título num chunk → `UnmapViewOfFile2(PRESERVE_PLACEHOLDER)` (o hook `title_virtual_free`, `xmem.rs:2050`, já intercepta). `VirtualProtect` em view de seção funciona.
- **Custo conhecido:** views de seção **não têm write-watch**. Para chunk privado `Open` isso não importa (a placa lê o original). Para chunk privado **fechado** pelo diretor, a cópia volta a depender de guardas (`watch.rs`, ~5 µs por write fault). Por isso o B4 só entra se o B3 mostrar que o diretor raramente fecha (abertos ≤ teto).
- Janela de 4 MiB alinhada sempre cai inteira num chunk de 16 MiB alinhado ao VA → placed garantido. Buffers que cruzam fronteira de chunk → cópia (B0 conta quantos MB).

### 3.5 Diretor de orçamento (B3)

- **Teto de abertos** `VICTORY_VMEM_OPEN_MB` (padrão *est.* 2.048; B0 refina). Entrada: ledger do placar (compartilhada DXGI, nossa, janelas). Regra: abrir um chunk só se `compartilhada + C ≤ 92 % do budget` **e** abertos + C ≤ teto; senão o pedido vira cópia (não espera).
- **LRU por frame:** chunk aberto sem pergunta há `N` frames (padrão 120) e sem placement preso por lista em voo → fechar (soltar heap; `ID3D12Device::Evict` não é necessário, o release basta). Nunca fechar no mesmo frame em que abriu (anti-churn, lição do `mesh_free`).
- **Prioridade de residência:** `SetResidencyPriority` dos heaps abertos = `NORMAL` (as cópias de hoje são `NORMAL`); integração com cotas do Módulo A depois.

## 4. Pacotes

### B0 — Layout em números (só contagem; vai no run do B1)

Extensão do `VICTORY_PLACAR=1` (release, sem mudar comportamento), linha a cada 5 s + resumo no fim:

1. **Janelas por tipo** (o censo do `b3-inplace` rodando sempre, barato: só o mapa de views em memória, sem `VirtualQuery` por janela): pool / privada / outra; MB.
2. **Pool, por célula de janela:** o trecho lido (`asked[0..1]`, ou até o fim da célula) é **run** de uma seção? quantos runs, quantos chunks distintos de 4/16/64 MiB; **simulação do late binding:** % das páginas da célula que estavam frescas (sem commit bit, `fresh` de `arrange`) no primeiro map.
3. **Remapeamentos** por célula por minuto (unmapping/remapped sobre células com janela viva).
4. **Privada:** reservas gráficas (tamanho, bit WC, bit GPU), tamanho das chamadas de commit, buffers do título que **cruzam** fronteira de 4/16/64 MiB (n e MB).
5. **Orçamento previsto:** MB de chunks distintos (4/16/64) que as janelas vivas tocariam = o que o diretor teria aberto.
6. **Allocators:** listas do título vivas × com host list presa × gravando × em voo (base do B1).

**Gate B0 → B3:** se ≥ 70 % dos MB de janelas do pool forem run (ou viráveis por late binding) em chunks de 16 MiB e o previsto aberto ≤ 2 GB, B3 segue como desenhado; se não, B3 cai para chunk de 4 MiB ou para só buffers do pool.
**Gate B0 → B4:** privada gráfica ≥ 1 GB das janelas e buffers cruzando fronteira < 10 %.

### B1 — Anel de command allocators (independente)

Problema: na submissão, a lista do título recebe na hora uma host list nova (`fresh_list` em `list.rs:453/506/593/671`), com allocator (+ prelude com o seu). As ~630 listas do título ficam **cada uma segurando um allocator no pico** entre frames. `REUSE_MOST=16` só limita o crescimento.

Novo (`gpu/list/allocators.rs`):

- **Separar allocator da host list.** A host list mantém só o `ID3D12GraphicsCommandList`; o allocator é **emprestado** no primeiro comando gravado depois do `Reset` (não no `Reset`, não na submissão) e **volta** no `recycle` quando a submissão aterrissa (`ran`), com `Reset()` do allocator ali.
- **Pool por classe de tamanho** (pequeno/médio/grande, pela memória que a última gravação dessa lista do título pediu: contador de comandos ou bytes de scratch já existentes). Um allocator grande nunca serve lista pequena; isso substitui o `reuse_most` (que fica como trava de segurança).
- Prelude: mesmo anel (classe pequena).
- Chave `VICTORY_ALLOC_RING=1` (padrão 0 no primeiro run), para A/B no mesmo exe.
- Conta esperada: allocators vivos ≈ gravando + em voo (*est.* 150–300) contra ~1.100 hoje.
- Testes offline: `allocators.rs` puro (classe, devolução só após fence, nunca dois donos) + WARP: 3 listas gravando, submetendo e reaproveitando allocators sem erro do debug layer.
- **Sucesso:** "não nossa" −400 MB ou mais, fps p50 ≥ 5,1, 0 ERROR. **Falha:** custo de CPU > 3 ms/frame no `list::reset`/primeiro comando.

### B2 — Pool em chunks + prova no port 1

- `hle/xmem/chunks.rs`: seções por chunk `SEC_COMMIT` sob demanda (3.3 itens 1 e 3), **sem** late binding ainda (números ligados na alocação, como hoje; o `arrange` do 32-bit continua).
- `port.rs`: em vez de view nossa + `OpenExistingHeapFromAddress1`, abre os chunks do heap de 32 bits por `OpenExistingHeapFromFileMapping`. Com 185 MB e chunk de 16 MiB a região vira ~12 heaps: **buffers do port que cruzam chunks** (o de 174 MB!) exigem chunk = região inteira → para o port, o chunk é a reserva de 32 bits inteira (uma seção de 185 MB, que é o que já é hoje, só que `SEC_COMMIT`).
- Medir no run: working set e páginas travadas depois de a placa usar o heap (a pergunta aberta da regra 2: **o VidMm trava páginas de seção quando o heap fica residente?**), compartilhada, fps igual ao base, `PORT_CONSTANTS` sem erro.
- **Sucesso:** mesmo fps, commit +≤ 200 MB, 0 ERROR, o título continua mapeando (≈100 mil views) sem custo maior (`map_costs`).

### B3 — Pool inteiro placed

- Late binding VA-colour (3.3 item 2), placement com trecho lido (item 4), `forget` em remapeamento (item 5), diretor (3.5).
- Mantém fora: texturas, buffers grandes "on the card" (`cards()`), janelas com `window_card_for`.
- Chaves: `VICTORY_VMEM=1` (pool), `VICTORY_VMEM_OPEN_MB`, `VICTORY_VMEM_CHUNK_MB`.
- Testes: `layout.rs` puro (VA-colour, run com buracos fora do trecho, alias em 2 VAs → 1 placement); WARP no molde de `port.rs::warp_a_stretch…` (seções em chunk, título remapeando no meio, placement solto e refeito).
- **Sucesso:** janelas do pool −1,2 GB ou mais, compartilhada ≤ base, hard faults/s ↓, fps p50 ≥ base, 0 ERROR/device removed.

### B4 — Privada gráfica em chunks

Como 3.4, só depois do B3 e do gate do B0. Chave `VICTORY_VMEM=2`.
**Sucesso:** janelas totais < 1 GB, RAM livre ≥ 1,5 GB, hard faults/s −30 %.

### B5 — Limpeza

Remover `VICTORY_INPLACE` e o caminho por endereço, o port antigo, e (onde todo o backing é placed) o refresh/guardas/snapshot dessa memória; abre caminho para o **G** (detile de textura em compute lendo direto da memória do título) e para R3.

## 5. Conta de orçamento (*est.*)

| | Hoje | Depois de B1+B3 | Depois de B4 |
|---|---|---|---|
| Janelas (cópias L0, RAM a mais) | 3.940 | ~2.300 | < 1.000 |
| Chunks abertos (páginas que já são do título, **não** RAM a mais) | 185 (port) | ~1.600–2.000 | ~2.000 (teto) |
| Allocators do driver | ~1.100 | ~500–700 | ~500–700 |
| **RAM física a menos** | — | **−2,0–2,2 GB** | **−3,3–3,9 GB** |
| Compartilhada DXGI (6.564 / 7.475) | 6.564 | ~6.100–6.600 | ~5.600–6.200 |

A compartilhada **não** cai na mesma proporção da RAM, porque o heap aberto conta inteiro: é o motivo do diretor. A métrica de sucesso é **RAM livre / hard faults / fps**, não a compartilhada.

## 6. Riscos e como matar cedo

| Risco | Onde aparece | Mitigação / critério de parada |
|---|---|---|
| VidMm trava páginas de seção ao residir o heap (vira o mesmo "travado" de hoje, só que no original) | B2 | medido no B2; mesmo se travar, a cópia some (RAM −). Parar só se o working set do título **subir** além do que as cópias liberam |
| Heap aberto estoura o budget compartilhado | B3 | diretor com teto 92 %; cópia como fallback, nunca espera |
| Página aparada lida pela GPU (fault dentro do submit) | B3/B4 | o heap residente segura as páginas; comparar WaitSem/PagingFence no RGP do próximo raio-x |
| Late binding não alinha (páginas escritas antes do map, remap constante) | B3 | B0 mede antes; fallback por célula |
| Escrita de shader em buraco do chunk cai em outra página | B3 | só se o shader escreve fora do que o título mapeou (no console seria fault); B0 conta janelas com buraco *dentro* do trecho lido = 0 exigido |
| Perda de write-watch na privada | B4 | B4 só com diretor raramente fechando; guardas cobrem o resto |
| Commit (28,5/35 GB) | B2/B4 | chunks sob demanda; pool +~130 MB; privada: só o que o título comita, arredondado a `C` |
| `LATE_WAIT` × in place | B3 | conferir no bloco de run; mesma regra do port 1 |
| Muitos heaps (pool 4,7 GB / 4 MiB = 1.170) | B3 com C=4 | padrão 16 MiB; 4 só se o B0 pedir |

## 7. Arquivos e limites

- Novos: `gpu/vmem/{mod,chunks,layout,director,place,stats}.rs`, `gpu/list/allocators.rs`, `hle/modules/xmem/chunks.rs`.
- Tocados (pouco): `xmem.rs` (allocate/map/unmap passam pelo filho), `shadow.rs` (2 chamadas: `make_loose`, registro de buffer), `list.rs` (empréstimo/devolução), `port.rs` (B2), `placar.rs` (B0), `host.rs` só para o `tick`.
- Policy 640 KiB/arquivo: ok (maiores tocados: `host.rs` 533 KB — evitar código novo nele; `shadow.rs` 283 KB).
- Gate offline de sempre (`cargo test` gpu/hle `--test-threads=1`, clippy, `cargo xtask policy`, `cargo build --release -p victory --features ab`).

## 8. Runs previstos

1. **Run 1 = B0 + B1** (`VICTORY_PLACAR=1` + `VICTORY_ALLOC_RING=1`), cidade, pilotando. Lê: allocators/"não nossa", fps, e todos os números de layout do B0.
2. **Run 2 = B2.**
3. **Run 3 = B3** (com o chunk escolhido pelo B0).
4. **Run 4 = B4**, se o gate deixar.

## 9. Implementado (#131, `2026-12-03`, sobre a árvore #129; não commitado)

### B1 — anel de command allocators (`VICTORY_ALLOC_RING=1`, padrão 0)

- **`gpu/list/allocators.rs` (novo):** `Lease` (allocator + classe), `Ring<T>` por classe (`Small` < 512 usos, `Medium` < 8.192, `Large`), `lease(device, classe)` (do anel se ligado, senão novo), `give_back(lease, usos)` (unsafe: só quem sabe que rodou; `Reset()` e volta ao anel, ou solta se a classe já tem `VICTORY_ALLOC_RING_IDLE`=64 ociosos). Política: um allocator só serve gravação da **sua classe ou maior** (o menor cresce; o grande nunca serve lista pequena). Contadores: vivos, feitos, soltos, emprestados, gravações devolvidas por classe; host lists por estado.
- **`gpu/host/rec.rs`:** o `Rec` (lista D3D12 do host, por onde passa todo comando) agora guarda o allocator e um estado `DORMANT` (sem allocator, conteúdo velho) / `OPEN` / `CLOSED`. O `Deref` (todo uso) **acorda** a lista dormente: pega allocator (classe = dica) e faz `Reset`. `close()` de dormente não faz nada; `runnable()` (submissão) abre e fecha vazia uma dormente; `park()` devolve o allocator ao anel (anel desligado = `reset()` de antes). Conta "usos" (load+store relaxed) para a classe.
- **`host.rs`:** `HostList` sem campo `allocator`; `make_list` usa `allocators::lease`; `reset()` = antes; **`park()`** (novo) e `give_back_allocators()`; prelude da host list (`ListPrelude`) sem allocator próprio com o anel: empresta um `Small` por submissão (`prelude_leases`), devolvido no `park`/`reset`. Submissão usa `list.list.runnable()`.
- **`list.rs`:** `recycle` (pouso) devolve os allocators **antes** de decidir se a lista fica no `IDLE` ou é aposentada; o reset do título vira `host.park()`; `detach`/`detach_parts` passam a dica de classe da gravação que saiu para a host list nova; `TITLE_LISTS` (listas do título vivas).
- **Desligado = idêntico ao de antes** (mesmos `Reset`/`Close`, allocator por lista).
- **Testes:** 5 puros do anel (classe, grande nunca serve pequena, menor serve maior, teto por classe, dono único) + 2 de GPU em `rec.rs` (3 listas × 4 rodadas: grava cópia, roda, confere bytes, `park`, regrava em allocator emprestado — 10 empréstimos, 3 criados no device real; dormente submetida roda vazia; anel desligado mantém o allocator).

### B0 — layout em números (`VICTORY_PLACAR=1`, só contagem)

- **`gpu/vmem/` (novo):** `mod.rs` (`Asked`), `layout.rs` (puras: trecho lido da janela, run num chunk, chunks tocados, forma das views, atributos WC/GPU; 4 testes), `stats.rs` (registro de reservas privadas vindo do `hle`, remapeamentos por célula de 4 MiB, linhas a cada 5 s **numa thread própria**).
- **Ganchos:** `shadow::window_asks()` (janelas com `asked`/sem tamanho/placed), `inplace::section_pieces()` (peças de seção das views, juntando as contíguas; 1 teste), `watch.rs` (`title_memory_remapped/unmapping` → `vmem::remapped`, `title_memory_freed` → `vmem::freed`), `placar::lines` → `vmem::line()`. HLE: `xmem/census.rs` (novo: páginas no map frescas / mapeadas antes / só escritas pelo DirectStorage, já no slot VA-colour de 16 MiB; tamanhos de commit), `XMemVirtualAlloc` → `victory_gpu::title_virtual_reserved` + `census::committed`, map e scatter → `census::mapped`, `placar_line` → `census::line`.
- **Linhas novas** (todas `placar vmem …`):
  1. `windows`: total; já in place; **pool** (trecho lido; um run / páginas espalhadas / buraco dentro do lido / buraco só fora); **privada** por atributo (plain/WC/GPU/ambos); outra.
  2. `chunks of 4/16/64 MiB`: MB e % das janelas do pool cujo trecho lido é **um run de um chunk**; chunks que as janelas abririam (pool, privada) e **MB previstos abertos** → **gate B0→B3** (≥ 70 % em 16 MiB e ≤ 2 GB).
  3. `remaps`: maps/unmaps por minuto, quantos sob janela viva, por célula por minuto.
  4. `title buffers`: privados cruzando borda de 4/16/64 MiB (n, MB, %) → **gate B0→B4** (< 10 %); do pool, quantos são um run de um chunk; reservas por atributo.
  5. `lists`: listas do título vivas; allocators (vivos, ociosos por classe, feitos, soltos, emprestados), host lists dormentes / gravando / fechadas-em-voo; gravações por classe.
  6. HLE (10 s): `pages mapped since the start` (frescas / mapeadas antes / só DirectStorage / já no slot VA-colour) e commits por tamanho.

## 10. Resultado do run 1 (#132, `2026-12-03`)

- **B1 reprovado na memória:** "não nossa" `1.708 MB` p50 (#130: `1.653`), fps igual (`5,1`). Allocators vivos caíram para `640–1.180`, mas ~`510` host lists ficam **fechadas esperando submissão/em voo** (não ~150–300) e o anel cria ~`340` allocators/s (classe small vazia, medium/large cheias). A hipótese "allocators = ~1,1 GB da não nossa" não se sustenta. `VICTORY_ALLOC_RING` fica **0** (padrão).
- **Janelas = 89 % pool** (não 41 %): a metade "privada" (B4) é só ~350 MB → **B4 descartado** (e 51 % dos bytes de buffers privados cruzam 16 MiB).
- **B3 como desenhado reprovado:** só **3–5 %** das janelas do pool têm o trecho lido como um run num chunk (4/16/64 MiB); **87 % têm buraco no que é lido** (88 % das janelas são pedidas sem tamanho → trecho = até o fim da célula; e o % cai ao longo do mundo: o título desmapeia sob janelas vivas). Abrir o que as janelas tocam = **4,5 GB** (quase o pool todo), acima do teto de 2 GB. Late binding VA-colour alcançaria só as **32 %** de páginas frescas (67 % são recicladas).
- **Pergunta em aberto (barata):** quanto dos "buracos" é de janelas **velhas** (não pedidas há N frames) ou de root views cujo tamanho real é pequeno. Um contador "só janelas pedidas no último segundo" responderia sem código grande.
- **Resposta (run 2, #134):** as janelas do pool pedidas no último 1 s são `95 %` delas (`582` / `2,37 GB` p50 no mundo) → **não são janelas velhas**; `87 %` são root views e quase todas têm buraco; run num chunk de 16 MiB = **`7 %`** dos bytes (gate ≥ 70 %). **B3 morto.** Só caberia `~72 %` se as root views lessem até 64 KiB — premissa não provada e perigosa (leitura fora do aberto), não seguir.
