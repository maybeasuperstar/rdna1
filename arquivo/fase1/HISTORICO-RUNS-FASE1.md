> **ARQUIVO MORTO da Fase 1 (encerrada em `2026-12-04`).** Conclusões, invariantes e estacionados estão em [FASE1-ACHADOS.md](../../FASE1-ACHADOS.md); este arquivo só guarda o detalhe. Seções citadas como "§N" referem-se a este arquivo ou aos irmãos nesta pasta.

# Histórico de Implementação e Runs — Fase 1: Fundação `vram/` (RX 5600 XT)

> **Contrato ativo e invariantes:** ver [DESIGN-FASE1-VRAM.md](DESIGN-FASE1-VRAM.md) (§1–§4 e resumo atual em §5).
> Este arquivo preserva **verbatim** o diário de implementação por pacotes (§5), todas as medições e descobertas dos runs (§6.1–§6.10) e os critérios do run de fechamento (§7), extraídos de `DESIGN-FASE1-VRAM.md` para manter o documento de design enxuto.

---

## 5. Estado da implementação (`2026-12-04`)

Código em `D:\victory-belobug` (branch `rdna1`). O Pacote 1 está em `5d4dda3` (`rdna1/vram-phase1`); o **Pacote 1b** (telemetria, slots de `Data`, pool de budgets, histerese) está em `794807c` (`rdna1/vram-phase1b`), com a bateria offline verde (`cargo check --workspace --all-targets --features diagnostics`, `cargo test -p victory-gpu --lib -- --test-threads=1` → 496 ok, `cargo clippy --workspace --all-targets` → 0 avisos, `cargo xtask policy`, `cargo build --release -p victory --features ab`) e validado no run de fechamento (`run-belobug-fase1c-fixo.log`, §6.4). **Pendente do usuário:** conferir a regressão visual (profundidade/stencil nas sombras e malhas).

**Série 2A (2A, 2A.1, 2A.2, pós-revisão, 2A.3, 2A.4) COMMITADA em `23b970f` (`rdna1/vram-phase2a`, `2026-12-04`)** — os "não commitado" nas seções abaixo são do momento em que cada pacote foi escrito. Bateria offline no commit: `cargo check --workspace --all-targets --features diagnostics`, `cargo test -p victory-gpu --lib -- --test-threads=1` (513 ok), `cargo clippy --workspace --all-targets` (0 avisos), `cargo xtask policy` (307 arquivos ok), `cargo build --release -p victory --features ab`. **Padrões no código:** DESLIGADOS — `VICTORY_QUOTA_FLOORS` (cota por piso), `VICTORY_KEPT_CLEAN` (limpeza do `kept`; **estava ligado por padrão e foi corrigido para `=1` liga no fechamento**; nos runs 2A.3/2A.4 não neutralizou nada), `VICTORY_POOL_DRAIN`, `VICTORY_POOL_SMALL`. LIGADOS — pool de texturas só até 64 KiB, `VICTORY_STAGING_POOL` (2 blocos retidos), pool de budgets, slots de `Data`, `driver_slack` com teto de 1,5 GiB, telemetria. (Atenção: `VICTORY_TEXTURE_POOL=0` do bloco oficial desliga os dois pools se `VICTORY_TEXTURE_BLOCKS`/`VICTORY_STAGING_POOL` não forem definidos.)
**Objetivo "VRAM ≤ 97 %" da Fase 1: PENDENTE do detector de leitura por índice** (`DESIGN-DETECTOR-LEITURA.md`, frente própria em outra sessão): só o piso de cota chegou perto (98,1 % máx., 96 % médio, §6.10), à custa de textura cinza/branca; soltar o que é lido só por índice (≈ 0,9 GB) exige o detector. 2B e `Twin` ocioso seguem adiados.

### Pacote 1 (`5d4dda3`) — feito
* `vram/{mod,budget,ledger,residency,frame_ring}.rs`. `mod.rs` loga `card memory ledger` a cada 10 s; `budget` loga `card memory state` ao mudar de estado.
* 8 reguladores unificados em `budget::VramState` (`Normal/Tight/Critical`; Tight ≥ 92 %, sai < 87 %; Critical ≥ budget − 3 %, sai < 92 %). Removidos: `targets_room_kept`, `card_room_kept(_on)`, `vram_keep`, `video_memory_percent`/`room_percent`, `shared_pressure::vram_*`.
* Ledger por classe (Targets, FrameBuffers, Scratch, CommittedTex, TexPoolHeaps, TilePoolHeaps); `tex_quota = hard_cap − (Targets + FrameBuffers + Scratch + driver_slack)`.
* 4 anéis (não 3: um buffer = um estado de recurso): `Data` 128 MiB, `Commands` 16, `CopyBetween` 16, `Batch`. Liberação do lease na aterrissagem da lista (`release_on_landing`) ou no `reset_as`; sem `stamp` no `submit`.
* `Twin` criado sob demanda no 1º uso com UAV; `residency::set` HIGH para targets/twins.
* Chaves: `VICTORY_VRAM_RING=0`, `VICTORY_VRAM_PRIORITY=0`, `VICTORY_TWIN_LAZY=0`, `VICTORY_VRAM_RING_DATA_MB`. Removidas: `VICTORY_TARGETS_SETTLE(_MIN_MB)`, `VICTORY_CARD_ROOM_FOR_TARGETS_MB`, `VICTORY_CARD_ROOM_FOR_BUFFERS`, `VICTORY_TEXTURE_ROOM_PERCENT`.

### Pacote 1b (a validar no run de fechamento)
* **Telemetria** (`vram/origins.rs`, `vram/frame_ring.rs`, `resource.rs`): esperas de `MakeResident`/`mapped()` por call-site (`#[track_caller]` em `upload_buffer`, `shared_buffer`, `mapped_card_buffer`, `uav_buffer`, `uav_buffer_local`; linha `card memory waits by who asked`, a cada 30 s); histograma de recusas dos anéis por tamanho e motivo (`too_big`/`full`/`blocked`), vida dos leases e idade do bloqueio no head (`frame ring <classe>: refused …`); idade dos twins (`depth twins by frames since a list used them`).
* **Slots de `Data`** (`vram/data_slots.rs`, `mesh_scratch.rs`): 4 buffers de 16 MiB em rodízio, **padrão ligado** (`VICTORY_DATA_SLOTS=0` volta ao anel; também chave do `VICTORY_AB`). Cada lista leva no máximo 1 chunk por slot (máscara `Pool::slots`; o 5º cai no caminho antigo). O anel `Data` segue lazy e não nasce enquanto os slots atendem. Invariantes verificados no código: (1) toda `HostList` executa em `Host::queue` (Direct); as filas Copy/Compute só rodam listas próprias sem `Data`; (2) a vida do dado é intra-`HostList` (`flush_mesh` fecha o batch antes de cortes e submissões, `list.rs`); (3) sem volta dentro da mesma lista; (4) barreira de entrada em `region.first` (`COMMON→UAV`) e de saída em `HostList::close` → `rings_common` (`UAV→COMMON`), sem depender de decay.
* **Anel `Batch`** em 32 MiB (era 16 com 20 % de recusa; agora 0 %).
* **Pool de budgets** (`host/budgets.rs`, `list::recycle`): os pares de buffers de 256 B (CPU mapeado + lado da placa) de listas que **rodaram** e vão ser descartadas (IDLE cheio, `retires` após `VICTORY_LIST_REUSE_MOST`, teto de bytes do IDLE) vão para um pool de até 128; nunca em `Drop`. Ao reusar, as `BUDGET_WORDS` são zeradas na CPU sem colher as notas. O lado da placa entra no `ledger::Scratch` (bytes reais de alocação, 64 KiB) via `CardBudget` (`Drop` credita).
* **Histerese de texturas** (`budget.rs`): `keep_policy` solta até `share(87)` em Tight e `share(90)` em Critical (antes 80 %/84 %, abaixo das saídas 87 %/92 %); em Tight `admits()` só admite com `used + bytes < soft_cap` (92 %). Critical solta até 90 % (não 92 %) para descer a Tight: sair de Critical exige `used < soft`.

### Pacote 1 — descartado ou adiado
* **Twin ocioso:** descartado. 69 twins vivos somam ~64 MB e só ~19 MB ficam sem uso por mais de 100 frames; não compensa o risco em `HostHeap::kept`.
* `Twin.through` → anel `CopyBetween` e `indirect_scratch` → anel `Commands`: não feitos (o anel `CopyBetween` não foi usado em nenhum run; `Commands` teve 0 % de recusa).
* Prioridade `Cold` (LOW) e `Evict()` pelo portão de 3 passos: `residency::may_evict` existe mas não está plugado.

### Pacote 2A — implementado offline (`2026-12-04`, não commitado, aguarda 1 run)
Decisão do usuário: **2A primeiro (pool de texturas e de staging), 2B (`tiles.rs` dinâmico) depois**, só se o run do 2A justificar. O `vram/tex_pool.rs` do §3.6 **não foi criado**: o `pool.rs` já era esse pool (blocos, `Ripe`, devolução por referência); ele foi ajustado. Mudanças (`pool.rs`, `host.rs:7292`, `vram/mod.rs`, comentário em `budget.rs`):
* **Chaves separadas:** `VICTORY_TEXTURE_POOL=0` continua desligando os dois; `VICTORY_TEXTURE_BLOCKS` (VRAM) e `VICTORY_STAGING_POOL` (RAM do PC) valem cada uma por si e vencem a antiga. A barreira de aliasing em `host.rs` agora depende só de `textures_on()`.
* **Bloco de textura de 16 MiB** (`VICTORY_TEX_BLOCK_MB`, 4–64; era 64): bloco com uma textura pequena ocupa o bloco inteiro. Vazios mantidos `TEXTURE_KEPT = 8` (128 MiB; antes até 64 × 64 MiB = 4 GiB em `Normal`); `VICTORY_RIPE_BLOCKS` padrão 4 (era 12), limitado a `TEXTURE_KEPT`. Textura > 16 MiB vira alocação própria como sem pool. Staging segue em 64 MiB.
* **Descanso por fence:** peça devolvida volta a ser usada quando as submissões iniciadas até a devolução terminaram **e** passou o piso `REST = 250 ms` (`VICTORY_POOL_REST_MS`); era 2500 ms fixos. `VICTORY_POOL_REST_FENCE=0` restaura os 2500 ms. `Ripe` e `show_new_later` intactos (mitigação da corrida de 25/11).
* **Gates de crescimento:** bloco novo de textura só se `used + bloco < soft_cap` (92 %); fora disso a textura é committed, como no `TEXTURE_POOL=0`. Staging: teto `VICTORY_STAGING_POOL_MB` (1024) e sem bloco novo com `shared_pressure::critical()`. Recusas contadas.
* **Telemetria** (também no `release`): linha `texture pools` a cada 10 s no `vram/mod.rs` (blocos, retido, livre, peças em descanso, recusas por origem).
* **`VICTORY_POOL_SMALL=1`** (4 KiB) já existia e é o `VICTORY_TEX_POOL_4K` do §3.6; segue **desligado** (causa das 2 perdas de device de 25/11).
* **Base `used` (§6.3 b):** não unificada em código; a diferença entre o `used` bruto do estado e o líquido de `admit_texture`/`keep_policy` caiu para ≤ 128 MiB (2,5 % do budget) com os blocos pequenos, e está documentada em `budget.rs`.
* Offline verde: `cargo test -p victory-gpu --lib` 501 ok (5 testes novos de pool: fence, ordem, cap, bloco pequeno, folga), `clippy` 0 avisos, `cargo xtask policy`, `cargo check --features diagnostics`, `release --features ab`.
* **Riscos a vigiar no run:** (1) corrida bindless de 25/11 com blocos mais novos/menores e `ahead` 4 (contador `textures cut from blocks made while lists ran…` e `WARN a texture picked by index changed`), (2) descanso curto: textura nova lendo peça reusada por lista já gravada, (3) RAM privada (ERR de pressão de RAM, §6.4) com o staging em pool. Reverter: `VICTORY_POOL_REST_FENCE=0`, `VICTORY_RIPE_BLOCKS=12`/`VICTORY_TEX_BLOCK_MB=64`, ou `VICTORY_TEXTURE_BLOCKS=0`/`VICTORY_STAGING_POOL=0`.

### Pacote 2A.1 — correção pós-run `fase2a-pool` (`2026-12-04`, offline, não commitado, aguarda 1 run)
O run `fase2a-pool` (§6.5) manteve o ganho de esperas, mas deixou a VRAM em `Critical` por 16 min. Correções (contrato do usuário):
* **Elegibilidade:** só textura de alocação ≤ 64 KiB vai ao pool (peça uniforme `pool::PIECE`; `VICTORY_POOL_SMALL` segue desligado). Maiores = committed. Bloco 16 MiB, vazios mantidos `TEXTURE_KEPT = 1`, `VICTORY_RIPE_BLOCKS` padrão 1 (≤ `TEXTURE_KEPT`). **Não** foi para 8 MiB.
* **Admissão por peça livre** (`draw.rs`, gate por slot): textura ≤ 64 KiB, em `Tight`/`Critical`, só é feita se `pool::has_free_piece()` (e então independe do `room`); sem peça livre ela espera na fila. Em `Normal` vale `room` ou peça livre. Maiores seguem o `room` como antes.
* **Sem fallback committed fora do gate:** textura pequena não vira alocação própria em `Tight`/`Critical`. *Não* foi feito recusa no `host_texture_as`: `hosted()` marca `refused` permanente quando a criação falha e o slot some da fila; por isso o gate fica no slot. Criações pedidas por draw (que "amostra agora") seguem como antes.
* **`keep_policy`/`let_go_idle` em pressão:** com o pool ligado, o alvo é o `used` **bruto** (antes `used − livres do pool`). Só contam como redução textura committed e peças de bloco inteiramente ocioso (todas as peças do bloco ociosas, `idle_in ≥ held`). Peça no meio de bloco só é solta para reciclar (até 64 por passada) quando não há peça livre **nem** peça em descanso, e **não conta** como redução (não há laço para baixar o `used`). Causa confirmada no código: `bytes += host.bytes` contava toda peça solta, então em `Critical` cada passada soltava até `used − 90 %` (~340–870 MB) de texturas ociosas ≥ 3 s sem baixar o `used`.
* **Staging:** vazios retidos `STAGING_KEPT = 2` (128 MiB) em qualquer estado (`limit.min(most)`; testado com `Normal`). Teto `VICTORY_STAGING_POOL_MB = 1024` mantido.
* **Telemetria** (linha `texture pools`): `texture_blocks_made/peak`, `staging_blocks_made/peak` (churn do teto de 2), `textures_let_go(_mb)`, `pieces_recycled`, `free_piece`.
* **Não mexido (item 6):** `Targets` (+650 MB no run, 1,4 → 2,05 GB) e `Twin`. 137/139 `Twin`s ociosos > 100 frames, junto com o crescimento de `Targets`, já justificam o descarte do `Twin` ocioso (portão de 3 passos do §1.1): vira passo próprio depois.
* Offline: `cargo test -p victory-gpu --lib` 502 ok, `clippy` 0 avisos, `policy`, `check --features diagnostics`, `release --features ab`. Sem teste unitário do `let_go_idle` por bloco (precisa de recursos D3D12 reais): conferir no log (`textures_let_go`, `pieces_recycled`, `used`).
* **Falha no 1º run do 2A.1 (`run-belobug-fase2a1-pool.log`, boot, frame 4):** `a host state prelude did not record (0x80070057)`. Causa: `host.rs` emitia a barreira de *aliasing* no 1º upload de **toda** textura enquanto o pool estivesse ligado; com só ≤ 64 KiB no pool, as maiores são committed e aliasing em recurso não placed é argumento inválido. Corrigido: a barreira só vale se `pool::block_of(&copy.texture)` (textura do pool). Lição: o 2A inteiro assumia "toda textura `fills` é do pool".
* Reversão: `VICTORY_TEXTURE_BLOCKS=0` com `VICTORY_STAGING_POOL=1`.

### Pacote 2A.2 — zumbis, ledger verdadeiro e dreno de bloco (`2026-12-04`, offline, não commitado, aguarda 1 run)
Hipótese do usuário (a verificar no run): textura solta continua viva por referência em `HostHeap::kept` até o título reescrever o slot; o ledger desconta no drop do `HostTexture` e a peça do pool só volta na destruição do recurso.
* **Medidor de zumbis** (`vram/zombies.rs`, também no `release`): no drop de um `HostTexture` cujo `ID3D12Resource` ainda tem outra referência, um objeto COM nosso entra como dado privado do recurso (mesmo mecanismo do `give_back_with`) e é solto na destruição; contam bytes/quantidade/total criado por tipo (`committed`, `pooled`, `target`). Linha nova `texture zombies` (a cada 10 s) com também `idle_held_by_lists` e `idle_held_by_slots` (idle por tempo que a soltura não pôde levar: lista segura × outra referência, p.ex. `kept`) em contagem e MB, o tamanho do que o `kept` segura.
* **`unaccounted_mb`** (`used − ledger`, sem o teto de 512 MB) na linha `card memory ledger`.
* **Ledger verdadeiro:** `CommittedTex` soma os zumbis `committed` até a destruição. A peça do pool já está no heap do bloco (`TexPoolHeaps`, inteiro).
* **Vítimas:** o `let_go_idle` só solta textura com `strong_count == 1` **e** `references == 1` (sem lista e sem slot em `kept`): a preferência por "sem slot em `kept`" já é estrutural; agora os candidatos retidos são contados (`idle_held_by_*`). Soltura de textura referenciada nunca conta como redução.
* **Dreno do bloco mais frio** (pool): até 4 blocos por vez, os de maior parcela de peças ociosas e sem referência (`idle*1000/held`, reavaliado a cada passada); do bloco em dreno não se corta peça nova e solta-se só peça ociosa sem referência (até 512 por passada, sem contar como redução); o bloco volta à placa ao esvaziar, mesmo dentro dos vazios mantidos. **Não** se esvazia bloco à força. Em `Normal` o dreno é desligado. Telemetria: `texture_blocks_returned`, `texture_blocks_draining` (e `staging_blocks_returned`).
* **Gate de bloco novo (item 4):** além de `used + 16 MiB < soft_cap`, exige `textures() + 16 MiB ≤ tex_quota` (textures = pool + committed com zumbis); a cota cai quando os `Targets` crescem.
* **Não mexido (item 5):** os slots de `kept` (neutral + fence, portão do §1.1): passo próprio depois de medir os zumbis. `Targets`/`Twin` também não.
* Offline: 504 testes ok (teste novo do zumbi com device real, teste do dreno), `clippy` 0 avisos, `policy`, `check --features diagnostics`, `release --features ab`.
* **No run, olhar:** `texture zombies` (committed/pooled/target em MB e `idle_held_by_slots`), `unaccounted_mb`, tempo em `Critical`, `texture_free_mb > 0`, `texture_blocks_returned`/`draining`.

### Pós-revisão do 2A.2 (`2026-12-04`, offline, não commitado)
* **Dreno de bloco desligado por padrão:** `VICTORY_POOL_DRAIN=1` religa (`resource.rs`, `pool_drain_on`). Motivo (§6.7): 1 bloco devolvido contra 5,25 GB de peças soltas (reupload puro). Fica assim até existir a limpeza do `kept`. A medição de ociosos (`idle_held_by_*`) e o `recycle` continuam.
* **`driver_slack` com teto de 1,5 GiB** (desvio do §3.2, registrado lá).
* **Limpeza do `kept` (§1.1): implementada como Pacote 2A.3** (abaixo), depois da revisão do usuário sobre a análise (a)–(d).

### Pacote 2A.3 — limpeza do `kept` só para leitura visível (`2026-12-04`, offline, não commitado, aguarda 1 run)
Análise provada no código (aprovada): o carimbo de uso (`r.host.used`) só é escrito em `hosted()`; o caminho rápido do `mirror` e a leitura bindless por índice não o tocam. Logo "ocioso há 3 s" **não enxerga** leitura só por índice. O `idle_held_by_slots` (13–23 mil, 1,3–1,8 GB no 2A.2) mistura textura viva e morta. Slot com memória desmapeada já era neutralizado por `texture_slot_gone`.
* **Candidatas (só `Critical`; `VICTORY_KEPT_CLEAN=1` liga; **padrão DESLIGADO desde o fechamento da série 2A**, antes era ligado nos runs 2A.3/2A.4, onde não neutralizou nada):** textura `fills`, placed, ociosa ≥ 3 s e ≥ 4 frames, `strong_count == 1` (sem lista), `references > 1`, cujos **slots** (índice `placed.slots_at`) foram **todos** lidos por draw via tabela nos últimos `TABLED_FRAMES` (240) frames (`tabled_lately`), sem flip/`NEW_PENDING`, fora da fila e de `held`, com view 2D/array (o neutro não representa cubo/volume: leria preto). Até 256 texturas por passada. Tudo-ou-nada por textura. **Slots só por índice (cegos) e texturas sem índice não são tocados.**
* **Neutralização** (`HostHeap::clean_slots`, `descriptor/host.rs`): igual a `unmake_neutral` (descritor neutro escrito antes, `clear_twin`, `keep` → `retire_resource` com o carimbo `STARTED + queued`); a cópia do host só sai quando `references == 1` no `let_go_idle` (portão natural: o ref do slot só cai depois de `FINISHED − bury_lag`). Locks: `placed` (em partes de 512, solto) → fila (solto) → um lock de slot por vez (como `texture_views_remade`).
* **`make_listed` (revisão, item A):** o cache de views da gravação (`ListViews`, por thread) guardava o recurso antigo (`ListView.kept`) e continuava a ler/segurar depois da neutralização, duplicando VRAM quando o slot era refeito por `hosted`. **Época global `CLEANED_EPOCH`** (incrementada uma vez por passada que neutralizou algo, depois de neutralizar); `make_listed` faz **uma leitura relaxada** e, se a época mudou, descarta as views da thread (`ListViews::sync`) para refazê-las pelo `hosted`. Desvio do pedido ("geração por slot"): o cache é chaveado pelo *registro*, não pelo slot do título, então a geração por slot não era checável ali; a época global é conservadora (descarta mais, ≤ 1×/s) e custa só o atômico no `tables()`.
* **Reativação:** `Made::set(slot, key≠0)` num slot limpo conta o retorno (`slots_reactivated`, ms neutros); chega por draw via tabela (`mirror`→`hosted`: 0 frames se a cópia ainda existe; senão cópia nova + upload na mesma lista, ou neutro até o flip se `show_new_later`) ou por escrita do título.
* **`neutral()` pré-aquecido** em `probe_view_limit` (fora de lock; log `the neutral texture, made at the start`). **Sampler feedback** registrado no log (`host sampler feedback`, esperado 0 na gfx1010).
* **Contadores (release), linha `texture kept cleanup`** (a cada 10 s): `idle_held_{visible,blind,pending,unindexed}` (contagem e MB: divisão visível × cega do `idle_held_by_slots`), `slots_neutralized`, `textures_cleaned(_mb)`, `slots_reactivated`, `neutral_ms_mean/max`, `slots_neutral_now`, **`never_back_30s`(_mb)** (detector de textura cinza), `host_copies_returned`, `returned_mb`, `returned_pieces(_mb)`.
* **Nota (item F):** para textura lida **só por índice**, a ferramenta do contrato é o **2B** (desmapear mips mantendo recurso e descritor). Os contadores deste run (`idle_held_blind_mb` contra `idle_held_visible_mb`) decidem se o 2B entra.
* Dreno: segue desligado (`VICTORY_POOL_DRAIN=1` religa). Limpeza: só com `VICTORY_KEPT_CLEAN=1` (sem a chave, só os contadores).
* Offline: `cargo test -p victory-gpu --lib -- --test-threads=1` 509 ok (4 testes novos), `clippy` 0 avisos, `cargo xtask policy`, `cargo check --workspace --all-targets --features diagnostics`, `cargo build --release -p victory --features ab`.
* **No run, olhar:** VRAM × budget e tempo em `Critical`; `slots_neutralized`/`slots_reactivated`/`never_back_30s`; `returned_mb`/`texture_blocks_returned`; `idle_held_visible` × `idle_held_blind`; `WARN changed after its upload`; **visual: texturas cinza**.

### Pacote 2A.4 — definição corrigida, medição A, anel Data fora, cota por piso (`2026-12-04`, offline, não commitado, aguarda 1 run)
Decisões do usuário após o run `fase2a3-kept` (§6.8):
* **Definição de candidata corrigida:** antes "todos os slots lidos por tabela nos últimos 240 frames" + textura ociosa 3 s; agora **todos os slots lidos por tabela alguma vez** (`HostHeap::tabled_read_at`, tenths de segundo, 0 = nunca; escrito junto com `tabled`, uma vez por slot e frame de leitura) **e nenhum lido há menos de 3 s**; fora da fila/flip. A premissa "vazio por construção" não vale estritamente (uma leitura entre 3 s e 240 frames é possível), mas a regra `all` dos 240 frames zerou o conjunto; a medição abaixo diz qual era o filtro. Cleaning segue só em `Critical`, 256/passada, limpeza só com `VICTORY_KEPT_CLEAN=1` (padrão desligado).
* **Medição A (release), linha `texture kept cleanup`:** `read_classes` (todas lidas / algumas / só tabela feita / nunca, × peça do pool (p) × própria (c), contagem e MB), `last_read_age` (histograma do tempo desde a última leitura por tabela: <3 s, <10 s, <30 s, <60 s, <5 min, mais), `slots_per_texture` (1, 2, 3-4, 5+). Mais os contadores do 2A.3.
* **Anel Data não nasce com `data_slots` ligados:** pedido grande demais (ou lista com todos os slots) vai direto ao overflow temporário (`uav_buffer_local`, chunk livre reaproveitado por tamanho); o anel só atende o overflow com slots desligados ou falhos (`data_slots::ring_serves_overflow`). **Os chunks de malha próprios agora entram no ledger `Scratch`** (crédito ao criar, débito no `Drop` do `RetiredMeshChunk`): antes não estavam em contador nenhum.
* **Cota por valor esperado (§3.2; ATRÁS DE CHAVE; OK do usuário em `2026-12-04`: ligada no run `fase2a4` com `VICTORY_QUOTA_FLOORS=1`; padrão do binário segue desligado):** `tex_quota = hard_cap − (max(Targets, T_piso) + max(FB, FB_piso) + Scratch + max(slack, slack_piso))`; `VICTORY_QUOTA_FLOORS=1` liga; pisos `VICTORY_QUOTA_TARGETS_MB` (1843), `VICTORY_QUOTA_FRAME_BUFFERS_MB` (512), `VICTORY_QUOTA_SLACK_MB` (1126). Vale para o gate de bloco novo do pool, `admit_texture` e o `over_quota` do `keep_policy`, que chamam a mesma `tex_quota`. Com os números do 1º frame do mundo do run 2A.3 a cota dá ~1,3–1,4 GB (contra ~2,9 GB contados). A linha `card memory ledger` mostra `quota_floors`.
* **Adiado (item 5):** B (neutralizar o `blind`/leitura só por índice) — sem detector é textura cinza permanente; **D** (bitmap de slots lidos no shader traduzido, estilo sampler feedback por software) como **frente própria**; **2B só para committed grandes** (~0,6 GB; piso `tiles::floor()` 1 MiB, caminho desligado), não para as peças de 64 KiB do pool.
* Offline: `cargo test -p victory-gpu --lib -- --test-threads=1` 513 ok (+4), `clippy` 0 avisos, `cargo xtask policy`, `cargo check --workspace --all-targets --features diagnostics`, `cargo build --release -p victory --features ab`.
* **No run, olhar:** estado na entrada do mundo (não pode ir direto a `Critical`); `used` ≤ 97 %; texturas totais ~1,3 GB (com `VICTORY_QUOTA_FLOORS=1`); fila de espera de texturas; visual (textura faltando contra antes); o histograma `last_read_age` e `read_classes`; `slots_neutralized`/`never_back_30s`; `scratch_mb` sem o +128 MB do anel `Data`.

### Pacote 2B — NÃO iniciado (decidido para depois do run do 2A)
* `tiles.rs` dinâmico (§3.6): contabilizar `STATS[3]` no ledger, `give_locked` com tiles livres sem `room`, pular `CopyTextureRegion` em mip sem tiles, desmapeamento em 3 passos. O caminho está **desligado** na base (`VICTORY_LEVELS_ON_DEMAND` não está no bloco oficial); só vale se for religado.

## 6. Descobertas dos runs

### 6.1 1º run (`run-belobug-fase1-vram.log`, Pacote 1)
* **Ganho real em texturas:** ~1,76 GB residentes nos eventos "no room" (antes ~1,31 GB); reservas fantasma (`targets_kept` ~720 MB + `card_kept` ~136 MB) zeradas; 140 depth textures com UAV (antes 62). Sem ganho de fps mensurável (cena diferente: 8,7 mil contra 5,5 mil draws/frame).
* **O anel `Data` estava subdimensionado:** 128 MiB (8 chunks de 16 MiB) contra 25–34 listas segurando 16 MiB cada (cada lista com malha indireta pede `mesh_indirect::bytes()` = 16 MiB e segura até aterrissar). 71 % de recusa (67.416 de 94.739), overflow vivo 276–420 MiB + 64–232 MiB "retiring", estado preso em `Critical` (62 de 84 amostras, 51 oscilações Tight↔Critical).
* **16 MiB não é folga:** o pico foi 965 grupos num dispatch e 7–53 grupos/frame já eram descartados; o uso médio por lote é ~10 %, mas o pico é 100 % e só se conhece na GPU (bump no shader).
* **Head-of-line e atraso de liberação:** o lease só é solto em `release_on_landing`, após `read_backs`/`card_done`/copy-back no relay (`host.rs`, via `release_tables`), e o `reclaim(finished)` do `bury` só libera slots `After(n)` (caminho de `Drop`). A ordem de alocação (gravação paralela) difere da de liberação (aterrissagem).

### 6.2 Run A/B (`run-belobug-fase1b-slots-ab.log`, `VICTORY_AB=60,VICTORY_DATA_SLOTS`)
| | Slots desligados | Slots ligados |
|---|---|---|
| Scratch médio | 623 MB | 258 MB |
| VRAM usada | 4.973 MB | 4.720 MB |
| Amostras em `Critical` | 21 de 23 | 3 de 21 (15 Tight, 3 Normal) |
| Chunks de malha criados por fase | 1,5 mil a 3,3 mil | 0 a 407 |
| Recusa do anel `Batch` (16 MiB) | 20 % | (32 MiB: 0 %) |

* **Telemetria dos anéis (modo desligado):** `blocked` (head-of-line) = 39 % das recusas do `Data`; regiões retidas em média 213 ms, até 5,2 s.
* **Frame time:** a mediana ficou pior com slots ligados (3,3 contra 4,6 fps; 35,4 contra 26,6 ms por mil draws), com `on_gpu` igual (83 contra 85 ms). **Causa: surto de texturas, não bolha dos slots.** Com a VRAM liberada a fila de texturas volta a admitir: cópias de textura criadas por fase 6,3 mil a 18,5 mil (ligado) contra 0,3 mil a 2,8 mil (desligado); uploads 9,8 mil a 28,9 mil contra 1,5 mil a 3,8 mil. Dentro do modo ligado a mediana segue o surto (224 ms com < 300 cópias, 288 ms de 300 a 1.500, 384 ms com > 1.500; o modo desligado fica em 219 ms). O relógio do card mostra mais ociosidade na fase ligada (191,6 contra 112,8 ms por frame sem nada na fila; ocupação 57,8 % contra 70,8 %), ou seja, o atraso está no lado CPU/título. Batches e passes por frame iguais nos dois modos; `data_slots` registrou 0 pedidos grandes demais e 0 recusas por lista com todos os slots em uso.
* **Limite da evidência:** a cena muda entre fases, a alternância do A/B força ciclos de pressão e são só 4–5 fases de cada lado.
* **Ciclo soltar↔readmitir:** nas fases ligadas só 1,75 transições/min (Tight↔Critical), mas 814 MB/min de texturas criadas (contra 111 MB/min nas desligadas) com o nível de texturas parado em ~1,9–2,2 GB: o `keep_policy` soltava até 80 %/84 %, abaixo das saídas da histerese (87 %/92 %), e `admit_texture` seguia admitindo em Tight até o hard cap. Corrigido no Pacote 1b (§5). Nas fases desligadas (e no 1º run: 108 transições em 14,8 min) o ciclo passava por Normal.
* **Twins:** 69 vivos, ~64 MB (14 usados no último frame, 40 entre 100 e 1000 frames atrás).

### 6.3 Origens das esperas de `MakeResident`/`mapped()` (fim do run A/B)
Total 301 mil de `MakeResident` (98,8 s) e 175 mil de `mapped` (22,3 s). Por origem:

| Origem | Resident | Mapped | Observação |
|---|---|---|---|
| `resource.rs:2760` | 99,3 mil, 27,1 s | 99,3 mil, 11,9 s | texturas committed por textura |
| `texture.rs:1911` | 110,5 mil, 21,0 s | 0 | staging de upload por textura, sem pool |
| `mesh_scratch.rs:72` | 12,7 mil, 18,9 s | 12,7 mil, 1,7 s | chunks de malha em overflow (~1,5 ms cada); os slots os eliminam |
| `host.rs:7709` | 27,4 mil, 8,2 s | 27,4 mil, 4,0 s | budget de 256 B em memória compartilhada, por lista |
| `host.rs:7763` | 27,4 mil, 8,6 s | 27,4 mil, 3,4 s | budget de 256 B na placa, por lista |
| `shadow.rs:5906` | 2,3 mil, 5,4 s | 2,3 mil, 0,4 s | |
| `host.rs:2160` | 8,6 mil, 3,1 s | 0 | |
| `host/send.rs:158` | 518, 3,1 s | 0 | |

* **Os budgets** são `OnceLock` por `HostList`; a lista é descartada após 16 usos (`VICTORY_LIST_REUSE_MOST`), se o pool ocioso (512) está cheio ou se não rodou, e os dois buffers são refeitos (um buffer committed ocupa 64 KiB de VRAM). Não cabem no `frame_ring`: o compartilhado é lido e escrito pela CPU e o da placa passa por `COPY_DEST`/`UAV`/`COPY_SOURCE` durante a vida da lista. Solução: o pool de budgets do Pacote 1b.
* **`texture.rs:1911` e `resource.rs:2760` são consequência de `VICTORY_TEXTURE_POOL=0`:** `pool::staging` devolve `None` quando `pool::on()` é falso, o que cai no `upload_buffer(total)` por textura; a mesma chave desliga o pool de blocos de textura. A chave foi adotada em 27/11 (`b3-pool`: VRAM −0,8 a −1,5 GB, mas risco de +1,5 a 2 GB de memória compartilhada com `WINDOW_KB`+`TAILS`). A admissão de texturas com `TEXTURE_POOL=0` tem custo de CPU que só o Pacote 2 resolve.
* **Notas para o Pacote 2:** (a) separar a chave do pool de staging (RAM do PC) da do pool de blocos de textura (VRAM); o staging precisa de teto próprio e de entrar no `shared_pressure` (conversa com a Fase 2); (b) `keep_policy`/`admits` usam `used` menos os blocos livres do pool enquanto `next_state` usa o `used` bruto: unificar a base quando o `tex_pool` ligar; (c) `mapped()` segura um mutex global durante a espera, serializando todas as threads.

### 6.4 Run de fechamento (`run-belobug-fase1c-fixo.log`, Pacote 1b, modo fixo, 21 min, `02:32–02:53`)
**Bateu com o §7:**
* 0 `ERROR`, sem `0x887A`/device removed. **0 amostras em `Critical`**; uma única transição (Normal→Tight aos `02:35:33`, frame 3438) e 101 de 118 amostras em Tight. `used` máximo 94,2 % do budget (≈ 4,7 GB de 5,08 GB em regime), nunca ≥ 97 %.
* Slots de `Data`: 127 mil chunks, 0 grandes demais, 0 recusas; o anel `Data` nunca nasceu. `mesh_scratch.rs:72` saiu da tabela de esperas. Anéis `Commands` e `Batch`: 0 recusas.
* Pool de budgets: as esperas de 256 B caíram de 27,4 mil para ~1,1 mil cada (`host.rs:7717`/`7780` neste build).

**Fora do previsto:**
* `scratch_mb` ~141 MB (previsto 256–300: sobra folga). Pico do `Batch` em 31 MiB dos 32 MiB: sem recusa, mas justo.
* **Texturas presas em Tight:** `Targets` cresceu de 1.403 para 1.824 MB no run e comeu a cota (`texture_quota` 2.493 → 1.924 MB; texturas committed 2.060 → 1.678 MB). O `used` fica sempre um pouco acima do `soft_cap` (≈ 4.671 MB), então `admits()` recusa quase tudo: 167 eventos "the card has no room" (`texture_room_mb=0`) e fila de espera de 4,5 mil → 7,8 mil texturas. `driver_slack` saturado no teto de 512 MB (o ledger subconta).
* Texturas enviadas: 9.770 MB (213 mil), média ~465 MB/min, de ~620 no começo a ~170 no fim. **Não comparável** com os "111 MB/min" do §7 (o log só traz `uploaded so far`, não o MB criado).
* Esperas totais: 440,8 mil de `MakeResident` (114,5 s) e 190 mil de `mapped` (24,1 s). **~82 % são de textura:** `resource.rs:2760` (177 mil, 51,8 s + 22 s mapped), `texture.rs:1911` (209 mil, 39,1 s) e `shadow.rs:5906` (3,4 mil, 5,9 s); as duas primeiras são consequência de `VICTORY_TEXTURE_POOL=0` (§6.3). `host.rs:2160` (19,4 mil, 5,5 s), `host.rs:7620` (21,1 mil, 5,5 s) e `host/send.rs:158` (879, 3,7 s) seguem sem dono identificado.
* **`Twin`:** 139 vivos, ~112 MB, 137 deles sem uso há > 100 frames (no A/B eram 69, ~64 MB, ~19 MB ociosos). Pequeno (~2 % do budget), mas **rever o descarte do `Twin` ocioso** (§5) no Pacote 2.
* `WARN` "a texture picked by index changed after its upload": 192 (24 no 1º run, 79 no A/B); cresce com o tempo de run e com a fila de espera.
* fps (sem valor de decisão, a cena muda): mediana 5,2 / média 8,55, GPU ~77 ms; primeiros 3 min a 23 fps, depois 4–11 fps por janela de 3 min.

### 6.5 Run `fase2a-pool` (`run-belobug-fase2a-pool.log`, 2A, 24,5 min, `11:52–12:16`)
* **Ganho de esperas mantido:** `MakeResident` de ~440 mil (114 s) para ~75 mil (~37 s); `resource.rs:2760` e `texture.rs:1911` quase sumiram. fps 5–7 com janelas ruins (2,7 e 3,4). `0 ERROR`.
* **Regressão de VRAM:** `Normal` → `Tight` (`11:54:49`) → `Critical` (`12:00:51`) e **nunca saiu** (86 amostras `Critical`, 34 `Tight`, 14 `Normal`); `used` até **5.642 MB** contra budget 5.148 (110 %). 113 eventos "the card has no room". Blocos do pool fixos em 1.824–1.840 MB, com ~500 MB livres espalhados (`texture_free_mb` 523 de 1.824): o estado lê o `used` bruto e o espaço livre dentro de bloco parcial não volta à placa. `Targets` 1,4 → 2,05 GB.
* **(a) ledger:** `TexPoolHeaps` conta blocos × 16 MiB (`texture_pool_mb` = `texture_blocks_mb` = 1.824); o pool **não** é o "~1,1 GB sem dono". O sem dono (`used` − ledger) ficou em ~0,7 GB aos 2,3 GB de `used` e ~1,05–1,1 GB de `11:56` ao fim, já com o mundo carregado; é anterior ao pool (o `driver_slack` saturava em 512 MB no §6.4) e não foi atribuído.
* **(b) soltura em `Critical`:** pelo código, o `let_go_idle` somava `host.bytes` de toda textura solta ao alvo `used − 90 %` mesmo que a peça do pool não baixasse o `used`, e repetia a cada passada. Medida indireta: com o retido plano (~1.300–1.370 MB), os uploads de `picked by index` subiram ~100–120 MB/min (1.300 → 2.754 MB em 14 min), isto é, soltar e refazer. A contagem direta (`KINDS[2]/[3]`) só existia no log `diag`; agora está na linha `texture pools`.
* **(c)** `textures cut from blocks made while lists ran`: **0** (corrida de 25/11 não se manifestou). `WARN a texture picked by index changed after its upload`: **152** (192 no §6.4). `0` device removed.
* **Fim do run:** `0xc0000005` (escrita em 0x0) às `12:16:46`, com o card em `Critical` há 16 min, `used` 5.642/5.148. Mesma família de assinatura do ERR-033, mas o ERR-033 é leitura e ocorria aos ~50 s do `L35P`: não confirmado se é o mesmo. A porta do carro que não abria (animação ocorrendo) não tem causa identificada no log.

### 6.6 Run `fase2a1-pool-2` (`run-belobug-fase2a1-pool-2.log`, 2A.1, ~11 min, `12:54–13:05`, janela fechada pelo usuário)
* **Limpo:** boot passa do frame 4, `0 ERROR`, sem crash. `WARN changed after its upload`: 30; `textures cut from blocks made…`: 1.
* **Esperas mantidas:** 33,6 mil `MakeResident` (16,2 s) e 16 mil `mapped` (2,7 s) em 11 min (~3 mil/min; baseline sem pool: 440 mil em 21 min, ~21 mil/min). `resource.rs:2816` (committed > 64 KiB) 8,1 mil, 3,9 s. fps 5,7–9,1 nas janelas do mundo.
* **VRAM não resolvida:** `Normal` → `Tight` (`12:57:13`, used 4.676) → `Critical` (`12:57:14`, 4.979) e **ficou** (46 de 61 amostras `Critical`); used 5.221 → **5.808 MB** (113 % do budget 5.125). 48 eventos "no room".
* **Por quê:** (1) na carga o pool foi de 240 para **1.392 MB** (88 blocos, ~22 mil texturas de 64 KiB) em ~40 s, enquanto `Targets` iam de 0,38 para 1,34 GB; depois `texture_free_mb = 0` o run todo: todas as peças seguradas, nenhum bloco inteiro ocioso, então nada volta à placa. (2) piso não solto: Targets 2,0 + pool 1,39 + frame buffers 0,52 + scratch 0,14 = 4,1 GB no ledger, mais ~1,7 GB sem dono = 5,8 GB. (3) as texturas committed (~600 MB) são as únicas soltáveis e já não bastam.
* **Churn:** `textures_let_go` 28.707 (≈2,0 GB) em 8,5 min, dos quais 22.848 são `pieces_recycled` (~2,7 mil/min) com `free_piece=false` o tempo todo: o pool pequeno funciona como cache LRU de 1,4 GB, trocando peças sob demanda (a política do item 4 funcionou como escrita; não baixa o used).
* **Sem dono (used − ledger), CORRIGIDO:** o "~1,74 GB" que reportei antes estava errado (a extração ignorou `committed_textures_mb`, ~600 MB). Série certa, com todas as classes: run de fechamento sem pool **157 → 408 → 524 MB** (cresce devagar), `fase2a` (tudo no pool) **1.047–1.104 MB**, este **1.117–1.156 MB** (degrau de ~370 MB na carga, às `12:56→12:57`, depois plano e levemente decrescente). Não acompanha os bytes soltos por minuto: soltou 137–313 MB/min (2,2–5 mil texturas/min) enquanto o sem dono ficou em ~1.120–1.156 MB; ou seja, a série de soltura não explica o nível, só um possível estado estacionário (criação = destruição) que o medidor do 2A.2 vai mostrar.

### 6.7 Run `fase2a2-pool` (`run-belobug-fase2a2-pool.log`, 2A.2, ~11 min, `13:23–13:34`, janela fechada pelo usuário)
* **Limpo:** `0 ERROR`, sem crash; `WARN changed…` 26; `textures cut from blocks…` 0. Esperas: 28,6 mil `MakeResident` (12,9 s) e 10,7 mil `mapped` (1,6 s). fps 3,3–9,8 (janelas de 3,3–3,8 fps entre `13:26` e `13:30`).
* **Ainda em `Critical`:** `Normal` → `Tight` (`13:26:05`, 4.677) → `Critical` (`13:26:06`, 5.121) e ficou: 47 de 61 amostras; `used` 5.316 → 5.447 MB (budget 5.108); `Targets` 1,44 → 1,66 GB (menor que os 2,05 do `fase2a`; a cena difere).
* **Hipótese dos zumbis REFUTADA:** zumbis criados no run todo: `committed` 12, `pooled` 55, `target` 5; vivos ≈ 0 MB. `unaccounted_mb` ficou plano em **1.130–1.151 MB** (já 699 MB aos `13:24:47`, com só ~540 MB no ledger e 7 pipelines; 1.143 aos `13:26:49`, com 2.881 pipelines: um degrau de ~380 MB junto com ~2.860 `first bind`, ≈ 130 KB por pipeline, só correlação). Não é soltura pendente.
* **O que prende a memória (medido):** `idle_held_by_slots` = **13.352 → 23.149 texturas, 1,28 → 1,79 GB** (ociosas por tempo, sem lista, mas com outra referência COM no recurso: o `kept` dos slots). Contra ~2,0 GB de texturas no total (pool 1.424 + committed ~583): 65–90 % do que o `let_go_idle` poderia soltar está preso por slot. `idle_held_by_lists` = 0. Isso justifica o passo próprio "limpar `kept`" (neutral + fence, portão do §1.1).
* **Dreno ineficaz e caro:** `texture_blocks_draining` = 4 o run todo, `texture_blocks_returned` = **1** (um bloco em 8 min); o pool ficou em 1.424 MB. Em compensação `textures_let_go` = **79.138 (5,25 GB)** em ~8 min, ~10 mil texturas e ~650 MB/min, contra 2,0 GB no 2A.1 (a média solta, 68 KB, mostra que quase tudo é peça do pool): o dreno solta até 512 peças ociosas por passada de blocos que não esvaziam (o resto está preso pelo `kept`), e o título refaz as texturas em outros blocos. É reupload puro (conta nas janelas de 3,3 fps).
* **Conclusão:** o dreno por "bloco mais frio" só pode devolver bloco inteiro se o resto sair do `kept`; sem isso, é churn. Sugerido: desligar o dreno (ou limitá-lo a bloco 100 % ocioso, que a regra `whole` já cobre) até existir a limpeza do `kept`.

### 6.8 Run `fase2a3-kept` (`run-belobug-fase2a3-kept.log`, 2A.3, ~9,5 min, `14:13–14:22`, janela fechada pelo usuário)
* **Limpo:** `0 ERROR`, sem crash/device removed. `sampler_feedback_tier=Some(0)` (sem detector de leitura por índice na gfx1010). `neutral()` criado no boot. `WARN changed…` 70 (26 no 2A.2; cena/tempo diferem). Esperas: 32,3 mil `MakeResident` (15,5 s) e 17,6 mil `mapped` (3,2 s). fps 4,1–6,8 após a carga.
* **A limpeza não rodou: 0 candidatas em 353 passadas.** `idle_held_visible=0` o run todo; `slots_neutralized=0`, `slots_reactivated=0`, `never_back_30s=0`, `returned=0`. Nenhum risco visual por construção (nada foi neutralizado).
* **Divisão do `idle_held_by_slots`:** `blind` 20.313 / 1.715 MB (14:15) → 10.318 / 928 MB (fim); `unindexed` 90–177 / 13–43 MB; `pending` 0. Tamanho médio ~85 KB (quase tudo peça de 64 KiB do pool). Há tráfego de tabelas em massa (781 mil escritas de slots de tabela, 466 mil "taken out as read through a table"), e o pass por índice subiu só 8.459 texturas (476 MB) no run todo, menos que o blind (10–20 mil): ao menos parte do blind foi enviada por draws via tabela e depois não foi lida na janela de 240 frames (ou tem um slot cego entre vários — `all` da regra). **Não distingue** "fria de verdade" de "lida só por índice".
* **VRAM:** `Normal` → `Tight` (`14:15:29`, used 4.685, frame 3745, texturas 2.592 MB, targets 729, FB 383) → `Critical` 1 s depois (used 4.965, targets 884, FB 503) e **ficou**: 41 de 54 amostras; used 5.606 → **5.968 MB** (budget 5.09–5.11). Pool 1.680 MB (nasceu em ~1 min, na carga, em `Normal`), committed 580–700, targets até 1.785, FB 503 → 270 de scratch (anel `Data` nasceu: 9 pedidos grandes demais para um slot, +128 MB), sem dono 1.10–1.16 GB. Para sair de Critical é preciso `used < 92 %` (~4.690 MB): −1,2 GB; o `blind` inteiro vale 0,93 GB e a peça do pool só volta com o bloco todo.
* **Churn:** `textures_let_go` 24,7 mil (1,86 GB) em 8 min, 18 mil `pieces_recycled` (~2,2 mil/min, LRU do pool), `refused_for_card_room` 508; dreno desligado (`draining=0`, `blocks_returned=0`).
* **2B não alcança esta massa:** `tiles::floor()` = 1 MiB (`VICTORY_LEVELS_MIN_KB`, mín. 64 KiB) e o caminho segue desligado; textura ≤ 64 KiB do pool é 1 tile.

### 6.9 Run `fase2a4` (`run-belobug-fase2a4.log`, 2A.4 com `VICTORY_QUOTA_FLOORS=1`, ~5,5 min, `14:40–14:45`, janela fechada pelo usuário)
* **Limpo:** `0 ERROR`; `WARN changed…` 24; anel `Data` não nasceu (`ring_data=(0,0,0)`, `scratch_mb=142`; 0 pedidos grandes demais neste run, então o desvio ao overflow não foi exercitado).
* **Cota por piso funcionou como VRAM:** `Normal` → `Tight` 14:41:59 (used 4.657) → `Critical` só às 14:44:44 (3 min depois, contra 1 s no 2A.3); 7 de 33 amostras `Critical` (21 %, contra 76 %); `used` 4.69–5.0 GB, máximo 98,1 % do budget (o alvo era ≤ 97 %) contra 5,6–5,97 GB (116 %) no 2A.3. Pool 1.072 MB (1.680 no 2A.3), cota ~1,29–1,31 GB, texturas 1,6 GB (committed 545 MB + pool; excedem a cota em ~0,3 GB porque estão presas).
* **Custo visível (relato do usuário: mais textura branca):** fila de espera 12–17 mil (10–15 mil no 2A.3), uploads por índice 1.115 MB contra 1.350+ MB em tempo equivalente; 274 blocos novos recusados. O neutro (cinza médio 0x80) lê como claro/"branco" em muitos mapas.
* **Desempenho: sem ganho.** fps médio 4,8 (4,99 no 2A.3); últimos 40 s em `Critical`: 2,0 e 1,8 fps. A pressão de VRAM não aparece como limite do fps neste título (5 fps tanto em `Normal` no run fixo antigo quanto em `Critical`).
* **Medição A (resposta definitiva):** 10.186 texturas idle presas por slot (872 MB) são **100 % classe `never`** (nenhum slot jamais lido nem feito por tabela), **1 slot por textura** (8.762 peças do pool, 547 MB; 1.424 próprias, 324 MB). Batem com os ~9,5 mil/535 MB do pass por índice. Logo: são texturas lidas **só por índice**. `visible=0` não era bug da definição; o conjunto "lido por tabela e quieto" é vazio. `last_read_age` todo zero.
* **Consequência:** o `used` ocioso é cego a elas (nada carimba o `used`), elas não podem ser soltas sem detector, e a cota só congela o conjunto residente carregado primeiro, fazendo esperar as que o jogador precisa depois (textura branca/cinza). Só o item **D** (bitmap de slots lidos no shader) tira isso do escuro; 2B não alcança peça de 64 KiB.

### 6.10 Comparação 2A.3 (sem piso) × 2A.4 (`VICTORY_QUOTA_FLOORS=1`) — janela do mundo (`2026-12-04`, leitura dos logs por subagente)
Janela: a partir da carga (A = `14:15:34`, 79 amostras de fps, ~6,9 min; B = `14:42:32`, 37 amostras, ~3,1 min; B termina em colapso de 1–2 fps nas últimas 6 amostras). `(N being made)` = 0 em todas. Médias puxadas por stalls; medianas mais fiéis.

| Métrica | 2A.3 (A, sem piso) | 2A.4 (B, com piso) |
|---|---|---|
| fps média / mediana | 4,87 / 4,90 | 4,81 / 4,70 |
| fps sem stalls (< 2,5 fps) | 5,20 / 5,05 (n=72) | 5,32 / 5,10 (n=32) |
| `on_gpu` média / mediana (ms) | 84,3 / 73,7 | 60,5 / 68,4 |
| `heap buffers X passes` (X por frame) | 0,96 (mediana 1,0) | 0,96 (mediana 1,0) |
| `heap buffers … passes Y ms` média / mediana | 13,1 / 7,6 (máx 128) | 8,6 / 6,0 (máx 35,5) |
| ocupação (`the card about N% busy`, amostras de 1 s) média / mediana | 72,8 % / 78 % | 61,2 % / 67 % |
| `nothing of ours queued` (ms/frame) média / mediana | 77,2 / 41,9 | 136,3 / 62,3 |
| CPU `preparing` (ms) média / mediana | 112,1 / 77,4 | 155,9 / 97,2 |
| `used` / budget: média / máx | 114,4 % / 117,3 % (5.832 / 5.985 MB) | 95,9 % / 98,1 % (4.878 / 4.997 MB) |
| Estado nas linhas do ledger | Critical 40/40 | Tight 12, Critical 7 de 19 |
| `texture_quota_mb` média | 1.422 | 1.298 |
| ERROR / WARN | 0 / 121 | 0 / 76 |

* **Janela de mesma duração** (A #25–61 × B #25–55, antes do colapso de B): fps 5,27 × 5,32; `on_gpu` 59,7 × 60,0 ms. A vantagem de `on_gpu`/ocupação da tabela é de janela e de stalls (A inclui 7 min com stalls de 750–1050 ms), **não efeito da cota**. `heap buffers` (contagem) é idêntico; o tempo `passes Y ms` é menor em B, mas com poucas amostras e máximo de A em stall.
* **Leitura:** o piso baixou o `used` de ~114 % para ~96 % do budget e tirou o card do `Critical` permanente, sem ganho de fps (decisão de fps só em `release` e janelas comparáveis); o custo (fila de texturas maior, textura cinza/branca, §6.9) segue. Poucas amostras em B (37; ledger 19 linhas).

**Conclusão:** Pacote 1 fechado (estabilidade e anéis/slots/budgets confirmados). A espera de textura e o teto de Tight são o escopo do Pacote 2.

### 6.11 Run `low1` (`run-belobug-low1.log`, pools ligados, `VICTORY_AB=60,VICTORY_READ_LOW`, ~9 min, 8 fases)
* **Limpo:** 0 `ERROR`, 0 `0x887A`.
* **Carga:** `Normal → Tight → Critical` no mesmo frame (2955, 22:27:41); `used` 1.795 → 3.851 → 4.876 MB em ~20 s; pool 15 → 78 blocos (1,2 GB); `targets` 376 → 1.231 MB e `frame_buffers` 0 → 523 MB, sem portão. `Critical` até o fim (~7 min), `used` 96–98,7 % do budget; recusas por sala do pool 0 → 565.
* **`used` efetivo (§8 do design) não disparou:** `admissions_refused_by_pending=0`, `pending_mb_max=35`: a amostra do DXGI não estava velha; o salto vem de targets/frame buffers.
* **LOW × sem LOW (fases 4–7, comparáveis):** 4 off 5,65 fps / `on_gpu` 80,9 ms / heap buffers 12,65 ms; 5 on 4,21 / 105,2 / 21,76; 6 off 5,02 / 84,1 / 9,94; 7 on 5,12 / 92,5 / 6,95. Sinal inverte entre pares = ruído de cena. LOW alcançou ~110–190 MB (300–500 texturas, 0–2 blocos) de um teto de 1.024 MB; 147 falsos frios em 1.678 LOW (~9 %, piso); um lote de `SetResidencyPriority` levou 85 ms na thread do sweep (~100 ms em 96 chamadas).
* **RAM:** `non_local_used_mb` 1,1 → 5,6–6,3 GB e privado 17–18 GB (zona do #126), sem diferença entre fases com e sem LOW.
* **Base do pool (sem run novo, amostras em cena do `shared_pressure`):** memória compartilhada da DXGI 6.042 MB (`leitura2`, pool off, 51 amostras) × 6.178 (`leitura3`, on, 27) × 6.152 (`low1`, on, 20); + staging 128 MB → +0,1–0,26 GB: base fica com o pool ligado.

## 7. Run de fechamento do Pacote 1 (modo fixo, sem `VICTORY_AB`) — executado, ver §6.4
Critério do §4, não fps: a admissão de texturas com `TEXTURE_POOL=0` tem custo de CPU que só o Pacote 2 resolve. Esperado:
* texturas criadas/min perto de ~111 MB (nas fases ligadas do A/B eram ~814 MB), nível de texturas em ~1,9–2,2 GB;
* menos entradas e menos tempo em `Critical`; `used` ≤ 92–97 % do budget;
* na tabela por origem, `mesh_scratch.rs:72` e `host.rs:7709/7763` perto de zero (crescem só até o pico de listas vivas);
* `scratch_mb` ~256–300 MB (anel `Commands` 16 + `CopyBetween` 16, slots 64, `Batch` 32, mais os budgets em pool);
* zero regressão visual (profundidade/stencil nas sombras e malhas), a conferir pelo usuário.
