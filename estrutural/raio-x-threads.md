# Raio-X de threads e afinidade (VIctory, `D:\victory-belobug`, branch rdna1)

Só leitura. Caminhos relativos a `crates/` salvo indicação. Números marcados **(est.)** são estimativas minhas; o resto cita arquivo:linha ou o diário (#nn). Host: Ryzen 5 5500 (Zen 3, 6C/12T, um CCX).

## 0. Resumo honesto

- Criamos de ~45 a ~60 threads nossas; só uns 8–10 são quentes no jogo. Quase todas bloqueiam em `Condvar`/`WaitForSingleObject(INFINITE)`/`mpsc`. Há 4 pontos de espera ativa (§3).
- No 5500 **nada** de afinidade/prioridade/CPU set é aplicado às threads do título nem às nossas de gameplay. `cores.rs` desliga sozinho (`cores.rs:263-266`, "All alike"). Só uma prioridade do título é remapeada (`kernel.rs:410-435`). Não existe mapa de núcleos.
- A tese "o 5500 está oversubscrito" **não está provada e tem evidência contra**: a CPU somada das threads é ~2 de 12 (diário #66, `diag`) e os ~145 ms/frame fora da CPU nas list calls são faltas de página, bloqueio em driver e kernel (#68, #79: 1.894 hard faults, 20,7 s). A oversubscrição só existe em **rajadas** (§4), quando o preparo acorda os pools.
- Um dado de WPR parece contradizer #66 e não deve ser usado antes de checar: `wpr-cswitch.txt` mostra **100,00% em todas as 12 CPUs durante 22 s e 0,00% depois** (a janela do trace é 51,8 s). Valor idêntico e exato nos 12 núcleos é cara de artefato do `-a cswitch -summary` (idle sem eventos), não de saturação real. Ver §7.
- Ganho esperado de um job system + mapa de núcleos: **0 a +4% de fps (est.)**; otimista +6–8% só se o WPR mostrar tempo "ready" na thread de submit. Risco real de ficar neutro ou pior (o #53 mostrou que mover trabalho entre threads pode custar). Recomendo medir (§7) antes de codar.

## 1. Inventário de threads

"Hot" = ocupada em gameplay (cidade/barco). Contagens com os padrões no 5500 (12 lógicos).

### 1.1 Threads do título (código nativo do jogo; nosso código roda dentro delas)

Pelo `ANALISE-TIMELINE-CPU.md` §1: 5 de gravação (3152, 22380, 16764, 18304, 15744), coordenador 6528, `title-main` 5544 (criada por nós em `victory-loader/src/windows.rs:396`) e submit/present 1120. O título cria as suas com o `CreateThread` real do kernel32: não há `hle_export!(CreateThread)`. Dos imports de threads só `SetThreadPriority` é interceptado (`victory-hle/src/modules/kernel.rs:429-435`, registrado em `:471`). Há ainda 6 threads do título em "idle", entre elas a de streaming (`kernel.rs:410-414`).

### 1.2 Nossas threads, por origem

| Nome | Onde | Qtd | O que faz | Espera | Prio/afin. | Quente? |
|---|---|---|---|---|---|---|
| `victory-late-wait` | `gpu/host.rs:3569` (corpo `3507-3560`) | 1 | assenta voos quando a placa termina; pega `Host.submitted` (`3550`) | Condvar + `WaitForSingleObject(INFINITE)` (`3548`) | normal; `ask` é no-op | sim, leve |
| `victory-relay` | `host.rs:3579` (corpo `3677-3740`) | 1 | "pousa" voos (copy-back); não pega `submitted` | Condvar `RELAY_MOVED` + fence | normal; `ask` no-op | **sim, pesado** |
| `victory-land-i` | `land.rs:240` (`Pool::new`, threads = cpus/4 = 3, `land.rs:51-56`) | 2 | helpers do pouso (merge, scan) | Condvar `more` (`land.rs:261`) | normal | sim em rajada |
| `victory-under-i` | `land.rs:337` (padrão 6) | 5 | bytes do título sob escritas de voos | Condvar | normal | rajada |
| `victory-records-i` | `land.rs:352` (padrão 6) | 5 | cópia dos registros dos heaps | Condvar | normal | rajada |
| `victory-views-i` | `land.rs:352` (padrão 4) | 3 | views de descritores por índice | Condvar | normal | rajada |
| `victory-wide-i` | `shadow.rs:1603` (`wide_threads` = cpus/3 = 4, `1577-1590`) | 4 | snapshots e compare (~390 MB/frame) | **spin ≤ `WIDE_SPIN` µs** (`1556-1567`), depois Condvar (`1613-1631`) | normal | **sim** |
| `victory-heap-sync` | `descriptor.rs:220` | 1 | write-watch dos heaps de descritores | Condvar/`wait_timeout` | normal; `ask` no-op | sim (4,5–5,2 ms/frame de espera do submit, `port_journal.rs:6-9`) |
| `victory-aside` | `host/aside.rs:66` | 1 | views do heap ao lado da gravação | `mpsc` | normal | sim (`close` espera 13,8 ms/frame, #68) |
| `uploads ahead 0/1` | `texture/ahead.rs:186` | 2 | cópias de textura em fila de cópia | Condvar + `SetEventOnCompletion(NULL)` (`ahead.rs:~250`: bloqueia) | normal | em streaming |
| `texture store` | `texstore.rs:109` | 1 | grava níveis em disco | `mpsc` | normal | esporádica |
| `victory-pipelines-i` | `pipeline/make.rs:680` (`worker_count`: 2/3 dos lógicos=8; o run usa 3; mais 2 `SCREEN_WORKERS`, `make.rs:631`) | 3–10 | compila pipelines | Condvar `AVAILABLE` | **LOWEST** (`make.rs:692`), as de tela BELOW_NORMAL | só em cache frio |
| `victory-pipeline-watch` | `make.rs:215` | 1 | crash do compilador do driver | evento | normal | não |
| `victory-known`, `victory-library-trim`, thread de `library.rs:930` | `pipeline/known/writer.rs:11`, `library.rs:395,930` | 3 | gravam cache | `recv_timeout(2 s)` | normal | não |
| `victory-picked` | `picked.rs:120` | 1 | analisa shaders | `mpsc` | BELOW_NORMAL (`picked.rs:121-123`) | não |
| `victory-card-clock` | `host.rs:4488` (`829-850`) | 1 | relógio da placa | Condvar + fence | normal | leve |
| `victory-meter`, `victory-caption`, `victory-window` | `host.rs:9490, 9894, 10805` | 3 | log, título da janela (poll 100 ms, `9904`), pump | `mpsc`/sleep | normal | não |
| `victory-submit` | `queue/behind.rs:778` | 1 só com `ASYNC_SUBMIT=1` | prepara e envia submissões | Condvar | **ABOVE_NORMAL** (`behind.rs:766-768`) | desligada na base |
| `victory-list-i` | `list/thin.rs:328` | só `THIN=1` | traduz listas | — | — | descartada (#53) |
| `victory-ask-early`, `pop watch`, `victory-card-awake`, `slot check`, `card accounting` | `watch.rs:944`, `popwatch.rs:191`, `host/awake.rs:130`, `book.rs:495`, `resource.rs:2248` | ≤5 | por switch, polls de 1–500 ms | sleep | normal | só com switch |
| `victory-sample`, `victory-timeline`, `victory-memory-map` | `timeline/record.rs:536,569`, `copystat.rs:1032` | 3 | só `diag` | sleep | — | só `diag` |
| One-shots | `faultbook.rs:101`, `inplace.rs:1298`, `titlewrite.rs:280`, `watch.rs:5158,5176,5759` | n | — | — | — | não |

### 1.3 `victory-hle`, `victory-loader`, `apps`

| Nome | Onde | Qtd | O que faz / espera | Prio | Quente? |
|---|---|---|---|---|---|
| `dstorage i` | `modules/dstorage.rs:631-639` | **12** (`available_parallelism`) | lê/descomprime (~10 ocupadas em carga, dado do usuário) / Condvar `work` | normal, sem afin. | sim no streaming |
| `mapping i` | `modules/xmem.rs:1682` (`VICTORY_MAP_THREADS`, padrão 8 → 7 threads) | 7 | map/unmap de páginas lado a lado / Condvar | **ABOVE_NORMAL** (`xmem.rs:1692-1695`) | sim no streaming (#123/#126) |
| streaming do título | `xmem.rs:1118-1130` (`lift_thread`) | — | sobe a thread de streaming de BELOW_NORMAL para ABOVE_NORMAL | — | sim |
| `victory XMA decoder` | `audio.rs:704-711` | 1 | `pump()` + `park_timeout(2 ms)`: **acorda 500×/s mesmo parada** | normal | leve, constante |
| pool de `xasync` | `xasync.rs:169` | cresce sem teto: nova thread quando há mais tarefas que ociosas | callbacks do `XTaskQueue` / Condvar | normal | variável |
| trabalhador serializado, dispatchers, `OP_BEGIN` | `xasync.rs:106, 1560, 856` | n | thread por operação/fila | normal | variável |
| `gameinput` | `gameinput.rs:595` (`POLL` 8 ms, `62`) | 1 | poll | normal | leve |
| outros | `audio/capture.rs:56`, `lifecycle.rs:333,337`, `image_watch.rs:60` (1 s), `xgamesave.rs:1005` (60 s) | ~5 | ociosas | — | não |
| `victory-lod` | `loader/detail.rs:199` | 1 | polling de 500 ms | normal | não |
| `title-main` | `loader/windows.rs:396` | 1 | entry do título | do título | pouco |
| `run.rs:325,354,398` | `apps/victory/src/run.rs` | 3 | peeks/pokes por switch | — | não |

**Total típico em gameplay** (padrões, sem switches): ~12 dstorage + 7 mapping + 15 de pools (2+5+5+3) + 4 wide + 3 pipelines + 2 screens + relay, late-wait, heap-sync, aside, card-clock, 2 uploads, texstore, XMA, gameinput, meter, caption, window, known, trim, picked, lod ≈ **60 threads**. Isso mais ~9 do título.

## 2. Tradução de afinidade, ideal processor e prioridade

1. **Afinidade e ideal processor do título: sem tradução.** Nenhuma ocorrência de `SetThreadAffinityMask`, `SetThreadIdealProcessor`, `XSetThreadProcessor` ou `SetProcessAffinityMask` em `crates/` e `apps/` (grep). Se o título chamar `SetThreadAffinityMask` com máscaras de console (bits 0–6), a chamada cai no kernel32 real e as máscaras valem como **lógicos 0–6 do PC**: 3,5 núcleos físicos (lógicos 2k e 2k+1 são irmãos SMT). Se ele só usar prioridade/ideal CPU, não há efeito. **Não sei qual dos dois ocorre.** `victory-loader/src/stacks.rs:118-120,180` imprime prioridade e afinidade de todas as threads (`VICTORY_STACKS=<s>`, `stacks.rs:27`) e nenhum log em `D:\victory-data` traz essa saída. É a medição mais barata do trabalho (§7).
2. **Prioridade do título**: `title_priority` (`kernel.rs:410-420`) mapeia IDLE..LOWEST (−15..−2) para BELOW_NORMAL (−1); o resto passa. Motivo documentado: com tudo ocupado, a thread de streaming rodava 1 vez a cada ~4 s e o load levava 40–60 s em vez de 28–33. `VICTORY_TITLE_PRIORITIES=0` desliga.
3. **Prioridade do processo**: ABOVE_NORMAL (`victory-hle/src/runtime.rs:283-290`; `VICTORY_PROCESS_PRIORITY=normal` desfaz). `use_console_timers` (`runtime.rs:243-275`) tira o *power throttling* e pede timer de 1 ms.
4. **Nossas threads**: LOWEST nos pipelines (`make.rs:692`), BELOW_NORMAL em `victory-picked`, ABOVE_NORMAL em `victory-submit` e em `mapping i`. Todas as outras (wide, land/under/records/views, relay, late-wait, aside, heap-sync, dstorage) em **prioridade normal, a mesma dos 5 gravadores do título**. Não há separação de prioridade entre "o que o frame espera" e "o que é de fundo".
5. **`cores.rs` é inócuo no 5500.** `fast_by_class` devolve vazio com classe única (`cores.rs:114-118`); `fast_by_cache` exige L3 diferente (`:122-135`); `ask` retorna cedo com "All alike" (`:263-266`) e nunca registra a thread em `ASKED` (`:273`). `settle()` só é chamado de `ask` e de dois ramos `diag` em `queue.rs:1096-1105`. Consequência: **`VICTORY_LANE_CORE=1` não faz nada no `release` do 5500**, mesmo que `one_core` (`cores.rs:153-165`) funcione com exatamente 6 núcleos (`cores.len() >= 6`). Além disso o `victory-submit` só existe com `ASYNC_SUBMIT=1`; na base, o preparo roda na thread 1120 do título, que `cores.rs` por desenho não toca ("The title's threads are not asked for", `cores.rs:~233`).
6. `victory-hle/src/modules/dstorage.rs:264` ("0x30 (2020: CPU affinity)") é só um slot da vtable do DirectStorage, `missing::<6>`.

## 3. Esperas ativas e contenção

### 3.1 Espera ativa
- **`WIDE_SPIN`** (`shadow.rs:1556-1567`, ativo no run: `DIARIO-HISTORICO.md:387`, `=100`). Loop de 16×`spin_loop` até 100 µs. É chamado (a) por cada worker wide **antes de dormir, depois de cada job** (`shadow.rs:1613`), e (b) pelo chamador esperando `left` (`:1667`). Comentário do próprio código: acordar dorme-dorme custa ≥50 µs, **95 vezes por frame** (`:1553-1554`). Teto de custo: 95 × 100 µs × 4 threads ≈ **38 ms de tempo de thread/frame (est.)**, ~27% de um lógico num frame de 140 ms, quase sempre em irmão SMT de alguém. O ganho foi medido (#34, preparo 95→73 ms junto com AVX2 e `WIDE_THREADS=⅓`, `ROADMAP.md:50`); o custo de CPU não.
- **`Claims::wait_for`** (`watch.rs:1547-1565`): 64 `spin_loop` e depois `yield_now()` em loop até o bloco do write-watch ficar livre; roda nas threads do título dentro do vigia de escrita.
- **`change_over`** (`watch.rs:3478-3488`): até 2 ms de `spin_loop` em cadeias de 50; `change_done` (`:3491-3510`): 100 tentativas e depois sleep. Roda no tratador de exceção/vigia.
- **Emulação `monitorx/mwaitx`** (`loader/console_insn.rs:411-422`): `spin_loop` por instrução; é o espelho de `MWAITX` do console, que no título vira espera real, não custa mais que o título pediria.
- Sleeps de 1–2 ms em polls: `host.rs:3742` (só em erro), `awake.rs:204`, `popwatch.rs:321`, `queue.rs:1396`, `indirect.rs:2009` (diag/testes). Sem custo relevante.
- `victory XMA decoder`: 500 acordadas/s fixas (`audio.rs:710`).

### 3.2 Travas globais no caminho quente (valores medidos já citados)

| Trava | Onde | Quem pega | Observação |
|---|---|---|---|
| `Host.submitted` `Mutex<u64>` | `host.rs:44`, tomada em `5854`; `late_helper` em `3550`, outra em `3477` | preparo serial de ~54 ms/frame na thread 1120; `late-wait` e os `settle` disputam | serializa tudo da submissão; título espera por ela |
| `MEMORY` `Mutex<Option<Memory>>` | `memory.rs:234`, tomada em `928` (início de `prepare`) e `1005` | todas as threads que preparam; **não medido** | candidata a trava longa, verificar o escopo |
| `HOST_WRITTEN` `Mutex<HashSet>` | `texture.rs:553`, `558`, `635`, `739` | gravadores em cada `upload_from` | consulta de 1 bit sob Mutex global; troca fácil por geração/RwLock |
| `PLACED_TEXTURES` `Mutex<BTreeMap>` | `resource.rs:3207`; locks em `2045, 3282, 3312` | criação de texturas posicionadas | em `3312` a trava continua tomada ao tocar `PLACED_RAW`; escopo a verificar |
| `VIEWS` `RwLock` | `descriptor.rs:1125`; `views_read/write` `1374-1378` | gravadores + `views-i` | leitura majoritária; escrita bloqueia todos |
| `VALUE_WAITS` `Mutex<Vec>` | `list.rs:2296`; `retain` O(n) em todo `Reset` (`:874`) | os 5 gravadores | curta, mas global em cada Reset |
| `HostHeap::textures` | `descriptor/host.rs:2695` | gravadores + heap-sync | comboio medido 34–84 ms só em 1 de 3 frames (#86; teto ~11 ms/frame) |
| `LOOSE`, `BUFFERS` | `shadow.rs:5814, 5321` | busca de cópias | `LOOSE` consertado em `bfaa455`; `FOUND` thread-local já tira 7% (`shadow.rs:5340-5345`) |

Nenhuma delas é "fora da CPU" por si só: o #66 não achou lock nem `WaitOnAddress` no caminho de gravação, exceto os 34 ms da 16764 em `textures.lock()`, que a análise atribui a uma falta de página do **dono** da trava (`ANALISE-TIMELINE-CPU.md` §1 item 3). Isso importa para o design: um dono preso por hard fault vira comboio, qualquer que seja o agendamento.

## 4. Oversubscrição em 12 lógicos

**Média**: baixa. #66 mede ~2 núcleos de CPU somada em `diag`; os gravadores rodam 24–32 ms de ~238 ms (`ANALISE` §1); o submit prepara ~54 ms/frame de ~140.

**Rajada** (cada fase do preparo da thread 1120, sob `Host.submitted`): acorda, em sequência, `victory-records` (+5), `victory-under` (+5), `victory-views` (+3), `victory-land` (+2) e `victory-wide` (+4), cada pool com sua `turn` própria (`land.rs:~290`), e **de cada vez** só um pool de cada tipo trabalha. Pior caso instantâneo, junto com o título: 5 gravadores + 1120 + um pool de até 5–6 + relay + aside + heap-sync + late-wait + 2 uploads + dstorage (até 10 em streaming) ≈ **18–25 threads prontas em 12 lógicos (est.)**. Aí aparece o risco: todas em prioridade **normal**, a mesma dos gravadores do título; o escalonador do Windows em prioridade igual faz *round-robin* por quantum e o dono de uma trava (ex.: `textures.lock()`) pode ser tirado do núcleo.

**SMT**: o Windows prefere núcleo físico ocioso a irmão, então com ≤6 threads prontas elas se espalham sozinhas. Passando disso, helpers caem no irmão de uma thread quente do título. No Zen 3 duas threads no mesmo núcleo rendem ~1,25–1,3× no total, ou seja, cada uma ~60–65% da velocidade solo **(est.)**; para `copy/compare` limitado por memória o prejuízo é menor, para a tradução de listas (ALU/front-end) é maior. `PAUSE` em irmão ocioso é barato, mas ocupa slot de fetch do irmão quando ele está ativo.

**Falsificação disponível**: se o WPR mostrar `Ready` ≈ 0 nas threads do título e CPUs ociosas, a tese cai e o trabalho todo vale pouco.

## 5. Design: um job system único

### 5.1 Objetivos
1. Um conjunto fixo e pequeno de workers para o trabalho de fundo e paralelo (hoje 19 threads de pools + 4 wide + pipelines).
2. Prioridade e afinidade (CPU Sets, não máscara dura) por **papel**, não por nome ad hoc.
3. Política de spin única, medida e com orçamento por frame.
4. Atrás de switch, com fallback exato ao comportamento atual.

### 5.2 Módulos
- **Novo `gpu/src/jobs.rs`**: `Jobs` com 2 pistas.
  - `Frame`: o que o frame/submissão espera (records, under, views, wide, land). API fork-join `jobs::each(lane, n, f)`, igual a `land::Pool::each` (`land.rs:~292-329`) e `shadow::wide_each` (`shadow.rs:~1690`).
  - `Back`: fundo (pipelines, uploads ahead, texture store, picked, known, trim). API `jobs::spawn(Back, job)`.
  - Workers fixos: `N = VICTORY_JOBS` (padrão proposto 4; ver 5.5). O **chamador sempre participa** e drena a fila sozinho se preciso (padrão já existente em `Pool::each`, `land.rs:~311-318`), logo um batch nunca fica esperando por worker.
- **Novo `gpu/src/jobs/topology.rs`** (ou dentro de `cores.rs`): reaproveita `cpu_sets()` (`cores.rs:6-33`; devolve `(id, classe, CoreIndex)`) e monta `physical: Vec<[id;2]>`.
- **`cores.rs`**: trocar `ask(what, stage)` por `cores::role(Role)`; remover o retorno cedo de homogêneos (`:263-266`) quando `VICTORY_CORE_MAP=1`. Papéis: `Submit`, `Record`, `Coord`, `Helper`, `Stream`, `Back`.
- **Adoção de threads do título** (sem hook de `CreateThread`): ao primeiro uso, por thread, chamar `cores::adopt(Role)`: `queue::execute` → `Submit`, `list::reset` → `Record` (um TLS bool por chamada; o mesmo padrão de `timeline::title_thread()`, `timeline/record.rs:335-350`). Alternativa: `ON_THREAD` (`loader/threads.rs:250`) recebe todo `DLL_THREAD_ATTACH`, mas ali o papel ainda é desconhecido.
- **Substituir**: `land::Pool` (4 instâncias: `land.rs:328, 337, 352`), `shadow::workers/wide/wide_each` (`shadow.rs:1573-1700`), `make.rs:680` (pipelines vira pista `Back` ou mantém threads com papel `Back`), `ahead.rs:186`.
- **Ficam como threads dedicadas** (bloqueiam em objeto do kernel, latência de acordar importa, e estão na cadeia do frame): `victory-relay`, `victory-late-wait`, `victory-heap-sync`, `victory-aside`, `victory-card-clock`. Recebem apenas o papel `Helper`.
- **Fora do pool, só com papel**: `dstorage i` (12) e `mapping i` (7) recebem `Stream`.

### 5.3 Mapa de núcleos (CPU Sets, preferência e não obrigação)
Lógicos do 5500: pares (0,1)(2,3)(4,5)(6,7)(8,9)(10,11).
- Núcleo físico 5 (lógicos 10,11): **`Submit`** (a thread 1120). Nada mais nosso ali. É o `lane_core` de `cores.rs:153-190`, que já exclui esse núcleo do padrão do processo via `SetProcessDefaultCpuSets` (`cores.rs:193-196`). Isso evita o irmão SMT quente durante o preparo serial de 54 ms.
- Núcleos 0–4: os 5 gravadores, 1 por núcleo (o bit par de cada um; ~5 threads hot no 5500 não cabem todas com o submit em núcleo próprio **mais** coordenador e `title-main`, que dormem a maior parte e vão ao irmão livre).
- Irmãos ímpares (1,3,5,7,9): `Frame`/`Back` workers e `Helper`. Isto põe a thread de apoio no irmão de um gravador **ocioso na maioria do tempo** (12–25% de duty), nunca no do submit.
- `Stream` (dstorage/mapping): todos os lógicos exceto o núcleo 5, com BELOW_NORMAL nos `dstorage`.

Usar `SetThreadSelectedCpuSets` (é o que `cores.rs:206` já usa) e **não** `SetThreadAffinityMask`: preferência não trava o escalonador se tudo estiver ocupado.

### 5.4 Política de spin
Substituir `WIDE_SPIN` global por: (1) um único worker "quente" por pool gira ≤ 30–50 µs depois de um job; os demais dormem em `WaitOnAddress`; (2) o chamador gira só enquanto `left>0` e há job em curso; (3) orçamento de spin/frame contado em `stat` (log de 5 s) com teto de ~3% de um lógico; (4) nunca girar em núcleo `Submit`. `Claims::wait_for` e `change_over` ficam como estão (já têm `yield`/limite).

### 5.5 Quantos workers
Não reduzir cegamente: cópia/compare é limitada por memória (`shadow.rs:1595-1598`: 3 threads → ~7 GB/s, e subir para ⅓ valeu −23% no preparo, #33–#34). Proposta: `Frame` = 4 workers (≈ `wide_threads` atual) mais o chamador, no máximo 5 em campo; `Back` = 2–3. Total ~6–7 em vez de ~30, com a largura de paralelismo de hoje ou 1 menos.

### 5.6 Migração
1. `VICTORY_JOBS=0` (padrão): código atual.
2. `VICTORY_JOBS=1`: pistas `Frame` e `Back` no lugar dos pools; sem mapa.
3. `VICTORY_CORE_MAP=1`: adiciona papéis e CPU sets.
4. Medir A/B (o `crate::ab` já faz A/B vivo em `diag`). Só então apagar o código antigo.

### 5.7 Riscos
- **Inversão de prioridade**: se um worker de `Back` (BELOW_NORMAL/LOWEST) segurar `Host.submitted`, `MEMORY`, `VIEWS` ou `textures.lock()` e for tirado do núcleo, o título espera por ele; o Windows só o promove após ~4 s de fome. Regra: **jobs `Frame` rodam em prioridade normal; só `Back` desce**, e jobs de `Back` não pegam nenhuma trava global que o título pegue (pipelines pegam `QUEUE`/`AVAILABLE` locais, `make.rs:~644`).
- **Fome de relay/landing → pico de GPU idle ou TDR**: o relay hoje é normal e bloqueia; manter normal (ou ABOVE_NORMAL, como o submit assíncrono) e **nunca** movê-lo para o pool. `lists_free_at_run` e `LINE_LANDED` (`host.rs:~3722`) dependem dele.
- **Deadlock**: a separação records × views existe porque "each kept the other waiting" (`land.rs:~346-349`). Um pool único reintroduz isso se um job chamar `each` de outra pista. Mitigação: chamador-ajuda + filas separadas por pista + proibido `each` aninhado dentro de job (assert em `diag`).
- **Perda de paralelismo** em cópia de memória (§5.5) e **perda de localidade** (#53: THIN, mover tradução entre threads, subiu o copy-back 38→118 ms).
- **CPU sets × afinidade do título**: se o título chamar `SetThreadAffinityMask`, a máscara dura prevalece sobre o CPU set (comportamento documentado da Microsoft; não testado aqui). É a razão de rodar `VICTORY_STACKS` primeiro.
- **dstorage em BELOW_NORMAL** reabre o problema do load em 40–60 s (`kernel.rs:410-414`); só `dstorage` de descompressão, nunca a thread que o título "lifta" (`xmem.rs:1118`).

## 6. Quem entra no pool, resumo

| Sai de | Entra em | Threads poupadas |
|---|---|---|
| `victory-land/under/records/views-i` (`land.rs`) | `Frame` | 15 → 0 |
| `victory-wide-i` (`shadow.rs:1603`) | `Frame` | 4 → 0 |
| `victory-pipelines-i` + screens | `Back` (ou papel `Back` mantendo threads) | 3–10 → 2–3 |
| `uploads ahead`, `texture store`, `picked`, `known`, `trim` | `Back` | 6 → 0 |
| relay, late-wait, heap-sync, aside, card-clock | dedicadas, papel `Helper` | 0 |
| `dstorage` (12), `mapping` (7) | dedicadas, papel `Stream` | 0 |

## 7. Primeira medição barata (antes de codar)

Uma execução na cidade (a partir do save, andando), duas capturas curtas de 10 s, sem nenhum código novo:

1. **`VICTORY_STACKS=60`** (um dump). Responde: o título seta afinidade/ideal CPU? Quais threads em IDLE? (`stacks.rs:118-120`).
2. **WPR sem DiskIO/FileIO** (para não distorcer): `wpr -start CPU -filemode`, 10 s, `wpr -stop D:\victory-data\wpr-city-cpu.etl`. O perfil CPU traz amostras, `CSwitch` e `ReadyThread`. Abrir no WPA (ou `wpaexporter`) em "CPU Usage (Precise)", agrupado por Processo → Thread:
   - **Ready (µs) e Waits por thread do título** (3152, 22380, 16764, 18304, 15744, 6528, 1120). Ready total > ~10% do frame **e** CPUs ociosas no mesmo instante ⇒ problema de escalonamento/afinidade; Ready ≈ 0 ⇒ tese falsificada.
   - **Quem estava rodando no irmão SMT** (CPU n^1) enquanto a 1120 preparava: campo "Processor" no tempo; contar quanto do preparo ocorreu com o irmão ocupado por thread nossa (wide/records/dstorage).
   - **Contagem de context switches/s** e **tempo em `Preempted`/`Ready`** por prioridade.
   - **ReadyingThread/stack** para as esperas longas de 35–143 ms: confirma se quem acorda é hard fault (já visto, #79), driver ou thread nossa.
   - **Uso de CPU real**: some CPU de todas as threads do `victory.exe` por 100 ms. Isso também resolve o `wpr-cswitch.txt` suspeito (100% em tudo): se a soma real der ~2–4 lógicos, o arquivo é artefato; se der perto de 12, #66 estava errado e a tese ganha força.
3. Árvore de decisão: (a) Ready baixo e soma de CPU baixa ⇒ **arquivar** esta frente, o gargalo é memória (#79/#126); (b) Ready alto só nas rajadas de preparo ⇒ fazer só prioridade e orçamento de spin (passos 1–2 de §5.6, sem pool); (c) Ready alto na 1120 com irmão ocupado ⇒ fazer `Submit` em núcleo próprio (papel + adoção em `queue::execute`), que é mudança pequena.

## 8. Estimativa honesta de ganho

- Evidência contra grande ganho: CPU somada ~2/12 (#66); chamadas lentas fora da CPU = faltas de página/driver (#68, #79); o título fora dos nossos spans (~111 ms) é bloqueio, não cálculo; #53 mostrou que redistribuir tradução entre threads piora.
- O que o job system pode devolver: (a) rajadas de preparo em prioridade igual (comboio de lock com dono preemptado; no `.210` custa ~11 ms/frame no teto e só em 1 de 3 frames, #86); (b) ~38 ms/frame de spin no pior caso em irmãos SMT; (c) acordar de pool (já reduzido pelo spin); (d) o irmão SMT do submit.
- **Estimativa**: +0 a +4% de fps (≈ 0–6 ms de 140) **(est.)**. Cenário otimista +6–8% se o preparo serial de 54 ms ganhar 15–20% ao rodar sem irmão ativo. Cenário pessimista: neutro ou −2% por menos largura de memória e por agendamento forçado com RAM em pressão. Em termos de robustez (menos threads, política de spin controlada, papéis de prioridade explícitos) o benefício é real mas não vira fps sozinho.
- **Recomendação**: executar §7; se (c), implementar só o papel `Submit`/`lane_core` para homogêneos (poucas linhas em `cores.rs:263-273` + adoção em `queue::execute`), A/B em 1 run; o job system completo só se o WPR mostrar `Ready` alto nas rajadas.
