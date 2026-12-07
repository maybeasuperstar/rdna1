# IMPL — Fase 3A complementar (3.1-CPU): `tables()`, `readable()`, `HostHeap::dynamic`, `HostHeap::keep`

> **Contrato:** [DESIGN-FASE3-CPU-GPU.md §4.1](DESIGN-FASE3-CPU-GPU.md) (e §7.7.6 para os tetos). **Este arquivo só registra o estado; o design não foi editado.**
> **Onde:** worktree `D:\victory-belobug-31`, branch local `fase3-1-cpu`, base `dfa59ef` (mesmo commit base do branch `fase3-0b-hooks`). **3 commits, sem push, sem PR.** O working tree `D:\victory-belobug` (outra thread, 3.0-b) **não foi tocado**.
> **Nada foi rodado no jogo.** Só build, testes e policy (abaixo). Nenhum número de FPS/CPU deste trabalho existe ainda: o A/B (§4) é do usuário.

## 1. Estado

| # | Commit | O que muda | Chave | Padrão |
|---|---|---|---|---|
| 1 | `af1bd89` | `HostHeap::dynamic(n)`: `Vec<bool>` percorrido slot a slot → bitmap `u64` com resumo (1 bit por palavra cheia) em `descriptor/runs.rs` | nenhuma (substituição pura, mesma resposta) | sempre |
| 2 | `70c126f` | `tables()`/`readable()` (ver §2) | `VICTORY_READABLE_MEMO`, `VICTORY_TABLES_ATOMIC` | **desligadas** (SmallVec e epoch por lista são puros: sempre) |
| 3 | `857fd58` | `HostHeap::keep` recebe `Option<&ID3D12Resource>`; shadow atômico por slot checado antes do lock | `VICTORY_KEEP_SHADOW` | **desligada** (a mudança de assinatura é pura: sempre) |

As 3 chaves aceitam `VICTORY_AB` (alternam por fase no mesmo run, release `--features ab`) ou a própria variável (`=1`). Nenhuma sobe de padrão por este trabalho.

**Verificação feita em cada item** (release `--features ab`, `D:\victory-belobug-31`): `cargo test -p victory-gpu --lib -- --test-threads=1` (554 passam, 37 ignorados; os testes de GPU rodam nesta máquina), `cargo check --workspace --all-targets --features diagnostics` (0 warnings), `cargo clippy --workspace --all-targets` (0 warnings), `cargo xtask policy` (317 arquivos ok; maior: `host.rs` 550 KB, `draw.rs` 271 KB, `descriptor/host.rs` 319 KB, todos < 640 KiB; código novo em `cpu31.rs`, `draw/memo.rs`, `descriptor/runs.rs`), `cargo build --release -p victory --features ab` (ok, 2m30–3m). **`victory-shader` não foi tocado, `TRANSLATOR_VERSION` segue 8** (sem `victory.exe shaders` antes do run).

## 2. O que foi feito e onde diverge do design (honestidade)

### Item 1 — `HostHeap::dynamic` (`descriptor/runs.rs`, `descriptor/host.rs`)
* `Runs` guarda os slots tomados como bits (`1 = tomado`), com um segundo nível (1 bit por palavra de 64 slots que está toda tomada). `find(cursor, n)` devolve **exatamente o slot que o scan antigo devolvia** (primeiro encaixe a partir do cursor até o fim; depois o primeiro que começa antes do cursor e pode passar dele; nunca cruza o fim). Teste diferencial contra o scan antigo (cópia no teste) sobre sequências aleatórias de take/release em 11 tamanhos de anel, mais os 2 testes de GPU que já existiam (`dynamic_slots_are_held_until_released`, `dynamic_search_can_find_a_run_across_the_cursor`).
* **Divergência do texto do design:** "`O(1)`" não é literal. A busca de primeiro encaixe é `O(palavras puladas)`: uma palavra de 64 slots por vez, um bit do resumo pula 4096 slots tomados; anel quase cheio ≈ 64 palavras de resumo no pior caso (era 262.144 slots). Num anel muito fragmentado (muitos vãos curtos) ainda é linear no número de vãos, como o antigo, só que ~64× mais barato por vão. Mantive o mesmo resultado em vez de free-list porque free-list muda **quais** slots saem (e, com isso, comportamento observável: ERR de slots reaproveitados cedo). Os atalhos `free` e `too_long` ficaram como estavam.
* `release()` e `slot_story` (diag) adaptados; a ordem de locks (`next` → slot de `kept`) é a mesma.

### Item 2 — `tables()` / `readable()`
* **`selected`: `SmallVec<[u32; 8]>`** (puro). Dependência nova: `smallvec = "1.16"` em `Cargo.toml` (workspace) e `crates/victory-gpu/Cargo.toml`; já estava no `Cargo.lock` como dependência de outros crates (só o `victory-gpu` foi acrescentado à lista dele). **Pedir OK se isso for um problema.**
* **`epoch` por `(list_id, local)` (puro):** `HostList::epoch()` continua `u64` (metade alta = número da lista, tirado 1 vez na criação; metade baixa = contador local de `changed_something`, `fetch_add` sem tráfego entre threads). Continua único entre listas e nunca 0. Teste novo (`epochs_are_counted_by_list`).
* **`VICTORY_READABLE_MEMO` (off):** `readable()` para uma view **Srv de textura** (`View::Shader` de textura, `View::Placed(false, …)` de textura) guarda numa tabela por thread (512 entradas) `(epoch da lista, hash da view, depth alvo testado)` → "o teste de profundidade que a leitura deixou". Um segundo `readable` da mesma view na mesma lista, **sem mudança na lista** (mesmo epoch), não repete `texture_at`/`host_copy`/`upload_from`/`twin_use`/`ensure_state` e reaplica o `TESTED_DEPTH`. É a mesma premissa do atalho que já existe (`FreshTable::ready` / `Listed::ready`), estendida a qualquer caminho. **Não cobre:** buffers, constantes, UAV, samplers (têm efeito a cada olhar: `shadow.refresh`, `gpu_writes`, `texture_written`). **Risco conhecido:** pula `want_level`/`texture_at` num repeat; se a cópia host da textura for solta por `let_go_idle` entre os dois olhares da mesma lista, o repeat não a re-pede (o primeiro já registrou o upload na lista; o atalho antigo tem a mesma exposição). **ERR-034 é o critério de reprovação.**
* **`VICTORY_TABLES_ATOMIC` (off):** três coisas, cada uma com contador:
  * `PLACED_TEXTURES` (`resource::texture_at`): **cache por thread** `(endereço, descrição como pedida)` → recurso. Sem "geração": as entradas **nunca saem** da tabela hoje (só há `insert`/`get`/`len`); se alguma passar a sair, o cache precisa de geração (comentado no código). O cache é preenchido só depois do caminho completo, então `PLACED_RAW`/`PLACED_TWINS` contam igual.
  * `HOST_WRITTEN`: em vez de um único `AtomicBool` global (inútil: o conjunto fica não vazio), **uma flag `written` por recurso** (`Hosted`); `texture::upload_from` e `host_written` olham a flag antes do `Mutex<HashSet>`. O conjunto continua sendo atualizado sempre (consistente se a chave for alternada no meio do run) e `host_wrote(usize)` (usado em ~8 lugares, alguns sem garantia de recurso vivo) **não mudou**.
  * `texlate::PARTLY`: **flag `partly` por recurso** como dica: `viewed(first == 0)` com flag falsa e `viewed(first != 0)` com flag verdadeira não pegam o `Mutex<HashMap>` (era 1 lock global por `want_level` de textura com mips). **Diferença só de estatística:** depois de um `whole()` (que não enxerga a flag) uma nova visão parcial não volta a ser rastreada até uma visão do nível 0.
* **Contadores em TLS (`cpu31.rs`):** só os **novos** (lotes de 256 por thread, descarregados no fim da thread). Os contadores globais que já passam pelo caminho de `tables()` são do `placar` (**desligado por padrão**, custo = 1 `OnceLock`) ou `diagnostics`; `SPANS_QUICK`/`TABLED_WRITES`/`*_TEXTURE_SLOTS` ficam em `note_buffer`/`slot_tabled` (escrita de slot, não `tables()`) e **não foram tocados**.
* **Linha nova no log (release, a cada 10 s, junto da `process memory`):** `phase 3.1 CPU since the last line, counts short of a batch left out (…)` com `readable_memo_hits/noted`, `placed_cache_hits/misses`, `keep_found_by_the_word`, `keep_same_found_under_the_lock`, `keep_of_another_resource`, `host_written_found_by_flag`, `partly_viewed_found_by_flag`. Com uma chave pedida, zeros = o caminho não rodou (mesmo contrato da linha `phase 3 switches`). **Os contadores de `keep` contam também com a chave desligada**: `keep_same_found_under_the_lock / (soma dos 3)` é a **fração de repetição** que o §7.7.6 pedia ("mesma resource de novo") e decide o ganho de `keep`.

### Item 3 — `HostHeap::keep` (`descriptor/host.rs`)
* Assinatura `keep(index, Option<&ID3D12Resource>)`: o `AddRef` (clone) só acontece num slot que **muda** (antes o chamador clonava sempre; ex.: `make_listed` fazia `made.kept.clone()` para cada entrada de cada tabela).
* `kept_word[index]: AtomicUsize` = endereço do recurso que o slot guarda (0 = nenhum), escrito **sob o lock do slot**, no mesmo ponto em que `kept` muda: em `keep` e em `release`. Com `VICTORY_KEEP_SHADOW=1`, `keep` compara a palavra com o pedido **antes** do lock e retorna se igual. Slot com 1 escritor por vez (contrato já existente); a palavra só diz "igual" para um slot que de fato guarda aquele recurso (o slot segura uma referência, então o endereço não é reaproveitado enquanto a palavra o nomeia).
* **Invariante de `kept`/`Evict` preservada:** a troca real de recurso continua dando `retire_resource(old)` fora do lock, e `release` continua devolvendo os antigos para `retire_resource` depois de soltar `next`. Nada pega lock acima; nenhum `Evict()` direto. Hierarquia de locks inalterada (`next` → slot de `kept`; a palavra é atômica, sem lock).
* Testes: `the_word_of_a_slot_names_what_it_keeps` (com e sem a palavra: mesmo, outro, nenhum, release, reuso) e o `release_clears_kept…` existente.
* Os forks (`rx580`, `bogdy`) **não foram consultados**; o contrato aqui é o do design.

## 3. Bloco de env para o run (PowerShell do usuário)

O exe fica num **caminho novo**: **criar regras de firewall Inbound + Outbound Block para `D:\victory-belobug-31\target\release\victory.exe` antes de rodar** (AGENTS §1.6). `TRANSLATOR_VERSION` segue 8: não precisa de `victory.exe shaders` antes. Cache e dados são os de sempre.

```powershell
Set-Location D:\victory-belobug-31
$env:VICTORY_DATA_DIR = "D:\victory-data\data"
$env:VICTORY_CACHE_DIR = "D:\victory-data\cache-belobug"
$env:VICTORY_PLANES = "1"
$env:VICTORY_DISPLAY_MODE = "1280x720"
$env:VICTORY_AMBIENT = "1"
$env:VICTORY_TEXTURE_POOL = "0"
$env:VICTORY_TEXTURE_BLOCKS = "1"
$env:VICTORY_STAGING_POOL = "1"
$env:VICTORY_MESH_FREE_MB = "64"
$env:VICTORY_PIPELINE_WAIT_MS = "1500"
$env:VICTORY_PIPELINE_WORKERS = "3"
$env:VICTORY_RELAY = "2"
$env:VICTORY_LATE_WAIT_LISTS = "48"
$env:VICTORY_CARD_STEPS = "1"
$env:VICTORY_WIDE_SPIN = "100"
$env:VICTORY_CARD_BUFFERS_MB = "640"
$env:VICTORY_CARD_BUFFERS_MIN_MB = "1"
$env:VICTORY_WC_NO_BACK = "1"
$env:VICTORY_WC_NO_BACK_MIN_KB = "1024"
$env:VICTORY_WC_NO_BACK_HOST = "1"
$env:VICTORY_PORT_CONSTANTS = "1"
$env:VICTORY_INDIRECT_BATCH = "2"
$env:VICTORY_PORT_CBV = "1"
# A/B: 3 chaves, 8 combinações, 15 s por fase, ciclo de 120 s (a 1ª combinação é tudo desligado).
$env:VICTORY_AB = "15,VICTORY_READABLE_MEMO,VICTORY_TABLES_ATOMIC,VICTORY_KEEP_SHADOW"
.\target\release\victory.exe run <game dir>\the retail executable --execute --console series-s *>&1 | Tee-Object D:\victory-data\run-belobug-f31-ab-release.log
```

*(Não há `Remove-Item env:VICTORY_*`. `VICTORY_AB` entra aqui de propósito; nas outras sessões o bloco oficial o apaga.)*

## 4. Protocolo de A/B (proposta; **critérios fechados antes do run, para o usuário confirmar**)

**Cena:** cidade (casa), usuário andando o tempo todo; só janelas em cena (`> 1000 draws/frame` e `< 12 fps`), descartando o 1º segundo de cada fase. **Cena leve da WPR (~4,6 mil draws, ~108 ms) ou a pesada da base (~7 mil, ~220 ms): registrar qual.**

**Por que é difícil:** o teto realista do §7.7.6(d) é **2–4 ms de ~108 ms (2–4%)** de parede para `keep`+`tables()` somados; o `dynamic()` não tem chave (ver abaixo). Com desvio por janela de 17–22 ms (§6.1), enxergar 3 ms pede ~500–800 janelas por nível. **Mínimo: 10 ciclos completos em cena** (20 min de cena; ~24 min de run contando o boot), ~560 janelas por nível. Menos de 10 ciclos = **inconclusivo, não aprovado**.

**Análise:** por ciclo, mediana de cada nível do fator; diferença pareada por ciclo (ligado − desligado); decisão pela mediana das diferenças e pela fração de ciclos com o mesmo sinal; regressão por fase com draws como covariável (a cena derivou 3,4–10 mil draws no run 1 do 3.0).

| Chave | Métrica | Aprova se (mediana das diferenças por ciclo, em cena) | Reprova se |
|---|---|---|---|
| `VICTORY_KEEP_SHADOW` | ms/frame; secundária: `preparing` e placa seca com a thread de envio trabalhando | ms/frame **cai ≥ 2 ms**, sinal igual em ≥ 70% dos ciclos, e a linha `phase 3.1 CPU` mostra `keep_found_by_the_word` ≫ 0 | ms/frame sobe ≥ 2 ms, ou qualquer `ERROR`/device removed (`0x887A0006`), ou ERR-034 |
| `VICTORY_TABLES_ATOMIC` | idem | cai ≥ 2 ms, 70% dos ciclos, e `placed_cache_hits`/`host_written_found_by_flag`/`partly_viewed_found_by_flag` > 0 | sobe ≥ 2 ms, `ERROR`, ERR-034 |
| `VICTORY_READABLE_MEMO` | idem | cai ≥ 2 ms, 70% dos ciclos, e `readable_memo_hits` ≫ `readable_memo_noted` | sobe ≥ 2 ms, `ERROR`, **qualquer textura branca/vegetação piscando nova (ERR-034)** |

**Reprovação em qualquer chave (vale para todas):** `ERROR` no log, device removed, o WARN `no free dynamic descriptor slots: a table is not made` (agora ligado ao `dynamic()`, que **não tem chave**; se aparecer com a chave nova em qualquer fase, é regressão do item 1 e o run diz isso), ERR-034 visual, queda do processo antes de 10 ciclos por causa de chave nossa.

**Leitura da linha nova (sanidade, sem A/B):** `keep_same_found_under_the_lock / (word + same + changed)` = fração de repetição de `keep` (decide o teto de `keep`). Com `KEEP_SHADOW` ligado numa fase, `keep_found_by_the_word` deve ser ≈ essa fração; as 3 chaves ligadas/desligadas aparecem em linhas de 10 s que cruzam fases (a linha de 10 s não alinha com a fase de 15 s: usar o horário do `A/B phase N bits B on [...]`).

**O que o A/B não mede (itens sem chave):**
* **Item 1 (`dynamic`) e `epoch`/`SmallVec` rodam sempre.** Para medir o efeito do `dynamic()` isolado seria preciso um A/B entre exes (este × `victory-f3-keys.exe`/`dfa59ef`) em runs separados, confundido por cena. Alternativa barata: o `diag` (`copystat`) tem `DynamicNs/DynamicAsked/DynamicRefused`; um run `diag` curto dá `ns` por chamada e fração recusada, só estrutura. **Decisão do usuário** se vale o run.
* **WPR de 10–20 s com `-start CPU -start GeneralProfile`** (§7.5, só depois do `compiling` sumir), uma com as 3 chaves desligadas e uma com as 3 ligadas (`$env:VICTORY_READABLE_MEMO=1`, etc., **sem** `VICTORY_AB`), compara direto `State::tables` (exclusivo 17 ms/frame de tempo de thread na base do §7.6) e `HostHeap::keep` (13,5 ms/frame), que é a métrica que o design aponta. Complementa o A/B (que mede parede, não CPU de thread).

**Se aprovada:** nenhuma chave sobe de padrão por um run só; 2ª rodada com a combinação vencedora fixa × base (mesmo critério).

## 5. Conflitos esperados e o que fica de fora

* **Com `fase3-0b-hooks`** (outra thread; resolver depois, como combinado): ela já modifica `crates/victory-gpu/src/host.rs` e `lib.rs` no working tree. Este branch toca em `host.rs` (campo `epoch`, `next_epoch_list`, 1 teste), `lib.rs` (`mod cpu31;`), `vram/mod.rs` (linha nova no `report_process`, ao lado da `phase 3 switches`), `descriptor/host.rs`, `draw.rs`, `resource.rs`, `texture.rs`, `texlate.rs`, `Cargo.toml`/`Cargo.lock`. Os conflitos prováveis são só de contexto (`lib.rs`, `host.rs`).
* **Não feito** (fora do §4.1, por instrução): barreiras 4.2, `PORT_GUARD`/`GUARDS` (§7.7.4), contador de posse do `GUARDS`, DXIL 3.2, span em `xmem::pool::serve`. **Não atualizei** `ERROS.md`/`SUMARIO-IDEIAS.md`/`AGENTS.md` (a instrução era registrar só neste arquivo).
* **Riscos que só o run mostra:** (a) hit rate de `readable_memo` (se o epoch da lista andar a cada draw, o memo quase não acerta); (b) `keep` repetição baixa ⇒ teto de `keep` baixo; (c) `texture_at` ainda pega o lock global na 1ª vez de cada (endereço, descrição) por thread (a tabela de TLS tem 1024 entradas, colisões trocam entradas).

## 6. Revisão arquitetural (2026-12-05, só leitura de código; nada foi compilado, testado nem rodado)

> **Escopo e método.** Revisor separado. Li `git diff dfa59ef..fase3-1-cpu` (`af1bd89`, `70c126f`, `857fd58`) no worktree `D:\victory-belobug-31`, contra o contrato (DESIGN-FASE3-CPU-GPU §4.1 e §1). **Não** rodei build, testes, clippy nem `xtask policy`: as contagens do §1 (554 testes, 0 warnings, 317 arquivos) são do autor. Esta seção só acrescenta.
> **Veredito:** **sem achado bloqueante; apto para o run do usuário.** Um ponto (B1) muda **o que se espera** de `VICTORY_TABLES_ATOMIC` e vale decidir antes do run; nada invalida o A/B.

### 6.1 Conferência ponto a ponto

| Ponto do contrato | Resultado |
|---|---|
| **Hierarquia de locks (§1)** | Inalterada. `keep_by` lê um atômico e só então pega o lock do slot; troca real: `retire_resource(old)` **fora** do lock (`descriptor/host.rs` `keep_by`, depois do bloco do `Mutex`). `release` continua pegando `next` e, aninhado, o lock de cada slot (ordem `next → slot` de antes), com `kept_word.store(0)` sob o lock do slot e `retire` depois de soltar `next`. `epoch`, memo e caches TLS não têm lock. `texture_at` ainda toma `PLACED_TEXTURES` (nível `TEXTURES/PLACED_TEXTURES`) na 1ª vez por (endereço, descrição) por thread, como antes. Nada novo acima de `Host::submitted`; `relay_worker` não é tocado. |
| **Invariante `kept`/`Evict` e `retire_resource(old)`** | **Preservada.** Nenhum `Evict()` novo; toda troca de recurso num slot devolve o antigo a `retire_resource` depois de soltar o lock; `release` idem. A palavra `kept_word` só é gravada sob o lock do slot (`keep_by` e `release`); o slot segura uma referência ao recurso, então o endereço que a palavra nomeia não pode ser reaproveitado enquanto a palavra o nomeia (sem ABA). Um `keep` do mesmo recurso que passa pela palavra não clona nem toca no lock: igual ao "mesmo de novo, nada a aposentar" de antes. |
| **Chaves desligadas = comportamento idêntico** | **Sim nas três mudanças "sempre ligadas"**, com as ressalvas de custo abaixo. Ver §6.2. |
| **Dependência `smallvec 1.16`** | Já estava no `Cargo.lock` como dependência de outros crates (1.16.6, mesmo checksum); só entrou a linha na lista do `victory-gpu`. Nenhuma versão de outra dependência mudou. Licença MIT/Apache-2.0, a que o repo já usa. |
| **Nenhum hash, offset ou dado do jogo** | Varri o diff por hex longo/hash: nenhum. |
| **Teto de 640 KiB** | `descriptor/host.rs` 318 582 B, `draw.rs` 270 703, `host.rs` 550 690 (84%), `resource.rs` 201 282; código novo em `cpu31.rs`, `draw/memo.rs`, `descriptor/runs.rs`. |
| **Conflito com `fase3-0b-hooks`** | `git merge-tree` (somente leitura): **0 conflitos de texto** (ver §10.4 do DESIGN-FASE3-0B-HOOKS). |

### 6.2 As mudanças "sempre ligadas"

* **`HostHeap::dynamic` (bitmap, `descriptor/runs.rs`).** Conferi a regra por leitura, além do teste diferencial do autor (`it_finds_what_the_walk_finds`, 11 tamanhos de anel, 3000 passos cada): 1ª passada = primeiro encaixe em `[cursor, len-n]`; 2ª = `[0, min(cursor-1, len-n)]` (equivale ao `second_end = cursor+n-1` antigo, sem cruzar o fim); `enough == false` → `None` (como `take(0)`); `cursor == 0` → 2ª passada vazia (como `second_end < n`); `release` usa `clear()` por slot e só conta o que estava tomado, como o `get_mut(at..end)`. `find(_, 0)` devolve `None` e o scan antigo teria um resultado estranho para `n == 0`, mas `dynamic()` já recusa `n == 0` antes (`descriptor/host.rs:1993`): sem diferença observável. Custo extra de memória: 32 KiB de bits + 512 B de resumo para 262 144 slots.
* **`epoch` por lista (`host.rs`).** `epoch = lista << 32 | local`. Único entre listas e nunca 0 (`next_epoch_list` começa em 1). O ponto crítico para o memo é **a reutilização de lista do pool**: `reset_as` chama `changed_something()` no início (`host.rs:6999`), então uma lista reusada nunca repete o epoch que tinha antes do reset. Os pontos que movem o epoch (`transition` em estado novo/mudado, `settle`, `twin_use`, `twins_written`, cópia adiada, `defer`, `place.rs:297`) são os que o atalho antigo (`FreshTable::ready`) já usava. Estouro do contador local: 2^32 mudanças por lista, fora de alcance.
* **`SmallVec<[u32; 8]>` em `tables()`.** Troca de contêiner; spill para heap acima de 8, como o `Vec`.
* **`keep` com `Option<&ID3D12Resource>`.** Mudança de assinatura pura; o `AddRef` só acontece na troca. Efeito colateral bom: baseline mais barato que `dfa59ef`.

**Consequência para a leitura do A/B:** essas três não têm chave, então **a fase "tudo desligado" já é mais barata que o exe de `dfa59ef`**. O A/B mede só as 3 chaves; o ganho das sempre-ligadas só se vê comparando exes (ou com a WPR do §4).

### 6.3 Achados

**Bloqueante:** nenhum.

**Corrigir antes do run**

| # | Onde | Achado | Correção sugerida |
|---|---|---|---|
| **B1** (decisão; não invalida o run) | `texture.rs:743-755` (`upload_from`), `:556-565` (`host_written`) | Com `VICTORY_TABLES_ATOMIC` ligada, `upload_from` olha o flag do recurso e, **se falso, ainda toma o `Mutex<HashSet>`** (`flagged \|\| HOST_WRITTEN.lock()…contains`). O caso comum (textura que o host nunca escreveu) **não evita lock nenhum**; só o raro positivo evita. O contador `host_written_found_by_flag` conta só positivos. O §4.1 item 2 pedia `HOST_WRITTEN → AtomicBool`; o ganho real dessa parte é ≈ 0, e o de `TABLES_ATOMIC` vem de `placed_cache` e de `partly`. O autor manteve o conjunto como autoridade de propósito (um endereço que sobrou no conjunto de um recurso destruído responde "escrito" para o recurso novo no mesmo endereço, e hoje é assim). | Escolher antes do run: (a) aceitar e ler `TABLES_ATOMIC` como "placed + partly"; ou (b) com a chave ligada, flag falso = falso (3 linhas; muda só o caso de endereço reaproveitado, onde o conjunto dá "escrito" errado hoje). Se (b), vale um teste de reuso de endereço. |

**Menor**

| # | Onde | Achado |
|---|---|---|
| M1 | `cpu31.rs` `count`, `descriptor/host.rs` `keep_by` | Os contadores de `keep` contam **também com a chave desligada** (de propósito, é a fração de repetição). ≈ 237 mil `keep`/frame × 1 acesso TLS ≈ 1 ms de tempo de thread por frame (estimativa, não medida), presente nas duas fases do A/B de `KEEP_SHADOW`. Justo para o contraste; só não é "zero custo". |
| M2 | `texlate.rs` `viewed` | Depois de `whole()` (que não enxerga o flag) o flag fica verdadeiro e, com a chave ligada, uma nova visão parcial não volta a ser rastreada até uma visão do nível 0. `PARTLY` só alimenta a telemetria `texlate::note(Kind::Full)`, então é só estatística (o autor já disse). Nas fases ligadas essa linha de telemetria fica enviesada; não compará-la entre fases. |
| M3 | `texture.rs:556-565` | `host_written` agora faz `resource(this).host.written.swap(true)` **sempre** (inclusive com a chave desligada), uma desreferência nova de `This`. `crate::resource::texture_memory(resource)` já desreferenciava na 1ª vez, então não vejo recurso inválido novo, mas é caminho "sempre ligado" que o §1 chama de "puro": registrar. |
| M4 | `draw/memo.rs` `known/note` | O memo compara só o hash de 64 bits da view, não a view. Colisão na mesma lista e na mesma entrada da tabela de 512: desprezível (2^-64 por par). Nada a fazer. |
| M5 | `descriptor/host.rs` (`kept_word`) | +8 B por slot de `kept` em cada `HostHeap` (`count + extra` slots). Pequeno frente às tabelas do Fase 2.1, mas conta no "process memory". |

### 6.4 Riscos que só o run mostra (acréscimo ao §5)

* `READABLE_MEMO`: a premissa é que a **primeira** leitura de uma view numa lista já decidiu tudo que a segunda decidiria (cópia host pedida, upload anotado para o submit, estado garantido, profundidade testada) e que qualquer mudança que importe move o epoch da lista. Conferi as fontes do epoch (§6.2), e o upload é adiado para o submit (`Step::Copy`), então a 2ª leitura não teria o que acrescentar. **Se aparecer textura branca/vegetação piscando mais frequente numa fase com a chave ligada (ERR-034), é aqui.**
* `READABLE_MEMO` e `TESTED_DEPTH`: o memo guarda e reaplica o "depth alvo testado" por entrada; o código de `readable` e o de `tables()` (`draw.rs:4557-4577, 4639-4648`) usam o mesmo padrão de guardar/restaurar `(alvo, achou)`, então o contrato de `TESTED_DEPTH` não muda.
* Interação futura com o 0B.2: nenhuma direta. O `Shadow::copy`/`finals` não passam por `readable`.


---

## 7. Resultados dos runs 2 e 3 (acrescentado em 2026-12-05, noite; nada acima foi alterado)

### 7.1 Run 2 (`ebcf988`): INVÁLIDO como A/B

O PowerShell mostrou `linha:3` (o run 1 foi `linha:26`): **só rodou o fim do bloco de env**. O log prova: 3840×2160 (não 1280×720); cache em `D:\victory-data\cache` (não `cache-belobug`; biblioteca de PSO de 459 KB, 1019 early contra 4856); workers = 8; wait budget 500 ms (não 1500); sem ambient, sem `PORT_CONSTANTS`/`PORT_CBV`/`WC_NO_BACK`. Compilou ~2500 PSOs de 21:28 a 21:37:25; de 21:34 a 21:37 ficou ~550 ms/frame com 83 draws (= o orçamento de espera de PSO de 500 ms/frame; é o "Compiling" e o 1 fps). Só 4 min de cena quente (~1,75 ciclos de 120 s; o mínimo do §4 é 10). Quente: mediana 625 ms, VRAM Critical. **Não usar para decidir nada de chave.**

O que se aproveita (só contadores, sem A/B): `READABLE_MEMO` hits/noted 4,7 (o caminho roda); `TABLES_ATOMIC` `placed_cache` 98,8% de acerto; `KEEP`: só **5,9%** das chamadas repetem o mesmo recurso.

### 7.2 `KEEP_SHADOW`: FECHADO por teto < 1 ms

Com 5,9% de repetição, o teto de ganho de `keep` é < ~1 ms/frame (inferido de contadores, não de A/B), abaixo do limiar de 2 ms do §4. A chave fica no código, desligada, e **sai do bloco** dos próximos runs.

### 7.3 Run 3 (21:56–22:12; `VICTORY_AB=15,VICTORY_READABLE_MEMO,VICTORY_TABLES_ATOMIC`): VÁLIDO em configuração, INCONCLUSIVO em efeito

* Config conferida no log: `linha:26`, 1280×720, `cache-belobug`, workers 3, wait 1500, ambient/port1/port5 presentes. 0 `ERROR`, 0 device removed, 0 `no free dynamic descriptor slots` (o item 1, `dynamic()`, não regrediu).
* 13 ciclos de 60 s em cena, mediana **220 ms (4,5 fps) a 7,4 mil draws**; resíduo σ = 61 ms. **MDE ≈ 48 ms**, contra o critério de 2 ms do §4: a parede não pode decidir.
* `READABLE_MEMO` **+3,7 ± 17 ms** (pareado por ciclo +19; 5 de 13 ciclos negativos). `TABLES_ATOMIC` **−15 ± 17 ms** (pareado −5,8; 9 de 13 negativos). **Ambos inconclusivos**: nem aprovam nem reprovam; nenhuma chave sobe de padrão.
* Contadores: memo hits/noted ~6:1; `placed_cache` ~98%.
* `WARN` ERR-034: 200 no total, **87% num único evento de 2 min (22:04–22:06)**, em todos os níveis; só `MEMO` 8. Não é efeito de chave.
* **Veículos normais** neste run (22:15). Como o run 3 alternou `MEMO`/`ATOMIC` no meio do run sem escurecer nada, a alternância dessas duas é inocente; o preto do run 1 dos hooks é das chaves de guards (ver [DESIGN-FASE3-0B-HOOKS.md §11.2](DESIGN-FASE3-0B-HOOKS.md)).
* Indício, não prova: `copies` 63 ms no run 1 dos hooks contra 36 ms neste run (cenas de 7,7 mil e 7,4 mil draws) sugere custo do branch hooks (instrumentos); o controle sem `VICTORY_AB` deu `copies` 19 a 8,7 mil draws, o que enfraquece essa leitura. Sem conclusão.

### 7.4 Próximo passo

A/B de parede está encerrado para o 3.1-CPU (MDE ~48 ms ≫ teto de 2–4 ms). **WPR de CPU, `State::tables` e `HostHeap::keep`, 3 chaves desligadas × ligadas fixas (sem `VICTORY_AB`)**, como no "O que o A/B não mede" do §4: 10–20 s, `-start CPU -start GeneralProfile`, só depois de o `compiling` sumir, mesmo bloco de env (conferir `linha:26`). Métrica: exclusivo de `State::tables` (17 ms/frame de tempo de thread na base do §7.6 do design) e `HostHeap::keep` (13,5 ms/frame, esperado cair pouco dado o teto de 7.2). Teto de parede continua ~2–4 ms: uma queda de CPU de thread que não vira parede **não** sobe a chave.
