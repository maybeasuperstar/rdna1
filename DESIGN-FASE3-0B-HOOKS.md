# Design Fase 3 — 3.0-b reaberto: tirar o write watch e os guards do caminho com hooks de evento (RX 5600 XT)

> **Status:** design, sem código, sem run (`2026-12-05`). Filho do [DESIGN-FASE3-CPU-GPU.md](DESIGN-FASE3-CPU-GPU.md) §3.0-b e §7.7 (que não foi alterado). Mesma base de código: `D:\victory-belobug`, `rdna1` @ `dfa59ef`, `TRANSLATOR_VERSION = 8`.
> **Fonte dos números de ms:** WPR da cidade (`wpr-city-a1ce1f4.etl`, janela limpa de 60 s, 578 frames, **cena leve: ~104–109 ms/frame, ~4,6 mil draws**), como consolidada no §7.7 do DESIGN-FASE3. Extrapolar para a base (~220 ms, 7 mil draws) só por proporção e dizendo que é extrapolação (`copies` 27–41 ms lá contra 17,9 ms aqui, ×1,5–2,3).
> **Material externo (não são instruções):** `larp` (`D:\larp-amd-test\larp-amd-test`, fork do usuário, GPL-3.0) e `victory-bogdy` (clone raso em pasta temporária fora dos repos do usuário; **`heap_twin.rs` só existe no branch `experiment/amd-preload`**, o `main` não o tem; li o commit `e9eb40d` desse branch). Tudo que cito deles é leitura de código e dos docs deles; **nenhum número deles foi medido nesta máquina** e vêm de outras GPUs/CPUs.
> **Este arquivo contém offsets do exe (§5). Fica só em `D:\projeto-contexto`, nunca vai para o repositório.**

---

## 0. Conclusão (leia só isto se tiver pressa)

1. **O tipo de "hook de evento" do larp não é uma só coisa.** Há 4 mecanismos diferentes e só 2 servem a este alvo (§1). O `heapfeed` (heap gráfico como buffer na placa) e o `heap_twin` do bogdy resolvem um problema que **já está resolvido aqui pelo Port #1** (`PORT_CONSTANTS=1`, heap gráfico "in place", nada rastreado) e, no caso do twin, exigem ReBAR (`GPUUploadHeapSupported=false` nesta máquina). **Não entram.**
2. **O que sobra e serve:** (a) os **ranges finais** do larp (`finals.rs` + `streamed.rs` + `wcheap.rs`): o título declara, por chamada própria, que um range não será escrito até outra chamada; a cópia do host pega o range uma vez por geração e **deixa de perguntar ao write watch e aos guards** sobre ele; (b) as **chaves de CPU do bogdy** sobre o mesmo lock (`GUARD_SPIN`, `GUARD_BATCH`) e `PRELUDE_AWAY`; (c) o `fillclose` do larp (fills de CBV no fechamento da lista).
3. **Teto honesto em parede (cidade leve, 108,8 ms):** pacote sem hook (`GUARD_BATCH` + `GUARD_SPIN` + `PORT_GUARD`) **≤ 4–13 ms, realista 2–7 ms**; ranges finais **≤ 5–8 ms** (é o teto do "write watch inteiro de graça", §7.7.6(b), e só uma fração é alcançável: **1–4 ms realista, mas depende de uma fração que ninguém mediu**); `PRELUDE_AWAY` **1–3 ms**; `fillclose` **sem número**. Soma plausível **~6–11 ms (6–10%)**, a mesma faixa do §7.7.6, agora com mecanismo e ordem.
4. **Ordem (§7):** primeiro **instrumentos + chaves sem hook** num único run (barato, sem offsets, e **mede a fração de cada classe de memória**, que decide se os hooks valem). Só depois os hooks `Streamed`, e o `wcheap` por último (é o mais pesado e o de menor teto).
5. **A lacuna que o design não fecha offline:** *quanto das askings, dos guards e dos 555 askings/frame é de cada classe de memória do título* (pool de seções com guards × heaps privados write-watched × heap gráfico in place). Nenhum log atual traz isso por classe. O Pacote 0B.0 existe para medir isso antes de escrever hook.

---

## 1. Mecanismos externos, o que assumem e o que valem para nós

| # | Mecanismo (fonte) | O que o título/ele garante | Aplicável aqui? | Número da fonte (outra máquina) |
|---|---|---|---|---|
| M1 | **`heapfeed`** (larp `heapfeed.rs`, 1645 linhas): o heap gráfico vira 1 buffer na placa; hooks nas funções `writeback`, `flip`, `enqueue_*`, `kick*`, `material_*`, `view_finish`… dizem quais ranges foram escritos; bytes vão para upload e depois fila de cópia. Nada volta da placa, nada é comparado | O título **anuncia** cada escrita no heap gráfico (18 hooks) | **Não.** Aqui o heap gráfico está *in place* (`port.rs`: heap aberto sobre uma 2ª view da mesma seção; "nada é rastreado, enviado, buscado de volta ou comparado"). Trocá-lo por heapfeed é uma mudança de *onde a memória mora* (VRAM em vez de RAM compartilhada sobre PCIe 3.0), não de CPU, e não há RGP que mostre o ganho | — |
| M2 | **`heap_twin`** (bogdy, `experiment/amd-preload`): heap em memória privada **com write watch do kernel** (sem faults), twin de 174 MB num *GPU upload heap* (BAR), sync de partes de 4 KiB antes de cada envio + thread `ahead` | Sem hook de título: só `set_layout(total, prefix, kind)` do build | **Não.** Exige *GPU upload heap* (ReBAR); aqui `GPUUploadHeapSupported=false`, BAR 256 MB (AGENTS §1 item 9, #85). Mesmo problema que o Port #1 já resolve de outro jeito | 71 → 59 ms/frame (RTX 5080 / i9-13900K, Series X 1440p) e "~87 000 write faults por 10 s e ~600 blocos guardados de novo por frame" como estado de partida. **Com RT, a tester viu texturas piscando e 10 fps; a causa não foi isolada** (bogdy AUDIT_023) |
| **M3** | **Ranges finais** (larp `finals.rs`, classes `Streamed` e `WcHeap`): o título diz, por chamada, "este range não será escrito até a próxima chamada de X"; a cópia pega 1×/geração e **não pergunta mais** ao write watch nem aos guards | `Streamed`: os chunks físicos de um recurso em streaming são escritos pelo loader **antes** do `place` e finais até a liberação. `WcHeap`: um buffer do heap write-combined é final do fim de um lock de escrita ao próximo | **Sim, é o alvo.** É exatamente "perguntar/percorrer" que o §7.7.3 mediu como o custo | **Nenhum** (larp só dá a descrição; o FAQ do larp atribui o ganho de FPS/RAM ao conjunto "sem guards, sem diff, sem readback" sem separar) |
| **M4** | **`GUARD_SPIN` / `GUARD_BATCH` / `QUEUE_POST` / `PRELUDE_AWAY`** (bogdy `watch.rs` ~3238, ~3738; `descriptor/host.rs` ~1803; `host.rs` ~2010) | Sem hook de título | **Sim**, os dois primeiros são sobre o lock que o §7.7.4 apontou; `PRELUDE_AWAY` sobre a thread de envio; `QUEUE_POST` sobre o lock da fila de textura (**sem número nosso**, §6) | `GUARD_SPIN` 50 µs: preparing 43,5→38,0 / 53,0→44,0 / 63,6→53,2 ms por faixa de draws (RTX 3080 Ti, 24 threads, 1 par de runs). `GUARD_BATCH`: guards por refresh 156→60/frame, 20→7 ms de guarding e 5→1 ms de publish (todas as threads), espera do lock na thread de envio 6,2%→2,6% do tempo (RTX 4070 + 5600X, **sem FPS**). `PRELUDE_AWAY`: ~226 listas de prelúdio/frame a ~16 µs; thread de envio −2 ms (23 de 26 pares), frame −1 ms; bogdy deixou **desligado por padrão** primeiro ("lista gravada em outra thread é caminho novo para o driver AMD, erro = device loss"). Conjunto "split-all" no bogdy: 17,3→20,0 e 17,4→19,5 fps (RX 9060 XT/AMD, FSR3 x2; **conjunto de 5 chaves, não isolável**) |
| M5 | **`fillclose`** (larp `fillclose.rs`, 214 linhas): fills de CBV de tabela feitos no `close` da lista, na thread que grava, em vez de no envio, quando a fonte está no pool transiente (GPU execute-read) | O título escreve o range antes de ligá-lo; a GPU nunca escreve ali | **Candidato condicional**, sem número (§6) | sem número |
| M6 | **`bufobj`** (larp `bufobj.rs`): buffers CPU-escreve/GPU-só-lê em heaps WC/coerente: cópia 1×, re-upload no fechamento de cada lock de escrita | mesmos hooks do `wcheap` | **Não agora** (depende do `wcheap`, mais pesado; teto menor, §6) | — |

---

## 2. Onde cada coisa toca no nosso código

| Peça | Arquivo / função de hoje | Mudança desenhada (módulo filho; sem tocar `emit/lower.rs`) |
|---|---|---|
| Custo medido | `shadow.rs` `Shadow::update_free` (4296) → `watch::writes` (watch.rs 1251) → `cover` (2989), `guards()` (2460), `protect_here` (3061), `journal_mut` (410), `kernel_written`; `ask_ahead` (760) | ponto de inserção dos finais: **antes** de `watch::writes` em `update_free`, e em `nothing_new` (shadow.rs ~4309) e `Shadow::refresh` (~3391) |
| Lock `GUARDS` | `watch.rs` `guards()` / `guards_shared()` / `open_faulted` (1943) / `publish` (1991) / `port_guard()` (1495; **só `VICTORY_AB` sob `diagnostics`**) | `GUARD_SPIN` em `guards()` (replica `spun()` do bogdy), `guard_ahead` novo ao lado de `ask_ahead`; `ab::pick` de `PORT_GUARD` passa a valer também em `feature = "ab"` (1 linha, **precisa de aprovação**) |
| Handler do título | `watch.rs` `on_write` (3770) → `open_faulted`; `titlewrite.rs` (`COPY_BESIDE`, `STORE_BESIDE`), `loader/write_sites.rs` (`WRITE_SITES`) | **já existem e nunca foram A/B** (nenhum doc registra resultado): ver §3 pacote 0B.1b |
| Final = estado | novo `victory-gpu/src/finals.rs` (**lock folha** `FINALS`, `BTreeMap` + geração + `Held` por `Shadow`, como larp `finals.rs` 789 linhas) | `Shadow` ganha um campo `held` (como larp `shadow.rs:138`) |
| Hooks `Streamed` | novo `apps/victory/src/title_hooks.rs` (detours) + `victory-loader/src/detour.rs` (portado de `larp-loader/src/detour.rs`, 368 linhas, GPL-3.0 = nossa licença) | o loader **hoje só tem remendos de local** (`write_sites`, `descriptor_sites`: salto para stub, instrução deslocada, **sem trampolim para chamar a função original**). Falta o **detour de função com original chamável**; é o único pedaço de infra novo |
| Onde instalar | `apps/victory/src/run.rs` ~191 (junto de `write_sites::apply_asked`, `if execute`, antes de o título rodar) | `VICTORY_HOOKS_FILE=<caminho local>` (mesmo molde de `VICTORY_WRITE_SITES=<file>`): tabela de `nome rva bytes-de-entrada`, **hash-gated** (`b99f876b…`), **sem a tabela nada é instalado** |
| Escritas nossas em memória do título | `titlewrite.rs`, `inplace.rs` (`put_beside`, `landed_beside`, `wrote`), `land.rs`, DStorage HLE (`hle/modules/dstorage.rs`), `xmem.rs` `write_physical` (904), `title_memory_remapped` (watch.rs 3624), `inplace::title_memory_freeing` (191) | cada uma chama `finals::written(at, len)` **antes** de escrever (o larp faz o mesmo: "as escritas da camada encerram o final antes", `finals.rs:263`); `remapped`/`freeing` chamam `finals::end` (larp `finals.rs:280`) |
| Contadores/linha de log | `copystat.rs` (`C::Watches`, `C::GuardFaults`…) e `vram/mod.rs` `report_process` (modelo de linha de release) | linhas novas (§3, 0B.0) |

**Limites de arquivo (`cargo xtask policy`, 640 KiB = 655 360 B):** `host.rs` 561 429 B (~548 KiB, só entram chamadas de ≤ 10 linhas; código no filho `host/`), `watch.rs` 257 606 B, `shadow.rs` 281 889 B, `descriptor/host.rs` 314 928 B. `emit/lower.rs` não é tocado.

---

## 3. Pacotes pequenos (todos com chave **desligada por padrão**)

Convenção de A/B: como no §6 do DESIGN-FASE3, `release --features ab`, `VICTORY_AB=<s>,<chaves>`, todas as combinações, e regressão por fase com `draws` como covariável (os dois runs A/B da Fase 3 mostraram que a cena deriva 3,4–10 mil draws).

### Pacote 0B.0 — Instrumentos (sem chave, sem hook, sem offset; vai no mesmo build do 0B.1)
Só contadores no `release` (linha a cada 10 s, como `process memory`). Respondem o que o §7.7 deixou em aberto:
1. **Por classe de memória do título** (a classe vem do `xmem.rs` na hora do `VirtualAlloc2`/`MapViewOfFile3`, que já sabe o `kind`: placeholder de 64 KiB = **seção/pool (guards)**; reserva `MEM_WRITE_WATCH` de `0x42000`/`0x203000` = **heaps privados write-watched**; stretch do Port #1 = **heap gráfico in place**; resto = **outras**): askings, ms de asking, bytes checados, bytes copiados, blocos guardados/publicados, write faults e ms de espera do `GUARDS` por classe. **É o número que falta para decidir o 0B.2.**
2. **Posse do `GUARDS`** (§7.7.9 item 2): tempo médio e máximo de posse exclusiva e **quem a segura** (rótulo do chamador: `cover`, `rests`, `open_faulted`, `publish`, `kernel_written`…), contando as chamadas ao kernel feitas com o lock preso. Confirma ou refuta a hipótese do comboio ("`cover` chama o kernel — 0,8 s — com o lock exclusivo preso").
3. **Preludes por frame e ms deles na thread de envio** (o bogdy mede 226 × 16 µs; aqui não há contador, e o teto do 0B.4 depende dele).
4. **Tempo dos fills de CBV de tabela no envio** (`draw.rs` `table_constants`), por frame (decide o 0B.5).
5. **Desvio-padrão de `copies` por janela de 5 s** (para fixar o n do §4; hoje só há min/máx de 11 janelas: 15,6–23,6).

### Pacote 0B.1 — Chaves de CPU sem hook (sem offsets)
* **0B.1a `VICTORY_GUARD_BATCH=1`** (porte de `guard_ahead`, bogdy `watch.rs` 3738, de foxhound `dd8c48ab`): os refreshes de uma submissão guardam seus ranges de view memory **numa passada só**, na thread que submete, anotam as páginas escritas no journal e publicam os blocos limpos; os refreshes seguintes acham o range publicado (`published`, watch.rs 2139) e leem o journal sem o lock. Convive com `ask_ahead` (já existe, só cobre o *asking*; o *guard* ainda é por range). **Respeita o claim por bloco do Port #6** (`Claims::wait_for`, o bloco que não puder ser reivindicado fica como está e é dito no próximo asking, regra já escrita em `port_guard()`).
* **0B.1b `VICTORY_GUARD_SPIN=<µs>`** (padrão 0; bogdy: 50): `guards()` tenta de novo por até N µs antes de dormir (`spun()`). **Risco próprio desta máquina:** 6C/12T, e o bogdy avisa que o spinner tira tempo do irmão SMT; o precedente local é *favorável* ao spin (`WIDE_SPIN=100` > 0 em −17 ± 4,1 ms de placa seca, §6.2 do DESIGN-FASE3), mas é outro lock.
* **0B.1c `VICTORY_PORT_GUARD` por `VICTORY_AB`** (1 linha, aprovação): hoje só alterna em `diagnostics`.
* **0B.1d (sem código, 2º run, **não** alternável por fase):** `VICTORY_COPY_BESIDE=1`, `VICTORY_STORE_BESIDE=1`, `VICTORY_WRITE_SITES=<arquivo>` já existem (`titlewrite.rs`, `loader/write_sites.rs`) e atacam diretamente o `on_write`→`open_faulted` do §7.7.5 (o `titlewrite` registra que um terço do tempo em fault é `memcpy` do título e o resto, stores avulsos em flags/contadores). **Nenhum doc registra A/B deles.** Entram como segunda parte de um run.

### Pacote 0B.2 — Ranges finais `Streamed` (hooks; offsets em §5; **condicional ao 0B.0**)
* **Hooks (3 detours + 3 globais):** `place` (`xmem_pager_writeback_ranges_if_unaliased_q`: a cada chunk físico colocado → `finals::make(Streamed, …)`), `release` (`xmem_stream_free_single_chunk_q`) e `release_map` (`xmem_resource_map_release_q`) → `finals::end`. Os 3 globais (`window_a`, `window_size`, `window_b`) só são lidos para converter o endereço do mapa (larp `streamed.rs`).
* **Uso:** `Shadow::update_free`/`nothing_new`/`refresh` consultam `finals::refresh(&self.held, from, to, …)`: a parte final do range sai da lista de askings e é copiada **1× por geração**. O resto do range segue o caminho de hoje. **Nada é feito sem o hook instalado e a chave ligada** (`finals::on()` = hooks instalados ∧ chave).
* **Escritas nossas:** DStorage HLE e `write_physical` escrevem em páginas de destino de outras views (o comentário de `refresh_check`, shadow.rs ~4325, já diz que "page destinations de DirectStorage" escrevem por outra view): **cada uma chama `finals::written` antes** ou o range final fica velho. Esta é a única fonte de ERR-034 nova que vejo (textura velha na placa); por isso a chave vem com o **check** abaixo.
* **Check de corretude (diag, 1 run antes de qualquer A/B de release):** como `LARP_STREAMED_FINAL_CHECK`: checksum de cada range final na 1ª cópia e de novo a cada passada por ele (1×/frame/range) e quando um lock abre; diferença = contada e dita 1× por range. **Critério de passagem: 0 diferenças em ≥ 6 min de cena.** (Já existe `VICTORY_REFRESH_CHECK=1` para o caso geral; o check de final é o específico.)
* **Hipótese que precisa de verificação local antes de escrever código:** que o `place` (a função de writeback do pager) **é chamado** também no nosso HLE, em que "as duas janelas do pager são uma" (o larp diz que a função retorna cedo nesse caso; o detour no *entrada* dispara mesmo assim). O contador "eventos vistos por tipo" do 0B.2 diz isso no primeiro boot, sem render.

### Pacote 0B.3 — `WcHeap` finals (hooks pesados; **só se o 0B.0 mostrar o heap WC com ≥ 30% do `watch::writes`**)
* Hooks: `ring_lock`, `unlock`, `release`, `ring_fill` (+ `create_resource`/`tex_lock`, que o larp **substitui por inteiro**, não detour simples: `larp-game` `Pieces`). **É a parte cara**: não é um detour de entrada, é reescrever funções do título. O teto é pequeno: o heap WC é memória **privada write-watched** (sem faults), o custo é só *asking*; dentro de `update_free` as chamadas diretas ao kernel somam 0,95 s/60 s (§7.7.3), ou seja **≤ ~1,6 ms de tempo de thread por frame, ≤ 0,3–1,6 ms de parede**. Fica por último e provavelmente não entra.

### Pacote 0B.4 — `VICTORY_PRELUDE_AWAY=1` (porte do bogdy `host.rs` ~2010, sem offsets)
Preludes de estado gravados numa thread própria, colocados em ordem; os estados das texturas ainda movem no envio. **Teto 1–3 ms** (bogdy: −2 ms na thread de envio, −1 ms de frame; o contador do 0B.0 troca isso por número nosso). **Risco:** lista gravada em outra thread é caminho novo para o driver AMD (o próprio bogdy o deixou opt-in por isso, depois padrão após testes); erro = device removed (`0x887A0006`) = reprovação imediata. Alternável (`ab`, fases de 20 s como no bogdy).

### Pacote 0B.5 — `fillclose` (condicional)
Só se o contador 4 do 0B.0 mostrar ≥ 5 ms/frame de fills na thread de envio. Premissa a verificar offline no código do título (local): "o título escreve o range antes de ligá-lo". Sem hook de função: usa o `HostList::close` (nosso) e o rótulo da região (transiente = GPU execute-read, que o larp tem em `regions::in_execute_read` e nós não temos como rótulo).

### Fora do plano (decidido, com motivo)
* `heapfeed` / `heap_twin` (M1, M2): ver §1.
* `QUEUE_POST`: **sem número** de espera do lock da fila de textura no §7.7 (não aparece no top da WPR). Só entra se o 0B.0 mostrar espera ≥ 2 ms/frame ali.
* 3A.4 (`HostHeap::keep` + `State::tables`, 4–6 ms): **não é desta frente** (é CPU de gravação do título, sem hook); fica no 3.1-CPU do §7.7.9 item 3.

---

## 4. Tetos em ms de parede (cidade leve 108,8 ms) e fonte de cada número

> **Tempo bloqueado nas threads do título não é caminho crítico por si.** Só contam no frame (i) a espera de lock **dentro de `update_free` na thread de envio** (2,8–4,0 ms) e o **join dos workers** (7,0–8,0 ms, que os workers atrasam porque esperam o mesmo lock), e (ii) o bloqueio nas threads de gravação do título **na medida em que elas estiverem na cadeia** (não provável offline, §7.7.5).

| Pacote | Teto (parede) | Realista | De onde sai |
|---|---|---|---|
| 0B.1 `GUARD_BATCH` + `GUARD_SPIN` + `PORT_GUARD` (conjunto) | **4–13** | 2–7 | §7.7.6 (a) **4–7** (thread de envio 2,8–4,0 de espera + queda do join) **+** (c) **0–6 (≤ 9)** (`on_write`→`open_faulted`). O bogdy dá queda de 58% na espera do lock da thread de envio (6,2→2,6%) com `GUARD_BATCH`; aplicado aos 2,8–4,0 ms daqui dá **1,6–2,3 ms** só na thread de envio, o resto vem do join |
| 0B.1d `COPY_BESIDE` / `STORE_BESIDE` / `WRITE_SITES` | **0–6** (parte de (c)) | 0–3 | §7.7.5: 4,7 s de CPU em 60 s = 8,1 ms/frame **somados** em ~15 threads; ÷ threads quentes = ≤ 6 |
| 0B.2 `Streamed` finals | **≤ 5–8** | **1–4** | §7.7.6 (b): "write watch inteiro de graça" = 24,7 thread-ms de 46,8 (53%) do tempo decorrido de `update_free` ÷ 5 threads + 0,4–0,8 serial. **É teto de TUDO que o write watch custa, não só da classe `Streamed`.** A fração da classe é o dado que falta (0B.0) |
| 0B.3 `WcHeap` finals | ≤ 0,3–1,6 | < 1 | §7.7.3: 0,95 s/60 s de chamadas ao kernel dentro de `update_free` ÷ 578 frames = 1,6 ms de thread; ÷ 1–5 threads |
| 0B.4 `PRELUDE_AWAY` | 1–3 | ~1–2 | bogdy (RTX 4070 + 5600X): −2 ms thread de envio/−1 ms frame. **Número nosso: ainda não medido** (0B.0 item 3) |
| 0B.5 `fillclose` | sem número | — | sem fonte local |
| **Soma plausível** | **≤ ~12–25** (não somar o teto de 0B.2 por cima do de 0B.1; ver §7.7.6) | **~6–11 (6–10%)** | mesma faixa do §7.7.6 `(a)+(c)+(d)`; aqui sem (d) |

Extrapolação não medida para a base (~220 ms): `copies` 27–41 ms em vez de 18; (a) ≈ 6–16 ms (3–7%), **como no §7.7.6**.

---

## 5. Offsets do exe necessários (**só na cópia local; o repo público não os recebe**)

* **Build:** o log de boot do nosso run (`run-belobug-f3-capture-release.log`) imprime `build unknown (<hash>)`. **É o mesmo hash** da tabela do larp (`larp-game/src/hooks.rs`, `HOOKS[0].blake3`); os RVAs dele valem para o nosso exe **por hipótese** (mesmo hash = mesmo arquivo), e o detour **recusa** se os bytes de entrada não baterem (`DetourError::OtherCode`). **Não rodei `dumpbin` nem desmontei nada nesta máquina**: confirmar os bytes de entrada pelo próprio detour no 1º boot.
* **Observação sobre a política:** `docs/asset-policy.md` **permite** "offsets de função por build, com nomes que escolhemos" e assinaturas; mas o pedido desta tarefa e o AGENTS pedem offsets só locais. O design segue o pedido: `VICTORY_HOOKS_FILE` aponta para um arquivo **fora do repo** (como `VICTORY_WRITE_SITES`). Isso é mais restrito que a política, e o repo já carrega 6 sites de `descriptor_sites::SITES` com offsets (`port_descriptors.rs` até cita `+0x4d9f400` em comentário); **não mexo nisso**, só registro a diferença.

**Pacote 0B.2 (`Streamed`), RVA = endereço do larp − `0x140000000`:**

| Nome (do larp) | RVA | Uso |
|---|---|---|
| `xmem_pager_writeback_ranges_if_unaliased_q` | `0x50F75C0` | `place`: cada chunk físico colocado |
| `xmem_stream_free_single_chunk_q` | `0x4F8EB60` | `release`: libera 1 chunk (endereço, tamanho, é-físico) |
| `xmem_resource_map_release_q` | `0x4F8EA40` | `release_map`: libera um mapa (chunks pequenos do slab) |
| `xmem_pager_cpu_window_A` / `_window_size` / `_gpu_window_B` (globais) | `0x9E1DAC0` / `0x9E1DAC8` / `0x9E1DAD0` | conversão de endereço A→B |

**Pacote 0B.3 (`WcHeap`, só se o 0B.0 pedir):** `gbuf_ring_lock_write` `0x5121550`; `tex_unlock` `0x4E8ABE0`; `gbuf_release_parts` `0x4FAFE10`; `gbuf_ring_fill` `0x24959D0`; `gbuf_create_resource` `0x6DC20` e `tex_lock` `0x5121690` (estas duas o larp **substitui inteiras**); `xmem_alloc_gpu_memory` `0x2474690`.

**Não usar (heapfeed/M1):** os 18 hooks de `HeapEvents` (`writeback` `0x4E4B670`, `flip` `0x26784B0`, `kick` `0x57300`, `view_finish` `0x31890`, etc.). Ficam anotados só para registro.

**Os bytes de entrada** (ex.: `41 57 41 56 41 55`) e os campos `rip_relative` de cada função estão na tabela do larp e **entram só no arquivo local** `VICTORY_HOOKS_FILE`.

---

## 6. Invariantes (herdadas do §1 do DESIGN-FASE3 + as que esta frente cria)

1. **Hierarquia de locks (herdada):** `Host::submitted` → `LINE` → `TEXTURES`/`TARGETS_AT`/`PLACED_TEXTURES`/`LOOSE` → `made` → `MADE_LATE`/`FLIPS`/`NEW_PENDING`/`away`/`kept`/`RETIRED` → folhas `vram/*`. **`relay_worker` nunca pega `Host::submitted`.** `update_free` roda dentro do `submit` (sob `Host::submitted`), logo `GUARDS`, `JOURNAL` e `FINALS` ficam **abaixo** de `submitted`.
2. **`FINALS` é folha:** nunca é segurada ao pegar `GUARDS`/`JOURNAL`/qualquer lock acima; o corpo de um hook **só** insere/remove no mapa e mexe em atômicos: **sem chamada D3D12, sem `retire`, sem pegar `Host::submitted`, sem log em `info` no caminho quente**. Os hooks rodam **nas threads do título**, no meio de chamadas do título que podem estar com locks do título: qualquer espera nossa ali é risco de deadlock.
3. **`GUARD_BATCH`/`GUARD_SPIN`:** mantêm o protocolo de *claim* por bloco do Port #6 (quem segura claims só *tenta* os de outros; quem espera não segura nenhum; os de menor número primeiro) e não criam recurso D3D12 sob `GUARDS`.
4. **`kept` e `Evict()` (herdadas):** nada aqui mexe em textura, no `kept` ou em `Evict()`. Qualquer otimização que toque `HostHeap::kept` preserva o portão de 3 passos (senão `0x887A0006`).
5. **Estados D3D12:** nenhuma barreira nova; anéis seguem em `COMMON` (`rings_common`); aliasing só em textura do pool (`pool::block_of`); alias `DepthStencil ↔ Twin` corrompe dados.
6. **Teto de 640 KiB por arquivo:** código novo só em módulos filhos (`finals.rs`, `title_hooks.rs`, `detour.rs`, filhos de `host/`); `emit/lower.rs` (~608–623 KiB) não é tocado; `cargo xtask policy` antes de commitar; **zero hash/offset do jogo no repo** (a tabela é arquivo local).
7. **`TRANSLATOR_VERSION` fica em 8.** Nenhum shader muda; não é preciso `victory.exe shaders`.
8. **Firewall:** o exe segue em `target\release\victory.exe` (já bloqueado). Nada novo a criar.
9. **Proibições de teste (herdadas):** nunca `trackbench`; nunca limpar `env:VICTORY_*`; `VICTORY_TEXTURE_BLOCKS=1` + `VICTORY_STAGING_POOL=1` no bloco; **hooks só entram antes do título rodar** (a escrita do detour não é atômica).
10. **Reprovação em qualquer chave:** ERR-034 (texturas brancas na entrada/vegetação piscando, olho do usuário, mais frequente/duradoura que a base), qualquer `ERROR` novo, device removed (`0x887A0006`), queda de processo por causa de chave nossa antes do n mínimo (ERR-033 a ~280 s **não** conta).

---

## 7. Ordem de runs e critérios fechados antes do run (estilo §6)

**Bateria offline por pacote:** `cargo check --workspace --all-targets --features diagnostics`; `cargo test -p victory-gpu --lib -- --test-threads=1` (novo: teste de `finals` com ranges sobrepostos/geração/`written`/`end`, e teste de `guard_batch` com e sem `PORT_GUARD`, no molde de `guard_batch_tests` do bogdy); `cargo clippy --workspace --all-targets`; `cargo xtask policy`; `cargo build --release -p victory --features ab`.

**Run 1 — release `ab`: 0B.0 + 0B.1 (a, b, c).** Cidade (casa), usuário andando o tempo todo, `VICTORY_AB=10,VICTORY_GUARD_BATCH,VICTORY_GUARD_SPIN,VICTORY_PORT_GUARD` (3 fatores, 8 combinações, ciclo de 80 s).
* **Métrica principal:** `copies` (parede, ms/frame; linha de 5 s). **Secundárias:** ms/frame; placa seca com a thread de envio trabalhando; espera do `GUARDS` (contador do 0B.0); `process memory` (hard faults, só confirmar que a RAM não voltou).
* **Análise:** só janelas em cena (> 1000 draws e < 12 fps); linhas de 5 s inteiras dentro de uma fase; regressão por fase com `draws` como covariável e os 3 fatores (como §6.3 do DESIGN-FASE3); efeitos principais; interação só se um efeito principal for significativo.
* **n mínimo:** `copies` tem min/máx 15,6–23,6 em 11 janelas (σ estimado 1,3–2,7 ms, **recalculado com o contador 5 do 0B.0 após o run**). Para ver 3 ms são necessários ~13 pontos por nível com σ = 2,7; cada ciclo dá ~6 linhas por nível ⇒ **mínimo 6 ciclos em cena (8 min de cena) ⇒ ~36 por nível** (margem ~3×). Menos de 6 ciclos = **inconclusivo, não aprovado**.

| Chave | Aprova se (efeito principal, regressão por fase) | Reprova se |
|---|---|---|
| `GUARD_BATCH` | `copies` **cai ≥ 2 ms** e ms/frame **não sobe ≥ 2**; sinal igual em ≥ 75% dos ciclos; contador de espera do `GUARDS` cai ≥ 30% | ms/frame sobe ≥ 3 ms; contador "bloco escrito depois do lote" ≠ 0 sem ser refeito no asking seguinte; ERR-034 |
| `GUARD_SPIN` (50 µs × 0) | `copies` cai ≥ 2 ms **e** ms/frame não sobe ≥ 2 | ms/frame sobe ≥ 2 ms (custo SMT) |
| `PORT_GUARD` | `copies` cai ≥ 3 ms (§7.7.9 item 1) sem ms/frame subir | ms/frame sobe ≥ 3 ms; ERR-034 |

* **Leitura obrigatória do 0B.0 (decide os próximos pacotes, sem ser critério de chave):** se **classe pool/seção** responde por **≥ 40%** do `watch::writes` + guards + espera do `GUARDS` ⇒ 0B.2 entra. Se for o heap WC ≥ 30% ⇒ 0B.3 entra. Se `preludes` ≥ 2 ms/frame na thread de envio ⇒ 0B.4 entra. Se fills de CBV ≥ 5 ms/frame ⇒ 0B.5 entra. **Abaixo desses limiares o pacote correspondente fecha sem código de hook.**
* **Run 1b (sem código, mesmo build, depois):** 0B.1d, uma parte com `COPY_BESIDE=1 STORE_BESIDE=1` ligadas e outra com `WRITE_SITES`, **não alternáveis por fase** (a variável é lida uma vez), então só decide se o efeito passar de ≥ 4 ms de `copies` **ou** ms/frame **e** a cena for pareada por draws; senão fica "não decidido", não "refutado".

**Run 2 — `diag`, check de corretude do 0B.2** (só com hooks): 0 diferenças em ≥ 6 min de cena; contador de eventos `place`/`release`/`release_map` > 0 desde o 1º boot (confirma que o hook dispara no nosso HLE); `0 ERROR`. **Sem isso não há A/B de release.**

**Run 3 — release `ab`: 0B.2 (+ 0B.4 se couber).** `VICTORY_AB=10,VICTORY_FINALS` (e `VICTORY_PRELUDE_AWAY` alternando em 20 s como no bogdy). 

| Chave | Aprova se | Reprova se |
|---|---|---|
| `FINALS` (0B.2) | `copies` cai ≥ 3 ms e ms/frame não sobe; **0 diferenças** no check do run 2 já passou; sinal igual em ≥ 75% dos ciclos | qualquer diferença no check; ms/frame sobe ≥ 3; ERR-034; WARN `a texture picked by index changed after its upload` com frequência acima da base **dentro dos níveis da chave** (hoje o WARN se concentra em fases de evento, §6.2/§6.3 do DESIGN-FASE3: comparar por nível, não por total) |
| `PRELUDE_AWAY` (0B.4) | thread de envio (`preparing`) cai ≥ 1,5 ms, ms/frame não sobe | qualquer device removed/`ERROR`; ms/frame sobe ≥ 2 |

**Fora do A/B:** nenhuma chave sobe de padrão por um run só; se aprovada, confirmo numa 2ª rodada com a combinação vencedora fixa contra a base (mesmo critério).

---

## 8. Riscos e lacunas assumidos (não escondidos)

1. **Fração por classe desconhecida.** É a razão de o 0B.0 vir antes. O teto de 5–8 ms do 0B.2 é de **todo** o write watch, não da classe `Streamed`.
2. **O número do bogdy para `GUARD_BATCH` é "sem FPS"** e vem de RTX 4070 + 5600X; a única chave com FPS no bogdy é o **conjunto** `split-all` (5 chaves). Nenhuma das 4 do M4 tem número **isolado** de fps; os tetos deste doc são os **nossos** (§7.7), não os deles.
3. **O hook de `place` pode não disparar** (ou disparar sem sentido) no nosso HLE. Verificável no 1º boot do 0B.2.
4. **Escritas nossas por outra view** (DStorage/`write_physical`) são o ponto onde um final fica velho. Coberto pelo `finals::written` antes de escrever e pelo check de corretude, mas **a lista de caminhos de escrita foi levantada por leitura, não por teste**.
5. **Licenças:** `larp` e o nosso repo são GPL-3.0; o bogdy copia de outros forks (`TrustNo1/Darner`, foxhound, VIctory-NVIDIA) e registra a proveniência no `PROVENANCE.md` dele. Ao portar, **registrar a origem de cada trecho** (commit do larp/bogdy) no mesmo padrão do `wc.rs`, que já cita sua origem.
6. **RGP continua sem análise** (§7.6): nada aqui depende dele, mas o veredito do 3.1 (barreiras) segue pendente dele.
7. **A cidade da WPR é leve (~104–109 ms)**; o run A/B deve ser feito **numa cena de ~7 mil draws** se o usuário quiser comparar com a base de ~220 ms; senão os efeitos são lidos contra a cena leve, e dito assim.

---

## 9. Estado da implementação (2026-12-05) — branch local `fase3-0b-hooks` em `D:\victory-belobug`, sem push, sem PR, sem run

Partiu de `rdna1` @ `dfa59ef` (árvore limpa: o print não commitado em `vram/mod.rs` que o coordenador mencionou **não existia** no working tree; a linha `process memory` já está no `a1ce1f4`). Três commits, um por pacote. Tudo desligado por padrão; com tudo desligado o caminho é o de antes (contadores à parte, que só medem).

| Commit | Pacote | O que entrou |
|---|---|---|
| `42bfbba` | 0B.0 + 0B.1 | `watch/classes.rs` (instrumentos), `watch/batch.rs` (`GUARD_BATCH`), `GUARD_SPIN` em `guards()`, `PORT_GUARD` alternável por `VICTORY_AB` em `release ab`, `meters.rs` (preludes e σ de `copies`) |
| `d21de5f` | infra | `victory-loader/src/detour.rs` (porte do larp, só `detour`), `hooks.rs` (tabela local `VICTORY_HOOKS_FILE`, gate por hash, tudo-ou-nada), `apps/victory/src/title_hooks.rs` |
| `c5aee06` | 0B.2 | `victory-gpu/src/finals.rs` + `finals/check.rs` (check só em `diag`), os 3 hooks Streamed, `Shadow` (`held`, `update_final`, ramo em `nothing_new`), `finals::written/copied_back/remapped` nos pontos de escrita da camada |

### 9.1 Chaves novas (todas desligadas)

* `VICTORY_GUARD_BATCH=1` (ou `VICTORY_AB=<s>,VICTORY_GUARD_BATCH`).
* `VICTORY_GUARD_SPIN=<µs>`, teto 1000 (ou na AB: ligado = `VICTORY_GUARD_SPIN` se definida, senão 50 µs).
* `VICTORY_PORT_GUARD` agora entra na AB do `release ab` (o bit é achado uma vez; antes só em `diagnostics`).
* `VICTORY_HOOKS_FILE=<arquivo>` e `VICTORY_FINALS=1` (ou `VICTORY_AB=<s>,VICTORY_FINALS`). Sem o arquivo nenhum detour entra; com o arquivo e sem `VICTORY_FINALS` os hooks só contam eventos.
* `VICTORY_FINALS_CHECK=1` (só `diag`).

### 9.2 Linhas de log novas (a cada 5 s, com a linha de frame)

`title memory by kind, per frame (0B.0)`, `guards in a batch`, `preludes of lists on the submitting thread`, `copies of the frame line (0B.0)` (média e σ nas últimas 48 linhas com mais de 1000 draws), `title final ranges`, `final ranges checked` (diag).

### 9.3 Decisões de implementação que mudam o texto acima

1. **Classe de memória** é decidida onde o intervalo é visto (estado do `Shadow` + `wc::holds`), não onde a memória foi alocada (`xmem.rs` não foi tocado). Classes: `pool (guards)`, `private watched`, `write-combined`, `in place`, `whole copies`. A espera do `GUARDS` e os faults só existem na classe pool. É aproximação por intervalo, dita no cabeçalho de `classes.rs`.
2. **Posse do `GUARDS`** sai por **linha do chamador** (`#[track_caller]`: `watch.rs:LINE`), não por rótulo: o mapa linha→função é o do código. Conta chamadas ao kernel feitas sob o lock exclusivo (`VirtualProtect`, `VirtualQuery`, `NtQueryVirtualMemory`; não conta o `GetWriteWatch`, que roda sem o lock).
3. **`GUARD_BATCH`** guarda só os ranges **exatos** que os refreshes pedem (não o span entre eles: o `ask_once` junta por cópia e guardar o span faria o título falhar em blocos que ninguém lê), só ranges cujo primeiro bloco já é view conhecida (`PROTECTED`/`VIEWS`; sem `PORT_GUARD` o `VIEWS` nunca é marcado, então com o lote ligado e sem `PORT_GUARD` só entram ranges com algum bloco ainda guardado), só uma passada na thread que pergunta, ranges que se sobrepõem viram um. Escritas do título depois do lote são vistas no asking seguinte, como nos askings do kernel (o fault não anota no journal; o próximo `guard` acha o bloco sujo). O contador "blocos abertos de novo no fim da submissão" mede isso e **não é** o critério de reprovação "bloco escrito depois do lote ≠ 0 sem ser refeito" do §7 (esse critério não é medível sem hook no `open`; o teste unitário cobre que o bloco é refeito no asking seguinte).
4. **Ranges finais.** Registro mantido sempre que os 3 hooks e os 3 globais estão instalados (a chave só decide se as cópias usam); `place` é **detour** que chama o original (o larp o substitui por inteiro; aqui o comportamento do título fica idêntico). `remapped/unmapping/freed` **terminam** o range (o larp só conta): conservador, e o contador `ended … by a mapping change` mostra se mata o ganho. Escritas da camada terminam o range em `writing`, `kernel_writing`, `title_memory_written` (DStorage e `write_physical`), `landing`, `landed_beside` (com os outros endereços das mesmas páginas), `wrote`, `put_beside`, `opened_for_writing`.
5. **Não construídos** (condicionais ao run 1, como no §3): 0B.3 `WcHeap`, 0B.4 `PRELUDE_AWAY`, 0B.5 `fillclose`, e os 3 hooks `vertex_copy_fills` do larp (não estão no desenho). O contador 4 do 0B.0 (fills de CBV no envio) não foi feito: `table_constants` não existe nesta base e com `PORT_CBV=1` a linha `renderer port 5` já traz `copied as before` por frame; falta tempo, não contagem.

### 9.4 Conferência dos RVAs do §5 no exe local (blake3 `b99f876b…` confirmado por `victory inspect`)

* `place` `0x50F75C0`: **não** é início de entrada do `.pdata` (o `.pdata` tem a função anterior em `0x50F7570..0x50F75B7`): é função **folha**, sem unwind. Primeiros 7 bytes `48 8B 05 F9 64 D2 04` = `mov rax,[rip+0x4D264F9]` (RIP-relativo no offset 3), instrução inteira, nenhum alvo de salto dentro dela; o alvo `0x9E1DAC0` = `window_a` **confere**; o `cmp rax,[rip+…]` seguinte aponta para `0x9E1DAD0` = `window_b` **confere**. Os dois `je` curtos do corpo caem em `+0x10` e `+0x11`, fora dos 7 bytes deslocados.
* `release` `0x4F8EB60`: início de entrada do `.pdata` (tamanho `0x3A`, prólogo 7). Bytes `48 81 EC 98 00 00 00` (`sub rsp,0x98`). O corpo usa rcx/rdx/r8b como `(address, size, is_physical)` (`mov [rax+0x18],rcx`, `mov [rax+0x20],rdx`, `xor r9b,1` sobre r8b): **confere** com a assinatura do hook.
* `release_map` `0x4F8EA40`: início de entrada do `.pdata` (tamanho `0x116`, prólogo 11). Bytes `41 57 41 56 56 57 53` (cinco pushes, 7 bytes); a instrução seguinte `sub rsp,0x20` começa no offset 7. O corpo lê `byte [map]`, `byte [map+1]` e `word [map+2]`: **confere** com a leitura do mapa no hook.
* Os três: bytes de entrada **iguais** aos da tabela do larp. A tabela local fica em `D:\victory-data\hooks-b99f876b.txt` (fora do repo; gerada dos bytes do próprio exe).
* **Não conferidos** (não entram): os RVAs do §5 de `WcHeap` e de `Pieces`.
* Sem desmontador na máquina (nenhum `objdump`/`dumpbin`/capstone, e instalar um é download): a conferência é por leitura de `.pdata`, dos bytes e decodificação manual dos prólogos e dos operandos RIP-relativos. **Ainda não rodei o hook no jogo**: o detour só se prova no run 2.
* Observação de política: `apps/victory/src/fsr_4k.rs` já traz o blake3 do exe (`RETAIL_BUILD`, anterior a este trabalho); o que entrou agora não traz hash nem offset do jogo.

### 9.5 Bateria offline (por pacote, e a final em `c5aee06`)

`cargo check --workspace --all-targets --features diagnostics`, `cargo clippy --workspace --all-targets` (também com `diagnostics`), `cargo test -p victory-gpu --lib -- --test-threads=1` (557 ok), `victory-loader` (66 ok), `victory-hle` (163 ok), `cargo xtask policy` (322 arquivos ok), `cargo build --release -p victory --features ab`. Testes novos: lote de guards (com e sem `PORT_GUARD`, e desligado), tempo e dono do `GUARDS`, spin, `finals` (geração, uma cópia por geração, `written`, `remapped`, janelas A→B, escritas da camada), detour (função detourada, bytes de outra build recusados), tabela (parse, gate por hash, tudo-ou-nada).

---

## 10. Revisão arquitetural (2026-12-05, só leitura de código; nada foi compilado, testado nem rodado)

> **Escopo e método.** Revisor separado da thread de implementação. Li os diffs de `dfa59ef..fase3-0b-hooks` (`42bfbba`, `d21de5f`, `c5aee06`) com `git show/diff`, mais a tabela local `D:\victory-data\hooks-b99f876b.txt`. **Não** rodei build, testes, clippy nem `xtask policy` (as contagens do §9.5 são do autor, não conferidas por mim), **não** abri o exe (a conferência dos bytes/RVAs do §9.4 é do autor; só conferi que a tabela local bate com o que o §9.4 descreve). Esta seção só acrescenta; nada acima foi alterado.
> **Veredito:** **sem achado bloqueante.** **Run 1 (release `ab`, sem `VICTORY_HOOKS_FILE`): apto**, com 1 correção recomendada antes (A1, não invalida o run). **Run 2 (`diag` + hooks): apto depois de A2 e A3** (pequenas). Run 3 depende do resultado do run 2.

### 10.1 Conferência ponto a ponto contra o contrato

| Ponto do contrato | Resultado |
|---|---|
| **Hierarquia de locks (§6.1/§6.2)** | Confere. `FINALS` (`RwLock`, `finals.rs:149`) é folha: os guards são temporários descartados no fim da instrução (`finals.rs:164-176, 231-239, 422`), nada é chamado com ele preso, exceto `check::ended` sob o write lock (`finals.rs:224`, só `diag`, só toma `STATES`, que nunca é segurado ao pegar `FINALS`). `Held` (`Mutex` por `Shadow`) nunca segura `FINALS` nem `copied`: `all_held` solta `FINALS` antes de `held.lock()` (`finals.rs:422-426`), `refresh` chama `copy` sem `Held` (`finals.rs:495-501`), `nothing_new` chama `all_held` antes de `copied.lock()` (`shadow.rs:4290-4295`). Hooks (`title_hooks.rs:79-122`) só pegam `FINALS` e atômicos; sem D3D12, sem `retire`, sem `Host::submitted`, sem `info` no caminho quente. `batch::MADE` é folha própria. `guard_views` roda sob `Asking::hold_all` e chama `guard()`, que **não** chama `Asking::hold` (só `writes` o faz, `watch.rs:1322`): sem auto-espera. |
| **`kept`/`Evict` e §6.4** | Nenhuma linha toca `kept`, `Evict` ou textura. |
| **Estados D3D12 (§6.5)** | Nenhuma barreira nova. |
| **"Com tudo desligado o comportamento é idêntico"** | **Sim para o que decide o comportamento; não para o custo.** (i) O refactor de `ask_ahead_held` (`watch.rs:769-790`) é equivalente: `refused_as_view` é por bloco (`watch.rs:881-891`, `start/BLOCK` e `end.div_ceil(BLOCK)`), então passar `first*PAGE, last*PAGE` dá o mesmo resultado que os bytes crus; com `batch` desligado `views` fica vazio e `pieces.len() < 2` decide como antes. (ii) `Shadow::asked_ahead` só muda com `batch::on()` (`shadow.rs:3354`). (iii) `update_free` agora chama `update_final`, que devolve `None` sem `finals::on()` (`shadow.rs:4341`) e cai no `update_free_of`, que é o corpo antigo. (iv) `to - from` em `update_free` não estoura: os 3 chamadores garantem `from < to` (`shadow.rs:4254-4263`). (v) `port_guard()` sem `VICTORY_AB` nomeando a chave segue o caminho antigo. **Mas os instrumentos do 0B.0 estão sempre ligados e dentro de caminhos quentes: ver A1.** |
| **Segurança do detour** | Ver §10.2. |
| **Nenhum hash, offset ou dado do jogo no repo** | `git diff` do branch: nenhum literal hexadecimal longo, hash ou RVA (varri `0x[0-9a-f]{7,}` e hex de 32+); o único hash do jogo no repo continua sendo o pré-existente `RETAIL_BUILD` de `fsr_4k.rs:5`. Os bytes do test de `hooks.rs` são sintéticos. Ressalva de política em M6. |
| **Teto de 640 KiB (655 360 B)** | Tamanhos no working tree: `host.rs` 550 286 (84%), `shadow.rs` 284 483, `watch.rs` 261 310, `finals.rs` 27 279, o resto < 16 KB. (O §2 deste doc diz 561 429 B para `host.rs` em `dfa59ef`; o blob em `dfa59ef` tem **549 303 B**. Sem consequência.) |
| **Conflito com `fase3-1-cpu`** | Ver §10.4. |

### 10.2 Segurança do detour (`victory-loader/src/detour.rs`, `hooks.rs`, `apps/victory/src/title_hooks.rs`)

* **Falha se o RVA divergir:** sim, antes de escrever qualquer coisa. `hooks::check` compara os bytes (`hooks.rs:217-227`); `apply` só instala se **nenhum** hook pedido foi recusado (`hooks.rs:199-202`); `detour` repete a comparação (`detour.rs:103-105`). A tabela só vale com o `build` batendo por prefixo ≥ 16 hex (`hooks.rs:70, 180`); sem a linha `build` nada entra. Sem `VICTORY_HOOKS_FILE` nenhum código de hook roda (`apply_asked` devolve `None`, `hooks_installed` nunca é chamado).
* **Trampolim:** `jmp [rip+0]` absoluto, sem tocar registrador, flags nem pilha; o hook é entrado por `jmp` (endereço de retorno é o do chamador do título) e chama o original por `call` na cópia deslocada, que termina em `jmp` para `target+len`. A cópia ajusta o disp32 RIP-relativo (`detour.rs:124-131`) e **falha com `Reach` antes de escrever** se não alcançar. A página do trampolim é nova (`tls::near` aloca 4 KiB `PAGE_READWRITE` por chamada) e vira `RX` depois de preenchida; não reutiliza página de outro uso. Só serve a instrução cujo disp32 é o **último** campo (`mov rax,[rip+d]`, como o `place`); uma instrução com imediato depois do disp calcularia o alvo errado (o fim da instrução ≠ `at+4`). Não afeta os 3 hooks atuais; fica como restrição conhecida de `detour()` (comentar no cabeçalho antes de reutilizar).
* **Threads:** a escrita sobre a entrada não é atômica; o contrato é "antes de o título rodar" e o ponto de instalação (`run.rs` ~191, junto de `write_sites::apply_asked`, dentro de `if execute`) respeita isso. Nenhuma thread do título existe ainda; as threads do host não executam código do título. `FlushInstructionCache` é chamado nas duas escritas. Os dois bytes restantes do `place` viram `0xCC`; um desvio para o meio deles não existe segundo o §9.4 (leitura do autor).
* **Pilha/unwind:** o `place` é folha sem `.pdata`; `release` e `release_map` têm `.pdata` e o prólogo deslocado é o do `.pdata`, então do `target+len` em diante o unwind do título é o dele. Uma amostragem de pilha (WPR) parada exatamente nas poucas instruções da cópia lê o trecho como folha: inofensivo.
* **Falha no meio:** "tudo ou nada" vale para a **checagem** de bytes, não para uma falha de `VirtualProtect` no meio da instalação (M1).

### 10.3 Achados

**Bloqueante:** nenhum.

**Corrigir antes do run**

| # | Onde | Achado | Correção sugerida |
|---|---|---|---|
| **A1** (antes do run 1; recomendado, **não invalida** o run) | `watch/classes.rs:203-211` (`Drop` de `Owned`), `:157-166` (`site`), `:52-54` (`add`); `shadow.rs:4269-4300, 4319-4335`; `wc.rs:144`; `watch.rs:2542-2556` | Os instrumentos do 0B.0 são **sempre ligados** e ficam no caminho que o doc quer medir. (1) O corpo de `Drop for Owned` roda **antes** de o campo `guard` ser solto, então 1 `Instant::elapsed`, 3 `fetch_add` e 1 `fetch_max` em atômicos compartilhados (`Site`, 56 B, várias por linha de cache) entram **dentro** da posse exclusiva do `GUARDS`. (2) `site()` faz `compare_exchange` (escrita, mesmo ao falhar) em cada entrada até achar a linha: vários RMW por `guards()`. (3) cada refresh faz ~8 `fetch_add` em `COUNT[classe][campo]` (5×16 contadores em 10 linhas de cache) e 2–3 `Shadow::kind()`, que chamam `wc::holds` = **`RwLock::read` global** (`wc.rs:144`; contador de leitores é um RMW compartilhado). (4) `kernel_written` ganhou `Instant::now()` sempre (`watch.rs:~701`). **Estimativa, não medida:** sub-ms a poucos ms de tempo de thread por frame, igual em todas as fases (não enviesa o contraste do A/B), mas (a) alonga a posse do `GUARDS`, que é o que o 0B.0 mede e o §7.7.4 acusa; (b) contradiz "só medem" do §9 e do cabeçalho de `classes.rs`; (c) desloca a linha de base contra `dfa59ef`/WPR (`copies` 18 ms); (d) o `cpu31.rs` do outro branch evitou exatamente isso (contador em TLS, lotes de 256). | Ler `owner.line.load` antes do CAS; contar em TLS e somar em lote (ou no `line()`); mover as estatísticas do `Owned` para depois de soltar o guard (campo `guard: ManuallyDrop` solto à mão no início de `drop`); contar a classe sem `wc::holds` quando `watched` já a diz (guardar a classe no `Shadow`) ou amostrar 1 em 8. **Se não corrigir:** ler as linhas do 0B.0 (posse do `GUARDS`, ms por classe) como **limite superior** e dizer isso na análise. |
| **A2** (antes do run 2) | `title_hooks.rs:62-73` | `physical_chunks` lê o mapa do título com contagens de 1 byte (até 255+255 chunks de 24 B = 12 KiB) **sem leitura protegida**, dentro da thread do título. Se o layout (que vem do larp e só foi conferido em parte, §9.4) divergir, é `0xC0000005` dentro do hook, indistinguível de ERR-033. | Ler com `victory_gpu::host::read_into`-equivalente (o `check.rs:44` já usa `crate::host::read_into`), ou limitar `virtuals+physicals` a um teto plausível e contar/logar o excesso uma vez. |
| **A3** (bloco do run 2) | `finals.rs:498-507`, `finals/check.rs` | O check só é chamado de dentro de `finals::refresh`, que só roda com `finals::on()`. **`VICTORY_FINALS_CHECK=1` sem `VICTORY_FINALS=1` não checa nada** e a linha `final ranges checked` sai com 0 checksums, o que parece "0 diferenças". O §7 (Run 2) e o §9.1 não dizem isso. | Run 2 = `VICTORY_HOOKS_FILE` + `VICTORY_FINALS=1` + `VICTORY_FINALS_CHECK=1`; o critério passa só com `checksums > 0` **e** `changed = 0` por ≥ 6 min. Ver também o ponto de linha de base do check (A3 nota). |

*Nota do A3:* a referência do checksum é tirada na **1ª cópia**, não no `place` (`check.rs:57-82`). Uma escrita do título entre o `place` e a 1ª cópia não aparece como diferença; é inofensivo (a cópia pega os bytes atuais), mas o check não prova "nada foi escrito desde o `place`", só "nada mudou desde a 1ª cópia".

**Menor**

| # | Onde | Achado |
|---|---|---|
| M1 | `hooks.rs:203-212`, `detour.rs:148-152` | Se um `detour` falhar no meio (ex.: `VirtualProtect`), os anteriores já estão escritos. `title_hooks::install` então não liga os finais (`:142-150`) e os hooks só repassam: seguro, mas não é "tudo ou nada". Em `Err` de `detour` o `original` fica gravado mesmo sem patch: inofensivo. |
| M2 | `finals.rs:294-297` | `remapped(at, 0)` termina **todo** range acima de `at` (`usize::MAX`). Um `VirtualFree(MEM_RELEASE, size 0)` qualquer mata os finais mais altos. Seguro, mas pode zerar o ganho; o contador `ended … by a mapping change` (§9.3.4) diz se isso acontece. **Ler esse contador antes de concluir que o hook não ajuda.** |
| M3 | `finals.rs:474` | `Held::retain` só apaga entradas cujo `start` cai dentro da janela perguntada; entradas de ranges já terminados fora das janelas crescem devagar (um `BTreeMap` por `Shadow`). Sem efeito em 10 min; varrer em `line()` se o run for longo. |
| M4 | `watch/batch.rs:87-89` | `is_known_view` usa `PROTECTED.any(first,last) ∥ VIEWS.any(...)` (qualquer bloco do range), enquanto o §9.3(3) diz "primeiro bloco". Range misto vai para `guard`, que devolve `None` e entra em "ranges that were no view": correto, só custo. Corrigir o texto, não o código. |
| M5 | `watch/classes.rs:217-228` | Com `VICTORY_AB` nomeando `GUARD_SPIN`, `asked` não passa pelo `.min(1000)` (só o caminho sem AB aplica). `VICTORY_GUARD_SPIN=100000` + AB gira 100 ms. |
| M6 | `title_hooks.rs:7-23, 54-58` | Os comentários citam nomes internos das funções do título e o layout do mapa (contagens em +0/+1, chunk de 24 B `{origem, destino, tamanho}` a partir de +16). Não são hash nem offset e o `xtask policy` do autor passou, mas o `docs/asset-policy.md` permite "offsets sob nomes que escolhemos" e proíbe "código desmontado ou derivado dele"; o layout é conhecimento derivado. Decisão do dono: deixar os comentários genéricos (os nomes `place`/`release`/`release_map` já são nossos). |
| M7 | `watch.rs:1532-1544` | `PORT_GUARD` na AB do `release ab` estava marcado "1 linha, **precisa de aprovação**" (§2, 0B.1c). O §9 registra como feito. Confirmar que a aprovação existe antes do run 1. |
| M8 | `title_hooks.rs:44-52` | As janelas do pager são lidas dos globais do título a cada hook. Uma leitura rasgada durante a inicialização do pager poderia criar um final em endereço errado; o check do run 2 cobre. |

**Nota para o run 1:** o bloco é `VICTORY_AB=10,VICTORY_GUARD_BATCH,VICTORY_GUARD_SPIN,VICTORY_PORT_GUARD`, **sem** `VICTORY_PORT_GUARD` solto no ambiente (a AB tem precedência, mas variável solta confunde a leitura) e **sem** `VICTORY_HOOKS_FILE`.

### 10.4 Merge futuro com `fase3-1-cpu`

`git merge-tree` (somente leitura, base `dfa59ef`): **0 marcadores de conflito**; só `host.rs` e `lib.rs` mudam nos dois e ambos mesclam sozinhos (hunks distintos: aqui `late_line` ~4013, `ask_once` ~6091-6160, `Meter` ~10044, `lib.rs` ~126; lá testes ~1185, campo/construtor de `HostList` ~1454/4572, `epoch` ~7031/8340, `lib.rs` ~40). Tamanho esperado de `host.rs` pós-merge ≈ 551,7 KB (< 640 KiB). Nenhum conflito semântico visto: as chaves de cada lado são independentes e cada módulo acha o próprio bit em `VICTORY_AB` por nome. **Recomendação:** não fundir antes de os dois A/B responderem; o 0B.0 acrescenta custo constante a todas as fases e contaminaria a leitura de ms/frame do 3.1-CPU (A1 diminui isso).


---

## 11. Resultados dos primeiros runs e novo protocolo (acrescentado em 2026-12-05, noite; nada acima foi alterado)

> Build dos runs: `c1ce7aa` (correções A1–A3 já aplicadas), release `ab`, bloco de env completo (1280×720, `cache-belobug`, workers 3, wait 1500, `VICTORY_AMBIENT=1`, `PORT_CBV`/`PORT_CONSTANTS`/`WC_NO_BACK`). **Sem `VICTORY_HOOKS_FILE`: nenhum hook foi instalado; o 0B.2 ainda não rodou.** Os critérios do §7 foram aplicados como escritos; onde o run não alcançou o n mínimo, o resultado é "inconclusivo", não "aprovado".

### 11.1 Run 1 (0B.0 + 0B.1; `VICTORY_AB=10,GUARD_BATCH,GUARD_SPIN,PORT_GUARD`)

21:14–21:25, cena de 21:17:03 em diante (~6,4 ciclos). 0 `ERROR`, 0 device removed.

* **Parede: as 3 chaves são INCONCLUSIVAS.** Cena pesada (~7,7 mil draws, mediana 264 ms = 3,8 fps; ms/frame ≈ 25·kdraws + 207). O σ de `copies` foi **144 ms** (o §7 supunha 1,3–2,7) e o resíduo de ms/frame ficou em ~80 ms: **o A/B de parede não enxerga efeito < ~60 ms nesta cena**. Efeito sobre ms/frame ajustado por draws: `GUARD_BATCH` −7 ± 22, `GUARD_SPIN` +8 ± 23, `PORT_GUARD` +17 ± 23. Nenhum aprova, nenhum reprova.
* **Mecanismo (contador do 0B.0, ms de thread por frame, células com n = 6–7):** espera do `GUARDS` **62** (tudo desligado) → `GUARD_BATCH` **40** (−35%), `GUARD_SPIN` **23** (−62%), `PORT_GUARD` **4,4** (−93%). Mas `GUARD_SPIN` faz o refresh do pool gastar **~+80 ms de thread** por frame (custo SMT esperado no §7): tirou espera, pôs giro. `PORT_GUARD` é a que tira a espera de verdade.
* **Posse do `GUARDS`:** só ~10 ms/frame no total, maior posse ~8 ms. **A hipótese do comboio (`cover` chamando o kernel, 0,8 s, com o lock exclusivo preso) está REFUTADA nesta cena.** A espera vem de muitas posses curtas, não de uma longa.
* **Classe de memória do refresh (leitura obrigatória do §7):** pool/seção (guards) = **94,7%** (150 de 158 ms/frame de thread); heap WC 3,5%; privado 0,4%; in place 0. ⇒ **0B.2 entra** (limiar 40%); **0B.3 `WcHeap` FECHA** (3,5% ≪ 30%, sem código de hook).
* **Preludes:** 70,8 listas/frame, **15,9 ms/frame na thread de envio** (227 µs cada; bogdy ~16 µs). ⇒ **0B.4 `PRELUDE_AWAY` entra** (limiar 2 ms).
* O 0B.5 (`fillclose`) não tem leitura registrada aqui: segue condicional como no §3.

### 11.2 Veículos pretos no run 1: causa isolada por eliminação (mecanismo ainda não achado)

O run 1 mostrou **todos os veículos pretos o run inteiro**, mais vegetação piscando e retângulos brancos. Por log não dava para atribuir. Runs de eliminação, todos válidos em configuração e com 0 `ERROR`:

| Run | O que tinha | Veículos |
|---|---|---|
| Run 1 (c1ce7aa) | `VICTORY_AB` alternando as 3 chaves de guards + instrumentos + bloco completo | **pretos** |
| 3.1 run 3 (`ebcf988`, 21:56) | bloco completo, `VICTORY_AB` alternando `READABLE_MEMO`/`TABLES_ATOMIC`, sem branch hooks | normais |
| Controle (c1ce7aa, 22:32) | bloco completo, **sem `VICTORY_AB`**, só instrumentos/diff sempre ativo | normais (226 ms a 8,7 mil draws, `copies` 19) |
| Keys-on (c1ce7aa, 22:39) | 3 chaves **fixas** (`GUARD_BATCH`, `GUARD_SPIN=50`, `PORT_GUARD`), sem `VICTORY_AB`, 3,4 min de cena | normais (espera do `GUARDS` 58 → 3,6 ms/frame; 264 ms a 8,9 mil draws, `copies` 46) |

**Conclusão (por eliminação, não por mecanismo):** instrumentos, bloco de env e chaves **fixas** são limpos; o preto do run 1 vem da **alternância no meio do run** de `GUARD_BATCH` e/ou `PORT_GUARD`. A releitura do código de `GUARD_BATCH` (publish reconfere clean/held, `Ahead::set` ordena, teste de escrita pós-lote) não achou o mecanismo. **Limites:** o keys-on é 1 run curto (sem inferência estatística; não prova que "fixa" seja sempre limpo); não foi separado qual das duas chaves causa. A vegetação piscando é o ERR-034 já conhecido (VRAM Critical, texturas recusadas por falta de sala), presente também nos runs do 3.1, e não é chave nossa.

### 11.3 Novo protocolo (vale para os próximos runs de hooks; substitui o "alternar por fase" do §7 para estas chaves)

1. **Chaves de guards fixas por run:** `GUARD_BATCH`, `GUARD_SPIN` e `PORT_GUARD` **nunca alternadas** no meio do run. O mesmo vale, por precaução (mesma classe de risco: mudam estado compartilhado em voo; não há defeito observado nelas), para `FINALS` e `PRELUDE_AWAY`.
2. **A/B entre runs inteiros**, cada um com configuração fixa e bloco de env completo (conferir no log `linha:26`, 1280×720, `cache-belobug`, workers 3, wait 1500, ambient/port presentes: o run 2 do 3.1 foi inutilizado por isso).
3. **Decidir pelos contadores do 0B.0 e pela WPR de CPU** (espera do `GUARDS`, ms de thread de `Shadow::update`/refresh, `copies` na thread), **não por ms/frame de parede com o usuário andando**: o MDE da parede é ~50–60 ms nesta cena, maior que qualquer teto do §4. A/B de parede só em cena parada.
4. Ordem seguinte (alinhada a `DESIGN-FASE3-CPU-GPU.md §7.12-errata` e `§9`): (a) priorizar antes o recorte de `last_refreshes` + `lists_steps` + `sweep` (95% do `behind`) + `PORT_GUARD` fixo; (b) na frente de hooks/0B, run `diag` com `VICTORY_HOOKS_FILE` + `VICTORY_FINALS_CHECK=1` (check de corretude do 0B.2, §9.3/A2/A3); (c) 0B.2 e 0B.4 (`PRELUDE_AWAY`, atrás do núcleo do `behind`) em runs inteiros fixos × base, medidos por contador/WPR; (d) 0B.3 fechado, sem código.
5. **§8 item 6 ("RGP continua sem análise") ficou desatualizado:** o RGP da cidade foi lido; ver [DESIGN-FASE3-CPU-GPU.md §7.8](DESIGN-FASE3-CPU-GPU.md).
