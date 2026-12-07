# Raio-X do caminho de comandos da CPU (VIctory, `D:\victory-belobug`, branch rdna1)

Escopo: só leitura. Caminhos relativos a `crates/victory-gpu/src/` salvo indicação. "#nn" = linha do `ROADMAP.md`/`DIARIO-HISTORICO.md`. Números marcados **(est.)** são estimativas minhas, não medidas.

## 0. Resumo honesto

- Não existe parser de PM4. O título (D3D12.X) chama métodos da nossa vtable; cada chamada é traduzida na hora numa lista D3D12 do host (`lib.rs:1-10`, `list.rs:1-10, 109-115`).
- O custo não está na API D3D12 do host. `D3D ExecuteIndirect` mede 1,6 ms/frame (#61). Está na nossa lógica de tradução: bind de estado (`bind: tables` 7.138 chamadas × 15 µs ≈ 107 ms de thread/frame, #63/#69), `execute_indirect` 3.700 chamadas × 44 µs (~163 de ~257 ms, #61) e consultas a registros globais.
- A cópia (rascunho) de estado é refeita por draw. O que existe de memória por lista (`fresh_tables`, `root_srv_slots`, `epoch`) é remendo local, não um modelo de "estado traduzido com geração".
- Teto realista para a CPU: o "sem nada nosso na fila" é ~15–25 ms/frame (`PLANO-GPU-FPS.md` §8b). A GPU real faz 110–130 ms de 135. Qualquer refactor da CPU só rende até esse teto: +12–20% de fps no melhor caso, **+5–10% (est.)** no realista.
- Fora da CPU, ~145 ms/frame de tempo de thread de gravação (#68) são faltas de página, preempção e bloqueio dentro de driver, não código nosso (WPR #79). Locks globais são problema menor.

## 1. Caminho por chamada: do título ao D3D12 host

### 1.1 Entrada (nada de PM4)
- A lista tem `put` e limites zerados, então o código inline do título nunca escreve pacotes e sempre cai no método (`list.rs:112-114`, `lib.rs:5-6`). A tabela de funções fica em `list.rs:2607` (`LIST_FUNCTIONS`).
- Endereços GPU do título são endereços CPU, porque a memória é unificada. Os argumentos chegam por ponteiros do título (`items()`, `list.rs:1886`).
- O modo `VICTORY_THIN=1` (`list/thin.rs`, 943 linhas) só anota argumentos num stream e traduz em threads `victory-list-N` (`thin.rs:1-35`, `thin.rs:328`). Foi descartado no #53 (GPU 103→181 ms, copy-back 38→118 ms) e está desligado.

### 1.2 Setters (baratos)
- `set_table`, `set_view`, `set_constants`, `vertex_buffers`, `index_buffer` e `heaps` só gravam em `State` (`list.rs:1921-1987`, `draw.rs:1377-1416`). Custo medido: ~0,1 µs, ~7 mil/frame (#61).
- Custo fixo por chamada que usa `with_state`: `flush_mesh` (atomic), `Mutex<State>` por lista, sem contenção (`list.rs:165-193`).
- `targets()` aloca um `Vec<u64>` por chamada (`list.rs:1997-2003`). `set_targets` tem cache de bind (`draw.rs:1418-1423`).

### 1.3 `draw`/`draw_indexed`/`dispatch` (`draw.rs:4679-4822`, `3181`)
Contadores globais por draw (todos RMW em linha de cache compartilhada entre 5 threads): `DRAWS` (`list.rs:2096`, `2198`), `DRAWN`/`DROPPED` (`draw.rs:4710, 4714`), `next_epoch()` (`host.rs:8019-8021`, chamado em `changed_something`).

`prepare_with` (`draw.rs:1777-1870`):
1. `host_pipeline(this)` (`pipeline.rs:650`, `pipeline/make.rs:403`: 2 atomics).
2. Para cada slot de vertex buffer usado (`draw.rs:1807-1824`):
   - `shadow::find_any` (`shadow.rs:5480-5517`). Caminho rápido: cache thread-local `FOUND` (`shadow.rs:5340-5370`), com 2 loads SeqCst, `fence`, `Weak::upgrade` e clone de `Arc`. Em falha: `BUFFERS` RwLock + BTreeMap.
   - `shadow.refresh` → `HostList::defer_refresh` (`host.rs:7429-7442`): lock de `deferred` + `HashSet::insert` por slot por draw.
   - `IASetVertexBuffers` incondicional (`draw.rs:1826-1830`), sem comparar com o draw anterior.
3. Índice: mesmo `find_any` + `refresh` + `IASetIndexBuffer` (`draw.rs:1831-1844`).
4. Por target, `ensure_state` (`list.rs:1035`) → `HostList::transition` (`host.rs:6849-6874`):
   - `resource::host_copy` → `hosted()` (`resource.rs:1615-1621`: `Mutex` por recurso + clone de `Arc`);
   - `states: Mutex<HashMap>` (`host.rs:6859`).
5. Depth: `twin_use` (`host.rs:6920-6986`) faz até 2 `hosted()` + `twins: Mutex<HashMap>`. Em seguida `ensure_state` de novo (`draw.rs:1849-1867`).

`bind_as` (`draw.rs:1883-2186`):
- Já guarda em cache por lista: `SetDescriptorHeaps` só quando muda (`1913`), root signature só quando muda (`1966`), PSO só quando muda (`1992`). Isso é bom e deve ser o padrão para tudo.
- `early_textures` roda a cada draw gráfico e mexe em atomics estáticos (`2472-2516`, `FRAME.swap`).
- Por estágio:
  - `stage.translated()`, `STORES.set`;
  - `tables()` (ver 1.4);
  - `memory_ready` se o shader lê memória por endereço (`2020-2033`; mutex global `MEMORY`, `memory.rs:928`, e varredura heurística de todas as constantes raiz em busca de endereços, `memory.rs:963-`);
  - `user_data` reconstruído (`2036-2060`) e `SetGraphicsRoot32BitConstants` **incondicional** (`2067-2073`), sem diff contra o draw anterior;
  - root SRV/UAV: `root_srv_table` (`2312-2387`) cria 1 slot dinâmico por endereço por lista (`HashMap` com SipHash, `draw.rs:445-452`), mas **a cada draw** faz `refresh(list, a, s.left(a))` (lock + `HashSet`) e `SetGraphicsRootDescriptorTable`.

### 1.4 `tables()` (`draw.rs:4347-4611`), o maior consumidor de CPU (92,7 ms de CPU de thread/frame, #69)
- Por grupo: `needs_snapshot` (`4357-4364`).
- Tabela com CBV ("fresh"):
  - `RecordHash` sobre os n×12 bytes de registros da tabela, **a cada draw** (`4419-4427`);
  - lookup em `fresh_tables` (`4430`);
  - se já feito nesta lista e a `epoch` não mudou (`ready_once`, `4435-4444`), devolve o offset. Senão relê **todas** as entradas via `readable()` (`4447-4463`).
- Tabela nova:
  - `host.dynamic(n)` (`descriptor/host.rs:1893-1947`): `Mutex` por heap (`next`, `1901`), varredura linear first-fit sobre `taken: Vec<bool>` de até `DYNAMIC = 1<<18` posições (`1624`, `1915-1926`);
  - por entrada: `make_listed` (`2913-2956`: thread-local `ListViews`, 2 lookups em `HashMap` (`2928`, `2945`), `CopyDescriptorsSimple(1)` (`2960-2968`), gêmeo raw se couber, `keep` com `Mutex` por slot + clone de `Arc`, `3010-3019`);
  - ou `make_at`/`constant_at`/`constant_raw_at` (`2898`, `3156-3244`: 1–2 `Create*View` + 1–2 `CopyDescriptorsSimple`).
- CBV fora do modo "in place": `scratch_held` + `defer_constants` + cópia dos bytes na submissão (`draw.rs:4570-4576`, `host.rs:7413`). Com `PORT_CBV=1` (base): view raw em memória do título, sem cópia (`draw.rs:4558-4565`).

### 1.5 `readable()` (`draw.rs:5365-5448`) — o "scan" por entrada de tabela
Equivalentes dos nomes citados no pedido: não existem `readable_as`/`declared_by`; o que existe é `readable()` + `Shadow::refresh` + `gpu_writes`.
- `placed_texture(view)` (`descriptor/host.rs:5029-5041`) → `resource::texture_at` com `Mutex` **global** `PLACED_TEXTURES` e chave de 14 palavras (`resource.rs:3312, 3329`). Depois `want_level` → `texlate::viewed` com `Mutex` **global** `PARTLY` (`resource.rs:1441`, `texlate.rs:58`).
- `buffer_copy` + `refresh` (`5371-5372`).
- SRV de textura:
  - `alias_of` (`resource.rs:1509`), `host_copy` (lock + `Arc`);
  - `texture::upload_from` (`texture.rs:737-760`): `Mutex` **global** `HOST_WRITTEN` com `HashSet` (`739-743`), 2× `first_use` (lock de `deferred` + `HashSet`, `host.rs:7807`) e outro `host_copy`;
  - `twin_use` + `ensure_state`.
- UAV: `texture_written`, `twin_use`, e para buffer `gpu_writes` → `defer_gpu_write` (`shadow.rs:3481-3509`, `host.rs:7449-7460`), com atalho para memória write-combined (`shadow.rs:3497-3507`).

Resultado: um draw com 6 SRVs de textura faz, em estimativa, ≥ 18 aquisições de lock (3 `hosted` + 1 `HOST_WRITTEN` + 1 `PLACED_TEXTURES` + `deferred`/`states`), mesmo com tudo já "pronto" na lista. A memória por `epoch` só ajuda o caso `fresh table` repetido.

### 1.6 `execute_indirect` (64% do tempo, #61)
- `draw.rs:4910-5170`: `find_any` ×2, `refresh`, `batched`/`bound` (passe compute de clamp por registro), fallback de malha (RDNA1 não tem mesh shader: 2 passes + chunk de scratch de 16 MiB por lista, `draw.rs:3987-`), e só então `ExecuteIndirect`.
- Depois de cada clamp o código zera `host_pipeline`/`host_roots[1]` (`draw.rs:4897-4898, 5071-5072`), forçando rebind de PSO e root signature no próximo draw.
- As chamadas lentas (142 de 2.210 valem 57 ms) são esperas fora da CPU: criação de buffers/chunks D3D12 (#63, #69). O fallback de malha já foi atacado (P2 `MESH_BATCH=8`, `INDIRECT_BATCH=2`).

### 1.7 `close`/`reset`
- `close` (`host.rs:6714`) espera a thread `aside` (`take_coming`, `6753-6763`): 13,8 ms/frame fora da CPU (#68).
- `reset` (`list.rs:867-904`, `host.rs:6781-6831`): `VALUE_WAITS` é um `Mutex<Vec>` **global** com `retain` a cada reset (`list.rs:874-877`, `2296`). Depois limpa 6 mutexes da lista e faz `allocator.Reset` + `list.Reset`.

### 1.8 Locks globais no caminho quente

| Registro | Onde | Uso |
|---|---|---|
| `HOST_WRITTEN` Mutex | `texture.rs:553, 739` | por SRV de textura por draw |
| `PLACED_TEXTURES` Mutex | `resource.rs:3282, 3312` | por view de textura placed |
| `texlate::PARTLY` Mutex | `texlate.rs:58` | por `want_level` |
| `VIEWS` RwLock | `descriptor.rs:1125, 1572-1581` | por entrada de tabela (RMW no contador de leitores) |
| `SHADER_HEAPS` RwLock | `descriptor.rs:132, 139` | por `Create*View` do título (`mirror`) |
| `BUFFERS`/`LOOSE` RwLock | `shadow.rs:5321, 5814` | só no miss do `FOUND` (o `LOOSE.write` longo foi corrigido, `shadow.rs:5895`) |
| `HostHeap::next`, `textures`, `kept[]`, `made.locks[]` | `descriptor/host.rs:94, 172, 175, 209` | tabelas dinâmicas e fila de texturas |
| `MEMORY` Mutex | `memory.rs:928` | cada dispatch de builder (centenas/frame) |
| `VALUE_WAITS` Mutex | `list.rs:2296, 874` | cada reset |
| `Host.submitted` Mutex | `host.rs:5857` | uma submissão por vez, do preparo ao copy-back |
| contadores `static AtomicU64` | `list.rs:2198`, `draw.rs:747, 1091`, `host.rs:8019` | por draw |
| ~12 `Mutex` por `HostList` | `host.rs:1351-1414` | sem contenção, ~20 ns cada |

Evidência de contenção medida: `FOUND` foi criado porque a busca consumia 7% do tempo das threads de gravação (`shadow.rs:5340-5345`). O `quick` de `mirror` existe porque era 15% (`descriptor/host.rs:3381-3383`). A janela `LOOSE` prendia 40–62 ms (`ANALISE-TIMELINE-CPU.md` §2A, corrigida em `bfaa455`).

## 2. Descriptors: espelho, não alias

- O título escreve registros de 12 bytes `[VIEW_TAG, i, geração]` na própria heap dele, via `Create*View` (`descriptor.rs:1532-1541`) ou copiando bytes crus. A heap host é criada tardiamente (`descriptor.rs:83-104`).
- **Por escrita de API:** `record()` → `mirror(handle)` (`descriptor.rs:138-164`) → `HostHeap::mirror` (`descriptor/host.rs:3361-3526`). Busca linear em `SHADER_HEAPS` + `pending` Mutex. Há atalho `quick` por slot (`3384-3390`).
- **Por cópia crua:** a thread `victory-heap-sync` (`descriptor.rs:220`) usa write-watch para achar páginas alteradas (`sync_heaps`, `descriptor.rs:372`+). Medido em sessão antiga (`play-1125-0203`): 230 páginas e **470.000 slots** olhados em 30 submissões por frame (`descriptor.rs:177-181`). O submit ainda espera por isso 4,5–5,2 ms/frame (`port_journal.rs:6-9`).
- **Cada slot espelhado** vira 1 `Create*View` num heap staging thread-local + 1 `CopyDescriptorsSimple(1)` para o heap visível (`descriptor/host.rs:3249-3281`, `2898-2906`). Buffers ganham também um gêmeo raw (2 creates + 2 copies). Nenhuma cópia é agrupada em `CopyDescriptors` com várias faixas.
- **Tabelas por draw:** tabelas com CBV viram "frescas" por lista nos slots dinâmicos (`draw.rs:4481-4609`). Cada entrada é copiada de novo. Fatos: 12.500 tabelas/frame na cutscene de abertura (`draw.rs:656-659`), 15.942 num frame da cidade (`queue.rs:169-171`). Total de `CopyDescriptors` por frame: **não medido**; estimo dezenas de milhares de cópias unitárias **(est.)**. Falta um contador.
- Não há aliasing da heap do título: os registros do título não são descritores D3D12, então o heap host é sempre uma réplica.

## 3. Modelo de threads

Threads do título (código inline, chamam nossa vtable): 5 de gravação (3152, 22380, 16764, 18304, 15744), coordenador 6528, `title-main` 5544 e a thread de submit/present 1120 (`ANALISE-TIMELINE-CPU.md` §1). Nosso código roda **na thread do título**. Os "30 ms esperando as threads de gravação" são o título, não nós.

Threads nossas:
- `victory-late-wait` (`host.rs:3569`, `late_helper` 3507): espera a fence, `settle` + `land()`.
- `victory-relay` (`host.rs:3579`, `relay_worker` 3677): pouso em ordem e copy-back (~19 ms).
- Pool de pouso `land` (`land.rs:240`) e `victory-wide-N` (`shadow.rs:1603`).
- `victory-heap-sync` (`descriptor.rs:220`) e `victory-aside` (`host/aside.rs:66`).
- Trabalho de textura: `uploads ahead N` (`texture/ahead.rs:186`) e `texture store` (`texstore.rs:109`).
- Compilação de pipelines: 3 workers (`pipeline/make.rs:680`).
- `card-clock`/`card-awake`.
- No HLE: `mapping N` (`xmem.rs:1683`), dstorage (`dstorage.rs:634`), xasync.
- `victory-submit` (`queue/behind.rs:778`) só existe com `VICTORY_ASYNC_SUBMIT=1` (`behind.rs:745`), que **não está** no bloco base (`AGENTS.md:98-118`).

Na base, a submissão é preparada na thread de submit do título: `queue::execute` → `submit_cut` → `execute_late` → `submit` (`queue.rs:585-657, 133-202`, `host.rs:5520-5604, 5849`). Segura `Host.submitted` do preparo ao envio (`host.rs:5854-5857`). O preparo é serial, ~1,4 ms por submissão × ~38 (~54 ms/frame). Passos: sweep, `ask_once` do write-watch, `run_deferred` (cópias e fills) lista por lista (`host.rs:6015-6032`, `7852-8015`), snapshots, `card_before`, espera dos registros das heaps, `ExecuteCommandLists` + `Signal` (`6117-6124`).

Sobreposição: o `ExecuteCommandLists` é "à frente" e não espera. O teto é `LATE_WAIT_LISTS=48` (`host.rs:2828`, `5593-5595`). Esse teto é a "GPU" da linha de fps (`PLANO-GPU-FPS.md` §8b): espera de 72–99 ms/frame com a GPU atrás de nós.

Serialização restante: `Host.submitted`, `line()`, `HostHeap::next`, os mutexes globais da seção 1.8, e a ordem dos voos no relay.

Hipótese não confirmada: contando as threads ocupadas, o 5500 (6C/12T) está oversubscrito. Valeria um cswitch no WPR antes de mover trabalho entre threads (o #53 sugere que mover não paga).

## 4. Como o dado chega e como a CPU o lê

- Constantes raiz: `Root::Constants(Vec<u32>)` no `State` (`draw.rs:1385-1398`). `user_value`/`host_word` as consultam por draw (`1589-1676`).
- Views raiz: `Root::View(addr)`; `root_view` faz `shadow::find` + `refresh` (`draw.rs:1110-1130`).
- Descritores: lidos direto de memória do título com `read_unaligned` (`descriptor.rs:1586-1606`, `draw.rs:4424`).
- Bytes de CBV: copiados na submissão (`Step::Fill`, `host.rs:7898-7912`), salvo `PORT_CBV`.
- Memória por endereço (builder/ray tracing): `memory::ready` varre todas as constantes raiz atrás de endereços e mantém um diretório global (`memory.rs:919-1000`).
- Escritas do título nos buffers: detectadas por write-watch (`GetWriteWatch`) e por páginas guardadas com exceção. Cerca de 267 guard faults/frame (#68), `watch.rs:1-28`, `titlewrite.rs:1-30`.
- Escritas da GPU: `gpu_writes` declara o intervalo (`shadow.rs:3481`) e, na submissão, `shadow.writing` tira o snapshot (`host.rs:7966-7980`). O copy-back é `hand_back` (`host.rs:6279`, `5763`).
- Com `PORT_CONSTANTS`/`WC_NO_BACK`/in-place, parte disso vira no-op (`shadow.rs:3487, 3497`).

## 5. Causas estruturais e proposta

### Causas
1. **Tradução sem estado derivado.** Cada draw reconstrói de memória do título: hash de tabela, `readable` por entrada, `find` por slot de vertex buffer, constantes raiz. Só existem memos locais (`fresh_tables`, `epoch`).
2. **Descritores por cópia, não por referência.** Mirror por slot (470k/frame) + tabelas dinâmicas por lista (12–16k/frame). Cada passo é um `Create`+`Copy` unitário.
3. **Estado global compartilhado no caminho quente**, com 5 threads do título + o resto, numa CPU de 12 threads lógicas.
4. **Emulação multiplica comandos** (clamp de ExecuteIndirect, fallback de malha). Já mitigado por `INDIRECT_BATCH=2` e `MESH_BATCH=8`. O resíduo é custo de GPU, não de CPU.
5. **Preparo serial** na thread de submit sob `Host.submitted`.

### Refactors (em ordem de custo/benefício)

**R1 — Higiene do caminho quente (1–2 dias, risco baixo, 100% offline).**
- Novo `counters.rs`: contadores `thread_local` somados no fim do frame, no lugar de `DRAWS`/`DRAWN`/`DROPPED`/`HEAP_*`.
- `epoch` composto por (id da lista, contador local) em vez de `NEXT.fetch_add` global (`host.rs:8019`).
- `HOST_WRITTEN` → `AtomicBool` no `Resource.host`.
- `PARTLY` → atomic de primeiro nível visto no recurso.
- `PLACED_TEXTURES` → cache thread-local validado por contador de geração (o mesmo padrão de `FOUND`, `shadow.rs:5340`).
- `host_copy`: guardar `Arc<HostTexture>` no `State` por recurso, direct-mapped por lista, em vez de lock + `Arc` a cada `ensure_state`.
- `VALUE_WAITS` → vetor por lista.
- Ganho esperado: **~3–8 ms de tempo de thread/frame (est.)**, ~1–3 ms na cadeia crítica.
- Teste: A/B com `methodstat` (diag) e o benchmark de replay.

**R2 — `BindCache` por lista com contador de geração (3–5 dias, risco médio).**
- `State` ganha `gen` incrementado por qualquer setter que mude entrada de bind. Cache da última (estágio → `user_data[]`, views de vertex/index, handle de root SRV).
- Pular quando `gen` e `epoch` forem iguais:
  - `SetRoot32BitConstants`, `IASetVertexBuffers`, `SetRootDescriptorTable` repetidos;
  - `refresh` repetido de root SRV (`draw.rs:2374-2376`);
  - `RecordHash` da tabela (`4419-4427`), trocando por (tabela, geração da página de registros) quando a thread `heap-sync` já souber a página limpa. Caso contrário mantém o hash, mas vetorizado.
- Módulos: novo `draw/bindcache.rs`; `prepare_with` e `bind_as` passam a consultá-lo.
- Ganho esperado: `bind: tables` de 15 µs para ~8 µs → **−40 a −55 ms de tempo de thread (est.)**, **~5–8 ms na cadeia crítica (est.)**.
- Risco: invalidação incorreta mostra textura velha ou constante errada. Mitigar com modo `VICTORY_BIND_CACHE_CHECK=1` que reexecuta e compara em diag.

**R3 — Heap de views estável + descritor indireto (2–3 semanas, risco ALTO).**
- Cada `View` (entrada `i`, geração) vive em **um** slot host criado uma vez, no `Create*View` ou no primeiro uso (novo `descriptor/arena.rs`). Some o espelho por slot, a `sync_heaps` por write-watch e as tabelas dinâmicas por lista.
- O shader lê o registro `[tag,i,gen]` da heap do título por um SRV raw (já existe o mecanismo `SLOT_MEMORY`/`SLOT_STRIDES`/in-place) e faz `ResourceDescriptorHeap[i]`. A geração é validada e vira `null` se vencida.
- Mudança em `victory-shader` (`emit`), `TRANSLATOR_VERSION++` e rebuild de cache (risco ERR-030 de boot frio, `AGENTS.md:15`).
- Ganho esperado: tira ~4,5–5 ms de espera do submit (`port_journal.rs:6-9`) e boa parte de `bind: tables`. Total **~10–20 ms de cadeia de thread (est.)**, **3–8 ms de frame (est.)**.
- Riscos: latência da carga escalar extra em shaders já com spill (gfx1010, 255–256 VGPR); views `CONSTANT`/`PLACED` que carregam endereço no registro (`descriptor.rs:1155-1171`) precisam de caminho próprio; heap host de ≤ 1M–2M slots (`descriptor/host.rs:1540-1550`).
- Só vale depois de R1 e R2 e se um contador de `CopyDescriptors` mostrar que o volume é relevante.

**R4 — Submissão (zero código para testar).** `VICTORY_ASYNC_SUBMIT=1` (`behind.rs:737-747`) nunca foi medido na base HD (só citado em `DIARIO-HISTORICO.md:442`). Tira o preparo (54 ms) da thread de submit do título, mas exige o relay e listas cortadas. Como o teto de listas no ar é a GPU, o ganho esperado é pequeno. É um A/B barato.

**Não recomendo:** reativar `THIN` (#53, só move trabalho para CPU que já está disputada) e cachear chamadas D3D12 só pela chamada (1,6 ms medido). Dividir o preparo por lista é inseguro: o título pode escrever constantes e descritores até o `ExecuteCommandLists`, então o preparo não pode ser antecipado para o `Close`.

### Ordem e migração
1. Adicionar contadores de `CopyDescriptorsSimple`/`Create*View` e de lock-wait por registro global (em diag) e um cswitch do WPR para saber se a CPU está saturada.
2. R1 (por registro, com `toggled!` para A/B).
3. R2 com checagem em diag.
4. Run `release` único por pacote (memória de "poucos runs"), barco pilotando.
5. R3 só se 1–3 mostrarem teto relevante.

### Expectativa total
R1+R2: ~6–10 ms de cadeia crítica (est.) = +5–8% de fps, e só se a GPU estiver parada esperando o título (os 15–25 ms de "sem nada nosso na fila"). R3 soma 3–8 ms (est.). Sem reduzir o tempo de GPU (110–130 ms), o resultado total da CPU fica abaixo de +15%.
