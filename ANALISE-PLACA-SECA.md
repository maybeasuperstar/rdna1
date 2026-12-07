# ANALISE-PLACA-SECA.md — por que a placa vai e volta, e quanto uma sobreposição perfeita renderia

> **Tipo:** investigação só de leitura, 2026-12-05. Nenhum run, nenhum arquivo do `victory-belobug` tocado (a árvore tem edições de outras threads; li o `HEAD` `dfa59ef` e os arquivos que não estão marcados como modificados). Scripts e saídas: `D:\victory-data\analise-placa-seca\` (`scripts\`, `out\`, `txt\` = logs convertidos de UTF-16, descartáveis).
> **Marcação:** **[MEDIDO release]** = linhas dos logs `release` (1 s, médias por frame) · **[MEDIDO diag]** = timeline `diag` por submissão (estrutura, não ms de release) · **[MEDIDO ETL]** = `wpr-city-a1ce1f4.etl` · **[MEDIDO RGP]** = eventos de fila do `capture-city-a1ce1f4.rgp` · **[INFERÊNCIA]** = leitura minha em cima do medido.
> **Convenção:** "placa seca" = `nothing of ours queued` (fila da placa sem nada nosso). `behind` = a parte dela com a thread que segura o lock de envio **preparando** (o `working()` de `host.rs`); `resto` = `idle − behind` (a thread esperando ou o título ainda sem enviar). "Cena" = linhas de 5 s com `> 1000 draws` e `< 12 fps`.

## 0. Resumo (leia isto primeiro)

1. **O vaivém não é por submissão nem por frame: é por evento, de 5 a 50 ms.** No timeline `diag` (3 frames, 614 ms) a placa seca soma 205 ms em 19 secas; 3 secas de ≥ 20 ms são 65% do total e 7 secas de ≥ 5 ms são 90%; as de < 1 ms (a maioria das submissões) são 1%. São ~3–4 secas ≥ 2 ms por frame. Acima do frame há outra escala: segundos de parada por hard fault (relay 737 e 799 ms, thread do título 1 420 ms no ETL) em que **GPU e CPU caem juntas** (correlação por segundo de ocupação × CPU do processo: **+0,75**). Não é revezamento "CPU espera GPU / GPU espera CPU" a 1 s; é o sistema inteiro parando e voltando.
2. **A placa seca é, na mediana, ~70–77% preparo serial da thread de envio com a fila vazia; o resto (23–32%) são esperas e o título sem enviar; a espera do teto de 48 quase não coincide com placa seca.** [release] cena limpa da ETL (4,65 mil draws): seca 16,6 ms = 12,8 atrás do preparo + 3,8 resto, de 104,7 ms. Em cenas de 6–8 mil draws: 24–39 ms de seca, 68–75% atrás do preparo. A espera do teto ocupa 22–45% do frame mas, no `diag`, 81–96% dela acontece com a placa ocupada. O preparo só aparece como seca quando passa de ~34 ms/frame (regressão, n = 954: `behind ≈ −27 + 0,91·copies + 0,80·textures + 0,77·outros`, R² 0,89): acima disso ~0,85 ms de seca por ms de preparo, qualquer parcela.
3. **`WAIT_DEFER` deu nulo porque o que ele pode esconder não é o que deixa a placa seca.** No `diag` só 1 das 11 esperas do teto teve a placa seca (32,9 ms) e, nessa, a thread só tinha 0,5 ms de trabalho antes do próximo envio (é a 2ª parte da mesma chamada `ExecuteCommandLists`); as esperas que ele esconderia (21 ms, 10 ms, 6 ms) aconteceram com a placa ocupada. Teto medido do que ele esconderia **na placa seca: ~2 ms em 6 frames** (0,5 + 1,5). A espera que importa quando há seca é a do **relay** terminando um pouso, e a chave não encurta o pouso. Se o caminho rodou **não está provado**: nenhum log em `D:\victory-data` tem a linha de contadores com a chave pedida.
4. **Teto com sobreposição perfeita (frame ≈ max(fila da placa, cadeia da thread de envio)): +20 a +30% de fps.** Por faixa de draws (medianas, release): 4–6 mil 7,1–7,3 → **8,9–9,4 fps**; 6–8 mil 6,2–6,3 → **7,8–7,9**; 8 mil+ 4,7–5,1 → **6,0–6,4**; cena da ETL (4,65 mil draws) 9,6 → **11,4**. **10–15 fps não saem de sobreposição.** 10 fps só é alcançável na cena leve; para 15 fps (67 ms) a fila da placa teria de cair de 88–127 ms para < 67 ms, e a cadeia da thread de envio (78–113 ms) também.
5. **O teste mais barato da causa principal não muda comportamento: contadores no release.** (a) placa seca **com a thread parada no teto**, (b) placa seca por etapa do preparo, (c) maior pouso do relay por segundo. ~30–50 linhas, sem A/B. Depois, dois A/B de uma chave cada: `VICTORY_PORT_GUARD` (1 linha de `cfg`) para o preparo e um teto 48 × 96 de listas para o relay. Não vale repetir `WAIT_DEFER`/`SWEEP_NO_SETTLE`.

## 1. Fontes e limites

| Fonte | O que deu | Limite |
|---|---|---|
| 9 logs `release` (`run-belobug-f3-ab/ab2/capture`, `c1b/c2/c3/c4`, `run-b9e2my-d1/d2`), convertidos e lidos por segundo (`scripts\parse_release.py`) | seca, `behind`, espera do teto, pouso do relay, preparo, draws; 271 + 425 + 118 linhas de 5 s em cena nos 3 principais | 1 s de resolução; `d1/d2` são A/B de `LOD_DETAIL` (mais pesados, usados só como confirmação); builds diferentes entre logs |
| `timeline-f3.300` e `.240` (`diag`, uma thread de envio, `the card` = carimbos de GPU por submissão) | por submissão: envio, início/fim na placa, o que a thread de envio fazia em cada seca (`timeline_gpu_gaps.py`, `gap_hist.py`, `defer_ceiling.py`, `recorders_vs_cap.py`) | só 2 janelas de 3 frames; `.300` = 5,8 mil draws a 3–5 fps; `.240` = pico de streaming a 1,7 fps; o `diag` infla alguns itens (espera dos heaps) |
| `capture-city-a1ce1f4.rgp` (`rgp_queue_events.py`) | tempo ocupado da fila por frame | captura SQTT: os vãos entre envios (239–300 ms de frame) **não** são de release; o tempo ocupado (100–105 ms) é estável |
| `wpr-city-a1ce1f4.etl` via `out\full` do perfil anterior (`etl_cpu_per_second.py`, `hf_vs_dry.py`) | CPU e hard faults por segundo e por papel de thread, janela limpa 280–340 s | alinhado ao log por relógio deduzido (±1 s); **o ETL não tem o provider de GPU** (DESIGN §7.7.7), então não dá seca; não reextraí o ETL de 6,3 GB |
| Código: `host.rs` (`submit`, `send_late`, `relay_wait`, `relay_worker`, `relay_land`, `working()`, relógio da placa), `host/defer.rs`, `queue.rs`, `queue/behind.rs` | mecanismo do teto e auditoria dos caminhos | HEAD `dfa59ef`; `watch.rs` está modificado por outra thread (não usei) |

## 2. (1) O vaivém é por submissão, por frame ou por evento?

**Por evento.** Em três escalas:

| Escala | Evidência | Leitura |
|---|---|---|
| Submissão (29–53 envios por frame) | [diag `.300`] das 19 secas, 7 têm < 1 ms e somam 2,8 ms de 205 (1%) | não é por submissão: a fila (≈ 20–40 ms de trabalho no teto de 48 listas) absorve o preparo comum |
| Evento de 5–50 ms dentro do frame | [diag `.300`] 4 secas de 5–20 ms (52 ms, 25%) + 3 de ≥ 20 ms (132 ms, 65%); 3,3–4,0 secas ≥ 2 ms por frame. [diag `.240`] 4 secas ≥ 20 ms = 94% | é aqui. Cada seca é uma parada única dentro de uma submissão (§3) |
| Frame | [diag] seca de 36% / 42% / 18% em 3 frames seguidos. [release] ocupação impressa por segundo: p5–p95 **57–90%** (ab2) e **42–88%** (capture), autocorrelação em lag 1 s **+0,45 a +0,58**, lag 5 s +0,23 a +0,47 | o frame é a soma dos eventos que caíram nele; o estado persiste ~1–5 s (cena) |
| Parada de segundos | [ETL+release, janela limpa 280–340 s] ocupação 83–91% no regime estável; 26% e 12% em dois segundos (~320–323 s), onde o relay ficou 737 + 799 ms bloqueado em hard fault no pagefile e uma thread do título 1 420 ms | **GPU e CPU caem juntas** (CPU do processo 473 ms/s contra mediana 6 448; correlação ocupação × CPU **+0,75**, n = 60 s; envio +0,73, gravadores +0,75, título +0,71) |

* **O "85% ↔ 39%" que o usuário vê:** [release, capture, 2 080 s em cena] ocupação < 50% em 8% dos segundos e 20% da seca; em ab2 2% dos segundos e 7% da seca; no `d1/d2` (mais pesados) 24–29% dos segundos e 48–51% da seca. Nos segundos < 50% o "hold still" de textura tem em média 33 ms/frame (tempo de thread) contra 3,8 nos demais (capture), 16 × 8 (ab2), 125 × 44 (d1), 326 × 56 (d2).
* **Associação, não prova:** por segundo, seca% × ms de hard fault do processo: **+0,65** (+0,48 sem os 3 segundos de parada); só do relay +0,53 (+0,34); inclinação sem as paradas: +7,7 pontos de seca por 100 ms de hard fault do relay no segundo. Há confundidor (cena nova traz streaming e preparo juntos). O perfil do ETL já tinha o relay com **4,5 ms/frame** de bloqueio por hard fault; a seca "resto" mediana da mesma janela é **3,8 ms**.
* **Os gravadores do título não ficam parados enquanto a thread de envio espera no teto** [diag]: 1,48 threads em média dentro das esperas (`.300`) e 2,08 (`.240`), contra 1,72 e 1,19 fora. Eu esperava o contrário; não vale dizer que o teto "trava" a gravação.

## 3. (2) De onde vem a seca: preparo, teto de 48 ou outra coisa

### 3.1 Release, em ms por frame (medianas das linhas de 5 s em cena)

| Janela | ms/frame | Placa seca | Atrás do preparo | Resto | Preparo (copies + textures) | Espera do teto 48 | Pouso do relay |
|---|---|---|---|---|---|---|---|
| ETL limpa (12:13:13–12:14:14 UTC, 4,65 mil draws, n = 12) | 104,7 | **16,6** (16%) | 12,8 (77%) | 3,8 (23%) | 51,1 (16,8 + 4,0) | 23,2 (22%) | 29,4 |
| ab2 (mediana 6,4 mil draws, n = 271) | 151,2 | **24,0** | 18,2 (76%) | 4,3 | 56,0 (17,6 + 4,9) | 58,7 | 31,5 |
| capture (n = 425) | 168,0 | **38,6** | 26,3 (68%) | 7,4 | 62,6 (18,0 + 7,4) | 55,1 | 39,4 |

(Medianas de cada coluna, calculadas à parte: `atrás do preparo` e `resto` não somam exatamente a seca.)

Com as caudas (média do tempo, peso igual por segundo): ab2 21,9% de seca = 15,5% atrás do preparo + 6,3% resto; capture 28,8% = 18,8 + 10,0. As linhas com resto ≥ 10% do frame são 14% (ab2) e 24% (capture) das linhas e respondem por **54% e 69% do resto** (25% e 40% da seca): o "resto" é cauda.

* **A espera de "GPU" do frame é toda espera do teto.** `on the GPU` ≈ `stood` ≈ `lists in the air`: 61,5 / 61,5 / 61,3 ms (ab2, média). Todos os outros motivos de `settle` medem 0,0 ms/frame em mediana (`title memory read`, `changed under shader writes`, `step of ours`, `memory value`, `fence wait`, `bottom-of-pipe`). A espera "synchronous submission or present" (o `settle` de 1,5 s) tem média 0,12–0,55 ms/frame: **≤ 0,3% do frame, não é causa**.
* **A espera do teto (22–45% do frame) quase não é seca.** [diag] `.300`: 173,8 ms de espera, placa ocupada em 81% (seca 33,6 ms = 1 espera de 32,9 ms); `.240`: 169,3 ms, ocupada em 96% (seca 7,2 ms). [release] a regressão de `resto` contra `air_ms` dá −0,01 ± 0,03; contra o pouso do relay +0,38 ± 0,06 (R² 0,05: fraca, mas é o único regressor que aparece).

### 3.2 O preparo exposto

[release, n = 954 linhas em 7 logs, `ms ≤ 600`] `behind ≈ −27,5 + 0,91·copies + 0,80·textures + 0,77·(preparo − copies − textures)`, R² 0,89, erros-padrão 0,02–0,03.

| Quintil do preparo (ms/frame) | 39–53 | 53–59 | 59–69 | 69–92 | 92–422 |
|---|---|---|---|---|---|
| `behind` (mediana) | 14,9 | 19,9 | 22,9 | 32,6 | 70,8 |
| seca total (mediana) | 20,8 | 26,3 | 30,6 | 41,1 | 86,7 |

* **[INFERÊNCIA]** a fila do teto esconde ~30 ms de preparo por frame; acima disso cada ms de preparo é ~0,8–0,9 ms de placa parada, **de qualquer das três parcelas** (copies 0,91, textures 0,80, outros 0,77). Com as médias (28,1 / 13,6 / 35,4 ms) o preparo exposto se reparte ~37% / 18% / 46%; não se diz que `copies` seja especial. Há sobreposição de definição (`behind ⊂ preparo`) e a cena pesada aumenta tudo junto: é associação.

### 3.3 O que a thread de envio fazia durante a seca [diag, span mais interno]

| | `.300` (205 ms de seca) | `.240` (990 ms, pico de streaming) |
|---|---|---|
| Dentro de `submit` (preparo e esperas de lock) | **~74%**: espera dos registros dos heaps 51,8 (25%, só no 1º frame; no release a espera dos heaps é ~5 ms/frame), join dos workers de cópia (`shadow::wide`) 39,7 (19%), refresh de cópia/textura 15, passos das listas 9,0, "work spread" 8,9, lock `GUARDS`/`Asking::hold` 10,1 | **~75%**: espera de lock em `descriptor::drop` 343,9 (35%), espera dos heaps 131,7 (13%), `Staging::refresh` 77,9 (8%), refresh 79, `sweep` 44 |
| Espera do teto (relay ainda pousando) | 32,9 (**16%**, uma espera de 34 ms) | 0 |
| Título ainda não enviou (`WaitForSingleObject` em código do título; os 5–6 gravadores estavam gravando) | 18,3 (9%) | 241,4 (24%) |
| Outros | ~1% | < 1% |

* **O episódio de 34 ms** (`.300`, 211–246 ms): a thread de envio espera "lists in the air" enquanto a placa roda 1,5 ms e fica seca 33 ms; o `victory-relay` está em "landing: copies in the PC's memory" por 41,8 ms. O teto conta as listas **até o relay pegá-las** (`relay_worker`, ramo `lists_free_at_run()`); com o relay ocupado num pouso longo, listas já executadas continuam contadas e a thread de envio não sai. [INFERÊNCIA a partir de código + timeline; no release o pouso médio é 2,0 ms (29,4 ms / 14,8 pousos por frame)].
* **Settle e present:** [release] `settle` ≤ 0,3% (acima). [diag] "the host's Present" 0,72 ms (`.300`) e 4,1 ms (`.240`), < 1% da janela.
* **Hold still / streaming:** não aparecem como causa estável; aparecem nos segundos de parada (§2). A cauda de 640 ms do `diag` `.240` já tinha sido localizada fora do preparo de textura (DESIGN §7.1 item 3).

## 4. (3) Por que `WAIT_DEFER` não removeu nada

### 4.1 O caminho rodou?

**Não confirmado.** O `run-belobug-f3-ab2-release.log` (o A/B com `WAIT_DEFER`) é anterior à linha `phase 3 switches since the last line`; os logs `c1b/c2/c3/c4` têm a linha uma única vez e com a chave **não pedida** (zeros). Nada em `D:\victory-data` prova o caminho. Indícios indiretos [release, ab2, ligado × desligado, em cena]: esperas do teto por frame 6,30 × 6,15, ms por espera 8,7 × 9,6, `air_ms` mediano 56,8 × 60,1, `ms/frame` 152,4 × 148,4. Se o caminho tivesse esperas já cumpridas quando chegassem, a contagem cairia; não caiu. Pelo código ele roda sempre que `most && relay_exact()` (6 vezes por frame) e a próxima `submit` for `late`; ver 4.3.

### 4.2 Por que o teto dele é ~0 onde há seca [diag, `defer_ceiling.py`]

Para cada espera do teto: `W` = duração, `T` = do fim dela até o próximo `submit: sending` (o trabalho que a chave esconderia: título + preparo seguinte), ganho máximo = `min(W, T)`.

| | `.300` (3 frames) | `.240` (3 frames) |
|---|---|---|
| esperas do teto | 11, 173,8 ms | 10, 169,3 ms |
| ganho máximo da thread (soma `min(W,T)`) | 47,3 ms (15,8/frame) | 15,0 ms (5,0/frame) |
| esperas **com a placa seca** | 1: W = 34,4, **T = 0,5**, seca 32,9 | 1: W = 9,8, **T = 1,5**, seca 6,5 |
| as de T grande | W 21,0 (T 53,8), W 47,0 (T 9,9), W 6,3 (T 6,9): placa seca 0,1 / 0,1 / 0 | W 4,6 (T 130,9): seca 0 |
| envios por chamada do título | 1,75 | 1,71 |

* Em 64% (`.300`) e 80% (`.240`) das esperas há outro envio **dentro da mesma chamada** `ExecuteCommandLists` depois delas (`execute_parts` divide por `cut_for`): a dívida é paga pela parte seguinte logo após o preparo dela. Só as de fim de chamada deixam o título trabalhar entre dois envios.
* **O que ele esconde acontece com a placa ocupada; o que importa (seca com teto cheio) é espera do relay,** que a chave não encurta. Teto na placa seca: 0,5 + 1,5 ms em 6 frames. É coerente com o nulo (`+0,4 ± 2,1` ms de seca com a thread trabalhando, `−1,5 ± 2,8` de seca total).
* A métrica principal do A/B ("seca com a thread de envio trabalhando" = `behind`) **exclui por construção a espera do teto** (`working(false)` em `relay_wait`). Para `WAIT_DEFER` a leitura certa era a seca total e o `ms/frame` (também nulos).
* `SWEEP_NO_SETTLE`: o `settle` de 1,5 s custa ≤ 0,3% do frame (acima); o nulo é o esperado.

### 4.3 Auditoria dos caminhos de envio (o que o §7.1 dizia não auditado)

| Caminho (função, `HEAD dfa59ef`) | Espera do teto | Efeito da dívida (`defer::owe/take`) |
|---|---|---|
| `send_late` ← `execute_parts`/`execute_late` (de `queue.rs` `submit_cut` e `release_held`, `queue/behind.rs` `Job::go`) | verifica `flying >= late_most()` e **deve** (ou deixa a dívida) | OK: `owe()` só no ramo `most && relay_exact()`; antes dele, `told && !late_writes()` e `sizes` fazem `settle` completo (mais forte) |
| partes de uma chamada dividida (`execute_parts` + `card_steps::cut_for`) | a 1ª parte deixa dívida, a 2ª paga em seguida | **sem trabalho entre as partes**: sem ganho. 64–80% das esperas |
| `execute_own` (cópia do present em `Host`, passos da placa em `card_steps.rs`) | **não verifica o teto e não deixa dívida**; soma `flying += 1` | **paga** a dívida pendente (`submit(late=true)` chama `defer::take()`); no máximo +1 lista acima do teto |
| `Host::execute` síncrono (`queue.rs` `run_now`/`submit_split`/`release_held` sem `late`, `texture/ahead.rs`, `card_steps.rs`, ferramentas de `indirect.rs`/`resource.rs`) | n/a | **descarta** a dívida (`defer::take()` no ramo `!late`) e faz `settle(WHY_SYNC)` completo; [release] `settle` síncrono ≈ 0 em cena |
| thread que envia | [diag] 157 de 158 (`.300`) e 125 de 125 (`.240`) submissões saem da mesma thread; 1 sai do ajudante `late-wait` | a "próxima submissão" é a próxima na ordem do lock `submitted`: não há dívida paga por thread errada |
| `OWED` (flag global) | 1 bit | dois envios seguidos que batem no teto deixam uma dívida só |

Resumo da auditoria: **nenhum caminho vaza a dívida nem passa do teto de forma relevante**; a chave só consegue esconder espera quando há trabalho do título entre dois envios, e isso é minoria das esperas.

## 5. (4) Teto de fps com sobreposição perfeita

**Modelo [INFERÊNCIA com medidas]:** frame ≥ max(`fila da placa` = `ms − idle`, `cadeia de envio` = `ms − espera do teto`). A fila da placa é tempo com algo nosso na fila (inclui bolhas dentro da fila: barreiras, ver RGP do barco), **não** é só execução. Sobreposição perfeita = nenhuma seca e a espera do teto escondida, mesmo trabalho.

| Faixa de draws (release, medianas) | ms/frame (fps) | fila da placa | cadeia de envio | piso | **fps de teto** | ganho |
|---|---|---|---|---|---|---|
| ETL limpa, 4,65 mil (n = 12) | 104,7 (9,6) | 88 | 81 | 88 | **11,4** | +19% |
| ab2, 4–6 mil (n = 49) | 136 (7,3) | 112 | 84 | 112 | **8,9** | +21% |
| ab2, 6–8 mil (n = 113) | 161 (6,2) | 127 | 87 | 127 | **7,8** | +26% |
| ab2, 8 mil+ (n = 42) | 196 (5,1) | 156 | 108 | 156 | **6,4** | +25% |
| capture, 4–6 mil (n = 85) | 140 (7,1) | 106 | 104 | 106 | **9,4** | +31% |
| capture, 6–8 mil (n = 102) | 158 (6,3) | 127 | 101 | 127 | **7,9** | +25% |
| capture, 8 mil+ (n = 115) | 212 (4,7) | 167 | 112 | 167 | **6,0** | +27% |
| base da Fase 3 (§3 do design) | ~220 (4,5) | ~176 | — | ~176 | **~5,7** | +25% |

* **Fonte independente da fila da placa:** [RGP da cidade] a união dos intervalos de CmdBuf da fila principal dá **100,4 / 103,2 / 102,3 / 104,9 / 104,0 ms** em 5 frames seguidos (268–269 CBs por frame), contra 88 ms de `ms − idle` do release na cena da ETL (mesmo run, depois da WPR; não conferi os draws da captura; a captura é instrumentada). No frame 8730, o de menor span, 127,4 ms, 79% ocupada, seca 27,0 ms (11,5 com a CPU atrasada). O tempo de GPU por frame é estável; o que muda entre frames é a seca.
* **Só tirar a seca atrás do preparo** (sem tocar o resto): 8,6 / 7,3 / 6,1 fps nas faixas de 4–6 / 6–8 / 8 mil+ do ab2 (+18–20%), ou seja, ~75% do teto vem do preparo exposto e ~25% do resto (cauda e esperas).
* **10–15 fps?** **[INFERÊNCIA]** Só por sobreposição, não. 10 fps = 100 ms: a cena da ETL (88 ms de fila) chega perto (11,4 no teto); cenas de 6–8 mil draws têm 127 ms de fila (teto 7,8). 15 fps = 67 ms: exige fila < 67 ms **e** cadeia de envio < 67 (hoje 81–112). O caminho para ≥ 10 fps na cena de 6–8 mil draws passa por **reduzir tempo de GPU na fila** (RGP do barco: 43% do frame com 0 waves, 34 ms de tempo morto dentro de CBs, `mesh_indirect` serializado; **a cidade não foi decodificada**: o SQTT está no `.rgp`, só li a fila) e por cortar a cadeia da thread de envio (preparo 51–63 ms + o resto da thread, sobretudo o título, 27–30 ms por frame). Sobreposição perfeita é o primeiro degrau (+20–30%), não o último.

## 6. (5) O que mais barato testaria a causa principal

**Causa principal [MEDIDO + INFERÊNCIA]:** preparo da thread de envio exposto quando a fila esvazia (~70–77% da seca na mediana), mais paradas por evento (relay/hard fault) que dominam a cauda. Os testes, por custo:

| # | Teste | Custo | O que separa | Previsão / critério |
|---|---|---|---|---|
| 1 | **Contadores só de release, sem mudar comportamento:** (a) placa seca com a thread **parada no teto** (um `parked()` irmão de `worked()`, no `relay_wait(WHY_MOST)`); (b) seca por etapa do preparo (um id de etapa lido pelo relógio da placa no envio: copies / textures / heaps / passos / resto); (c) maior pouso do relay por segundo | ~30–50 linhas; qualquer run de 5 min dá centenas de segundos | troca a regressão (§3.2) e a inferência do relay por medida direta | (a) ≈ `resto` (3–12 ms): se ≤ 2 ms, a ideia de "teto + relay" morre; (b) mostra se `copies` é 37% ou outra coisa |
| 2 | A/B `VICTORY_PORT_GUARD` (o §7.7.9 item 1: trocar o `cfg` do `ab::pick` para `any(diagnostics, ab)`) | 1 linha + 1 run A/B (critério do §7.7) | testa "preparo na cadeia crítica" por intervenção: cada ms de `copies` cortado deve virar ~0,85 ms de seca (só com preparo > ~34 ms/frame) | `copies` −4 ms ⇒ seca −3,4 ms, `ms/frame` −3 a −4 ms; se `copies` cair e a seca não, a regressão estava errada |
| 3 | A/B do teto de listas, 48 × 96 (`late_most()` hoje é `OnceLock` de `VICTORY_LATE_WAIT_LISTS`; precisa virar fase do `ab`) | ~10 linhas + 1 run; vigiar o WARN `no free dynamic descriptor slots` (reprova) | o relay: com teto maior, o `resto` deve cair e o `behind` ficar | efeito ≤ `resto` mediano (4–7 ms); sem queda ⇒ o relay não é o canal |
| — | `WAIT_DEFER`, `SWEEP_NO_SETTLE`, `ASYNC_SUBMIT` | — | **não repetir** `WAIT_DEFER`/`SWEEP_NO_SETTLE`: teto medido ~0 nas secas (§4.2). `ASYNC_SUBMIT` (nulo, `c4-async`): [INFERÊNCIA pelo texto do log "prepared and sent by a thread of ours"; não li o código dele, que não está no `HEAD`] tirar o preparo da thread do título não encurta o preparo, que continua entre a lista fechada e o envio com a fila vazia; é compatível com a causa principal | — |

Ordem sugerida: **1 primeiro** (sem risco, resolve a atribuição), depois 2 e 3 só com o que o 1 mostrar (se a seca parada no teto for ≤ 2 ms, o 3 não vale o run).

## 7. Lacunas

* `diag` com 2 janelas de 3 frames cada; a estrutura (§2, §3.3, §4.2) pode não ser representativa de todos os momentos. Os números de `.300` e `.240` não são ms de release.
* O `release` não separa a seca por etapa nem a espera do teto com placa seca: o §3.1 usa `idle − behind` como limite superior e o `diag` como estrutura.
* A regressão do §3.2 e as correlações por segundo (§2) são associação, com confundidor de cena; o alinhamento ETL × log é por relógio deduzido (±1 s).
* Não decodifiquei o SQTT do RGP da cidade (waves ativas, barreiras mortas): é a lacuna do §5 para "10–15 fps".
* Não confirmei se o caminho de `WAIT_DEFER` rodou (§4.1).

## 8. Arquivos (`D:\victory-data\analise-placa-seca\`)

`scripts\`: `parse_release.py` (log → CSV por segundo), `analyze_release.py`, `regimes.py`, `ab_defer.py`, `regress_behind.py`, `rest_by_landing.py`, `events.py`, `ceiling.py`, `timeline_gpu_gaps.py`, `gap_hist.py`, `defer_ceiling.py`, `recorders_vs_cap.py`, `rgp_queue_events.py`, `etl_cpu_per_second.py`, `hf_vs_dry.py`. `out\`: um CSV por log + `analise-release-1.txt`, `regimes.txt`, `ab2-wait-defer.txt`, `ab2-sweep-no-settle.txt`, `regress-behind.txt`, `behind-by-prep.txt`, `rest-by-landing.txt`, `events.txt`, `ceiling.txt`, `timeline-gaps-300.txt`, `timeline-gaps-240.txt`, `gap-hist.txt`, `defer-ceiling.txt`, `recorders-vs-cap.txt`, `rgp-city-gpu-por-frame.txt`, `etl-cpu-por-segundo.txt`, `hf-vs-dry.txt`. `txt\`: logs convertidos (descartáveis). Todos os scripts só leem; para rodar um, `python -I scripts\<nome>.py <entrada>` (cabeçalho de cada um diz as entradas).

## 9. Contadores do §6 implementados (2026-12-06; offline, ainda sem run)

O teste 1 do §6 (contadores só de release, sem mudar comportamento) está implementado no branch `fase3-4.2.1-mesh` (`515de65` + `dadc98d`, a partir de `c1ce7aa`), módulo novo `crates/victory-gpu/src/seca.rs`, linhas de 1 s no log (só saem quando não zero). Detalhe e protocolo: [DESIGN-FASE3-CPU-GPU.md §7.9](DESIGN-FASE3-CPU-GPU.md).

* **(a) placa seca com a thread parada no teto:** linha `the card idle behind the submitting thread, by where it was working ... and parked at the ceiling of lists in the air (6a ...) while the card idled: X ms`. É o irmão de `worked()` (`parking()` em `relay_wait(WHY_MOST)` e no `settle` equivalente); `X ≤ 2 ms` mata a ideia de teto + relay (critério do §6).
* **(b) seca por etapa do preparo:** na mesma linha, os ms/frame da placa ociosa com a thread trabalhando, por etapa do `Host::submit` (`lock_and_steps`, `flights_it_reads_from`, `heaps_sync`, `sweep`, `gather_and_watch`, `refreshes_ahead`, `lists_steps`, `last_refreshes`, `snapshots`, `card_copies`, `heaps_records_and_lists_in_air`, `send_and_note`, `copying_back`, `outside_submit`); a soma é a coluna `behind` da linha do relógio da placa. Como funciona: o relógio de trabalho da thread (`working()`) agora acumula por etapa; o relógio da placa guarda o acumulado quando a placa fica ociosa e, ao próximo envio, soma a diferença. Limite: cópias de título e refresh de textura continuam juntos em `lists_steps` (a separação cópias × texturas segue só pelos contadores `PREPARING` da linha do quadro). Linha irmã: `the submitting thread's work by stage` (sem filtro de placa).
* **(c) maior pouso do relay por segundo:** `the relay thread's landings: n a frame, ms a frame, mean, the largest of the second`.
* **Carona (§4.2.1):** `batches of indirect mesh passes ended per frame, by what ended them` e `atomic indirect mesh batches per frame`.
* **Como ler:** os 35,4 ms de "other" do §3 são a soma do preparo exposto fora de `copies`/`textures`; a quebra por etapa diz qual etapa carrega a seca. Só vale com run novo (nenhum dado desses existe ainda). Comparar sempre runs inteiros com a chave fixa (mesma regra do §7.9 do design da Fase 3).

## 10. Primeiros números dos contadores do §6 (2026-12-06; runs A/B do M1a, 7–11 min de cena na cidade, 1.280×720)

Fonte: `run-belobug-f3-421-A/B-release.log` (build `dadc98d`), detalhe e demais achados em [DESIGN-FASE3-CPU-GPU.md §7.10](DESIGN-FASE3-CPU-GPU.md). Médias por frame nas janelas de cena (> 1.000 draws); A = 3–6 mil draws, 535 s; B = 7–11 mil draws, 259 s. **Cenas diferentes: ler como ordem de grandeza.**

| Contador | A | B |
|---|---|---|
| placa ociosa com a thread de envio trabalhando (`behind`) | 54,80 ms | 95,31 ms |
| · `last_refreshes` | 28,32 ms (51,7%) | 46,57 ms (48,9%) |
| · `lists_steps` | 17,58 ms (32,1%) | 28,68 ms (30,1%) |
| · `sweep` | 6,08 ms (11,1%) | 9,98 ms (10,5%) |
| · demais etapas somadas | < 2–4 ms | < 2–4 ms |
| `0B.0` `preludes` | 11,87 ms | 13,58 ms |
| (6a) parada no teto de 48 listas no ar, placa ociosa (`parked()`) | média 4,44 / med 0,50 ms (p90 5,0) | média 5,54 / med 0,80 ms (p90 12,0) |
| (6c) pouso do relay (ms/frame / pousos/frame / maior do s p90 / pico) | 42,49 ms / 21,7 / p90 77,9 / 1.216 ms | 72,27 ms / 24,7 / p90 126,2 / 4.228 ms |

* **(6a):** apesar da média `4,44 | 5,54 ms` passar do corte de `2 ms`, a **mediana é `0,50 | 0,80 ms`** (`6–8%` do `behind`, guiado pela cauda `p90 5,0 | 12,0 ms`): alavanca menor → **rebaixar `LATE_WAIT_LISTS`**.
* **(6b):** **95% do `behind`** está em apenas 3 etapas: `last_refreshes` (`~50%`), `lists_steps` (`~31%`) e `sweep` (`~11%`); as demais etapas somadas ficam abaixo de `2–4 ms`. Os `35,4 ms` de "other" do §3 concentram-se nessas etapas (`copies`/`textures` da linha do quadro vêm do contador `PREPARING`). Próximo corte natural: WPR de CPU da thread de envio dentro de `last_refreshes` e `lists_steps`.
* **(6c):** o relay pousa `21,7 | 24,7` vezes/frame (`42,49 | 72,27 ms/frame`), com cauda longa (`p90` do maior do segundo `77,9 | 126,2 ms`, picos de `1.216 | 4.228 ms`): são essas paradas que seguram a thread de envio (`WHY_MOST`) na cauda do §3.
* **Verificação e correções de auditoria (2026-12-06, logs brutos + `dadc98d`):**
  * **M2.1 (`set_targets`) descartado:** `set_targets`, `viewport_scissor`, `list_cut` e `found targets unchanged` foram **`0,00`** nos dois runs (`86,8–88,0%` dos flushes de lote são `indirect_mesh_batch_full`, `6,4–7,6%` `blend_stencil_bounds`, `4,2%` `draw_dispatch`).
  * **Contexto de cena / VRAM (A vs B):** A (`4.256` draws med.) ficou `44/52` amostras do ledger em `Tight` e só as últimas `8/52` (desde `00:38:04`) em `Critical` (`refused_mib` med. `6,5 MB`); B (`8.416` draws med.) ficou `27/27` (`100%`) em `Critical` (`refused_mib` med. `109 MB`). A perdeu mais vegetação/postes porque `dropped` foi `13×` maior (`844,5` grupos/frame = `3,66%`, `K=1` em `68,3%` [`330/483 s`], máx. `2.808` grupos vs `65,4` / `0,25%` / `1.539` no B).
  * **Teto de ganho ao corrigir `K`:** `1.628 × 34 µs = 55,3 ms` é o *overhead total* de lotes no B (`K_avg=3,06`), não o delta recuperável; subir `K → 8` ainda deixa `~620–750` lotes/frame → ganho recuperável realista **`~20–34 ms` em cenas pesadas (`~10–18 ms` em médias)** (inclinação OLS `34 ± 23 µs` ruidosa, apoiada no RGP).

## 11. Linha de descartes do mesh e K adaptativo (2026-12-06; offline, ainda sem run)

Commit `f2a7ace` (branch `fase3-4.2.1-mesh`): `mesh_line` em `seca.rs` passa a imprimir, por segundo e por frame, `indirect mesh groups left out per frame (§4.2.1, Passo 1)`: grupos descartados em total, os **induzidos pelo lote**, os de registro **grande demais para um buffer vazio** (`solo_single`, só o split v9 resolve) e os de registro que **cabe vazio mas não depois dos registros do próprio passe** (`solo_multi`), mais listas que pediram K menor, quedas e subidas de K e K do instante. Só imprime quando há descarte ou mudança de K. Detalhe e critério de aprovação: DESIGN-FASE3-CPU-GPU §7.11.

## 12. Runs do Passo 1 (k-a / k-b, 2026-12-06): números da linha de descartes e errata

Cena ~9 mil draws, VRAM Critical nos dois. Descartes por frame (A | B): total 66,6 | 76,1; induzido 59,2 | 56,7; solo_single 7,4 | 19,4; solo_multi 0 | 0. K≥4 em 48% | 62% dos segundos; 3,40 | 4,13 passes por lote; 1.279 | 1.171 lotes por frame. Placa ociosa 87 | 154 ms, `behind` 65 | 95 ms (picos de CPU em `copies`/`textures`, não de mesh).

* **Errata e conclusão operacional (`DESIGN-FASE3-CPU-GPU.md §7.12-errata`):**
  * GPU ocupada (`ms × %busy`) segue sendo **~63–70% do frame mediano** (**192,6 ms A | 185,5 ms B** em `276 | 295 ms`), com placa ociosa efetiva **62,7 | 95,2 ms** (`behind` med. 51,6 | 73,9 ms).
  * Controlando por passes/frame, o B economizou **`−250..310` lotes/frame (`~8,5–10 ms`)** e a mediana de GPU ocupada caiu `−17..20 ms` em `5–13k` draws, mas tudo ficou soterrado por `+71 ms` médios de ociosidade.
  * Janelas `> 500 ms` (`draws > 1000`, `making=0`): **4 no A, 9 no B** (não 1 e 5); o stall de `01:38:22` do B (`1.138 ms` ociosa) teve só `58 ms` de `behind` (`~1.080 ms` foram o título sem submeter).
  * **Veredito e fila:** `VICTORY_MESH_K_INDUCED` não entra (fica `0`, sem backoff 3→30 s). **Próximo:** **Passo 2 (CPU / placa seca)** — quebrar e atacar `last_refreshes` (~50%), `lists_steps` (~31%) e `sweep` (~11%) + consolidar `PORT_GUARD` fixo — antes de voltar ao **Passo 3 (GPU `v8`, `§4.2.2–§4.2.5`)**. Ver [DESIGN-FASE3-CPU-GPU.md §7.12–§9](DESIGN-FASE3-CPU-GPU.md).

## 13. Sub-timers do Pacote 2.0 (2026-12-06; offline, ainda sem run)

Branch `fase3-passo2-cpu` (`e966028`). Linhas novas de 1 s, em release, atrás de `seca::line` (código em `crates/victory-gpu/src/seca/sub.rs`): `sweep() per frame`, `the batch's flushes per frame`, `work spread over the kept threads, per call`, `the lists' steps per frame`, `Shadow::update per frame`, `the sub-timers' own cost`; no boot, `switches fixed for the whole run` e `sub-timers (Pacote 2.0): one span costs about N ns here`. Para filtrar no log: `grep -n "sweep() per frame\|the batch's flushes\|work spread over\|the lists' steps\|Shadow::update per frame\|sub-timers\|switches fixed"`. Como ler e o protocolo dos runs 2A/2B: [DESIGN-FASE3-CPU-GPU.md §7.13](DESIGN-FASE3-CPU-GPU.md). Os valores de partes de `Copy`, `Refresh`, `GpuWrite`, `Placed` e `Shadow::update` são **estimados de amostras** (1 em 8 a 128).

## 14. Runs 2A/2B do Pacote 2.0 (2026-12-06): números das linhas novas

Detalhe e veredito em [DESIGN-FASE3-CPU-GPU.md §7.14](DESIGN-FASE3-CPU-GPU.md); scripts em `analise-pacote2/` (`parse2.py`, `an1.py`, `an2.py`). Em cena (`draws > 1000`, `fps < 12`), mediana por segundo: `behind` 33,7 (2A) | 34,8 ms (2B); 61% do tempo `behind` do 2A está nos 10% piores segundos. `sweep` 12,1 | 10,9 ms (quase tudo `resource::let_go_idle`, ~40 ms por execução com a placa em `VRAM Critical`); `last_refreshes` 9,0 → 0,7 e `lists_steps` 1,65 → 2,7 ms, com `refreshes_ahead` 0,2 → 14,7 ms no 2B. Custo dos sub-timers: 0,15–0,19 ms/frame.


## 15. Fix de `resource::let_go_idle` e Run 2C (`2026-12-06`, `fase3-passo2-cpu` `61cc2e5`)

O `sweep` de ~40 ms por execução (§14) era a varredura de `resource::let_go_idle` sob `VRAM Critical`. Fix atrás de `VICTORY_LET_GO_FAST` (ligada; `=0` desliga): texturas sem cópia no host saem de `by_age` (flag `has_host` sob o lock de `made`, no lugar de `gone`, que nunca zera), `clean_kept` só roda quando algo lê o que ele acha (1 olhada em 64 para o relatório `kept`), e `HOST_WRITTEN`/`PIECES` são consultados para o que vai ser largado. Sub-timers novos por parte (`LetScan/LetClean/LetBlocks/LetMain/LetLow`). **Não medido no jogo.** Run 2C: `PORT_GUARD=1` + `SWEEP_NO_SETTLE=1`, sem `REFRESH_FRONT`. Critério e detalhe: `DESIGN-FASE3-CPU-GPU.md §7.15`.

**15.1 Resultado do 2C.** `sweep` por frame 15,1 | 11,4 | **4,8 ms** (2A | 2B | 2C), execução cheia 41 | 44 | **17,7 ms**, `SweepSettle` n = 0 (bolhas de 70–660 ms acabaram), espera do GUARDS 41 → 4,4 ms. Não atingiu ≤ 3 ms: `LetNoHost = 0` mostrou um bug do `61cc2e5` (o `made.take()` do sweep não baixava `has_host`), corrigido em `9cfded1`; as largadas ficavam em `by_age` e eram revistas a cada olhada. Passo 2 fechado com o bloco 2D (`PORT_GUARD` + `REFRESH_FRONT` + `SWEEP_NO_SETTLE` + fix), por decisão do usuário. `behind` típico não caiu (banda `8k+`, mediana 34 | 38 | 49 ms): `last_refreshes`/`TexTail` voltaram a subir sem `REFRESH_FRONT`. Run curto (4,25 min). Detalhe e veredito: `DESIGN-FASE3-CPU-GPU.md §7.16`.
