

### 7.15 Fix de `resource::let_go_idle` e Run 2C (`2026-12-06`, `fase3-passo2-cpu`, commit `61cc2e5`, sobre `e966028`)

Pedido do usuário: empacotar o fix do `let_go_idle` (os 3 pontos) no Run 2C, em vez de gastar um run só com sub-timers. Cada ponto foi conferido no código antes de editar.

**Os 3 pontos, o que foi feito e por quê**

1. **Passagem 1, pular `r.host.gone`: NÃO feito como escrito (inseguro).** `gone` é setado ao largar a cópia e **nunca zera**; uma textura largada e usada de novo ganha cópia nova (`KINDS[4]`, "feita de novo depois de largada") e `gone` continua `true`. Pular `gone` deixaria essa cópia fora de `by_age` para sempre: vazamento sob `VRAM Critical`, justo onde o sweep serve. **No lugar:** `Hosted::has_host` (`AtomicBool`), posto em `hosted()` ao fazer a cópia e baixado ao tirá-la (`made.take()` no regrow e no let-go), sempre sob o lock de `made`, lido sem lock. É só pré-filtro: as checagens sob o lock continuam. O que sai de `by_age` são as texturas "usadas uma vez, sem cópia agora", que ficavam lá em todo olhar (uma jogada tem >100 mil texturas) e custavam o lock de `HOST_WRITTEN` duas vezes cada (in_blocks e laço principal) e o `try_lock` de `made` em `clean_kept`.
2. **`clean_kept` retornar cedo: feito, com duas ressalvas.** Com `clean=false`, `clean_held` não muda nada (`candidate && ready` exigem `clean`); só produz `cold_out` (lido só por `low_batch`, que sem `low::enabled()` e sem `any_low()` retorna cedo), `pass.would` (só com `tracking()`) e os números da linha `kept` do relatório. Condição final: `!clean && !tracking() && !low::enabled() && !low::any_low()` (o `any_low` foi acrescentado: se algo ficou baixo, o plano ainda roda para devolver ao normal). **Ressalva:** 1 olhada em 64 roda inteira, para a linha `kept` não morrer; o contador `looks` dela cai 64×.
3. **`HOST_WRITTEN`/`PIECES` repetidos: feito.** (a) O laço principal não consulta mais `host_wrote` antes do lock: consulta só quando a textura vai mesmo ser largada, **dentro do lock de `made`, antes de gastar as cotas** de reciclagem/drain (ordem `made → HOST_WRITTEN` já existia em `targets_census`; a checagem fica mais perto da ação, não mais longe). (b) `in_blocks` mantém uma consulta por entrada (agora poucas). (c) `block_of` é guardado por textura de host (chave: ponteiro da textura; cópia refeita ⇒ pergunta de novo) e reaproveitado no laço principal e em `kept::returned`.

**Chave:** `VICTORY_LET_GO_FAST`, **ligada por padrão**, `=0` volta ao comportamento anterior (lida 1×, fixa por run, fora de `VICTORY_AB`). O boot loga `VICTORY_SWEEP_NO_SETTLE` e `VICTORY_LET_GO_FAST`. Validação offline: clippy (workspace + `diagnostics`/`ab`/ambos) e `cargo xtask policy` passam; **nada rodou no jogo e os testes do `victory-gpu` só rodam no PC**.

**Limite conhecido:** a Passagem 1 ainda percorre todas as texturas (>100 mil), tocando `used`/`has_host` de cada (um acerto de cache por textura). Esse custo O(todas) fica; se `LetScan` dominar no log, o próximo passo é um índice das texturas com cópia. A meta "40–210 ms → ~1–3 ms" é a expectativa do usuário, não uma medida.

**Sub-timers novos** (`seca/sub.rs`, 1 olhar por sweep, medidos inteiros): `LetPrep`, `LetScan`, `LetClean`, `LetBlocks`, `LetMain`, `LetLow` e contagens (texturas varridas, sem cópia agora, `by_age`, olhadas no laço principal, cópias largadas, `clean_kept` pulado). Linha de 1 s: `resource::let_go_idle per frame (Pacote 2.0, the fix of the 2C run)`.

**Run 2C** (build `61cc2e5`, bloco oficial, `VICTORY_PORT_GUARD=1` + `VICTORY_SWEEP_NO_SETTLE=1`, `LET_GO_FAST` ligado por padrão, **sem** `REFRESH_FRONT`, sem `VICTORY_AB`). Critério de aprovação (operacionalização **proposta**, a confirmar):

* 0 `ERROR`; nada perto da câmera preto/branco/sumindo (veículos, vegetação); boot mostra `PORT_GUARD on`, `SWEEP_NO_SETTLE on`, `LET_GO_FAST on`, `REFRESH_FRONT off`, sem WARN de `VICTORY_AB`.
* `SweepLetResource` (média por execução) de ~40 ms (picos 40–210) para **≤ ~3 ms**; as partes `LetScan/LetClean/LetBlocks/LetMain/LetLow` dizem onde o resto está; `clean_kept` pulado em ~63 de 64 olhadas; `LetNoHost` grande (é o que saiu do caminho).
* `SweepSettle`: `n` ≈ 0 e `SweepNoSettle` ≈ execuções cheias; sem bolhas de 67–662 ms no `sweep`.
* `sweep` por frame de ~11 ms para **≤ ~2 ms**; `behind` mediana abaixo da do 2B (34,8 ms) em ≥ ~8 ms e p90 ≤ ~137 ms (o do 2B); `gpu_idle` sem inflar.
* **PORT_GUARD sozinho segura a cauda?** Sim se: espera do GUARDS ≤ ~6 ms/frame (como no 2B), `update_free` e `TexTail` não piores que no 2B (+10%) e p90 de `behind` ≤ o do 2B +10%. Então `PORT_GUARD=1` entra no bloco oficial e `REFRESH_FRONT` fica fora. Se a cauda voltar (p90 acima), o 2B (`REFRESH_FRONT`) fica como candidato e se decide com um run de isolamento.
* Fechado o 2C, o Passo 2 fecha (entra o que passar) e o trabalho vai ao Passo 3 (GPU §4.2.2–§4.2.5).
