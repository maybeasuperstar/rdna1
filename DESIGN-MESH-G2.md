# DESIGN-MESH-G2.md — G2: o `mesh-compute-fallback` mais barato (desenho)

> **Data:** `2026-11-30` · `D:\victory-belobug` @ `85820a9` (dot4 float; tradutor v7) · **Estado: ENCERRADO (`2026-11-30`, decisão do usuário após a Fase 0, ROADMAP #88–#89): teto ~+3% de fps no `release`. Só a Fase 0 (instrumentação `diag`) foi implementada; ver §9.**
> Substitui o raciocínio de [DESIGN-MESH-BATCH-V2.md](DESIGN-MESH-BATCH-V2.md) (que continua valendo para a arquitetura de listas auxiliares, §5) e o item G2 de [PLANO-GPU-FPS.md](PLANO-GPU-FPS.md) §7. O pacote de diagnóstico que o V2 usava (bench `mesh_indirect/tests/bench.rs`) está em `patches/mesh-batch-bench.rs.txt`.

## 1. O que está em jogo

HD, `release` @ `85820a9`, barco: frame ~171 ms = preparo ~44 + **GPU ~80** + cópia de volta ~20 + resto. Do que a GPU gasta, o fallback de malha é **~25% (~20 ms)**; o compute do título ~59%.

| O que | Número | Fonte |
|---|---|---|
| Passes de malha por frame | ~2.570 (1080p); **95% em sequências ininterruptas ≥ 32**, 13 sequências/frame, ~12 pipelines cada | diário #47/#48 |
| Custo por passe, no jogo | `as compute` 16,6 µs + `drawn` 8,9 µs ≈ **26 µs** | #47 |
| Tamanho de um passe | ~4–7 grupos (36 CUs: ~80% da placa parada durante o passe) | #50 |
| Pular a malha inteira | −70 ms de GPU em 1080p | #50 |
| Custo fixo por passe, bench sintético | 7,3 µs (3 barreiras + 2 `ExecuteIndirect` + convert); em lote ideal 3,0 µs | bench do V2 |

Conta: 26 µs reais − 7,3 µs fixos ≈ **19 µs por passe são o trabalho real** (programa da malha como compute + VS/IA/raster dos draws). O V2 contou só o custo fixo (≤ ~11 ms de ganho) e foi engavetado. **O que ele não contou é a sobreposição:** passes de 4–7 grupos são limitados por latência, e hoje cada um espera o anterior por causa das barreiras.

## 2. Como um passe é hoje (`draw.rs::indirect_mesh_fallback`, 5 comandos e ~4–5 barreiras)

```
clamp (indirect::bound, 64 threads)  → estado ARGUMENTS (sem barreira própria)
convert (1 thread, 1 Dispatch)       → barreira commands UAV→INDIRECT_ARGUMENT
EI compute (bind_as + 1 ExecuteIndirect) → barreira data UAV→SRV|IB
EI draw (prepare_from + 1 ExecuteIndirect) → barreira volta (data + commands → UAV)
recycle
```

Restrições duras (não relitigar):
1. Um buffer não está em UAV e em SRV/IB ao mesmo tempo: por isso o `data` muda de estado a cada passe.
2. `bind_as` lê o estado mutável do título **na hora da chamada**: gravar compute/draw *adiado* é impossível. Só dá para gravar **na hora** em outra lista (V2) ou na mesma, em ordem.
3. Bundles não servem (assinatura de draw troca a SRV `t0` por comando; sem barreiras).
4. Uma barreira de transição na AMD espera o que veio antes na fila: o custo não é "do recurso".

## 3. Três tipos de custo, três alavancas

| Parte | Hipótese | Alavanca | Ganho possível | Esforço / risco |
|---|---|---|---|---|
| **H1 custo fixo** (~7 µs/passe) | drenos de barreira + 2 EI + convert de 1 thread | **A1** fundir clamp+convert num passe só; **A2** `expanded`: o draw lê `data` como UAV (sem trocar de estado) | ~25–40% do fixo: ~5–7 ms (1080p) | baixo/médio: só `indirect.rs`/`mesh_indirect.rs`/assinaturas |
| **H2 latência** (~10–15 µs/passe) | passes pequenos em série | **B** lote de K passes: converts, barreira, K computes, barreira, K draws (listas auxiliares eager, V2 §3) | até ~11 ms (fixo) **+** sobreposição dos computes (não medido; teto teórico ~4–5× na parte compute) | alto: `State` por lista, partes sem espera na submissão, flush central |
| **H3 trabalho do draw** (~9 µs/passe) | `DrawInstanced(3 × max_primitives × g)`: os triângulos descartados passam pelo VS/IA | **C1** compactação (`InterlockedAdd` no `IndexCountPerInstance`); **C2** layout compacto (`sum(el.cols)` em vez de `4·len`) + `rawBufferLoad` vetorizado no `mesh_vs` | desconhecido: depende da fração de primitivos descartados | médio/alto: `emit/mesh_vs.rs`, tradutor v8 |

Nada acima tem ganho **medido** no jogo; a tabela é o teto de cada hipótese, não promessa.

## 4. Fase 0 — medir antes de construir (1 run `diag`, ~10 min do barco)

O V2 foi engavetado por um bench de brinquedo. Antes de escolher entre A/B/C é preciso saber **onde estão os ~26 µs**. Pacote de instrumentação (só `diag`, atrás de `VICTORY_GPU_TIMING=1`, sem mudar o `release`):

1. **Carimbo por estágio** dentro do passe: clamp, convert, barreira 1, EI compute, barreira 2, EI draw, barreira de volta (`note_end` já existe; falta pôr notas entre os estágios). Saída: µs por estágio por passe, mediana.
2. **Contador de primitivos ativos × `max_primitives·g`** (o `convert` ou um passe de diag conta os que o programa de malha realmente emitiu): dá a fração que a compactação (C1) poderia cortar.
3. **VS/IA × raster:** rodar uma vez com `VICTORY_MESH_TEST=scissor` (existe: cada draw rasteriza 1 pixel) para separar o custo de geometria do de fragmento.
4. **Ocupação:** grupos por passe (média, p90) e pipelines distintos por sequência (a linha `uninterrupted runs` já existe).

**Critério de decisão (com os números do run):**
- fixo (barreiras + convert + clamp) ≥ 8 ms/frame → fazer **A** antes de tudo;
- `as compute` menos o fixo ≥ 10 ms/frame e sequências ≥ 32 → **B** vale o custo;
- ≥ 40% dos primitivos descartados e `drawn` ≥ 8 ms/frame → **C1**;
- nenhum passa → encerrar G2 (a malha não tem mais folga barata).

## 5. Esboço técnico por alavanca (só o que decide a ordem)

**A1 — fundir clamp+convert** (`indirect.rs::bound` + `mesh_indirect.rs`): hoje o convert lê os registros que o clamp acabou de escrever. Um único shader (64 threads por registro, soma de prefixo dos grupos para os endereços `u0–u2`/`t0`/draw, orçamento da lista) escreve direto os dois buffers de comandos. Tira 1 Dispatch e 1–2 barreiras por passe. Cuidado: a regra de orçamento do clamp (`BUDGET`, `MOST_DRAW`, janelas à frente) tem de sair idêntica; testar em WARP contra a saída de hoje.

**A2 — draw lê `data` como UAV** (`expanded` apenas: sem IB): o draw já lê `t1`/`t2` por SRV de raiz; passa a ler por UAV de raiz visível ao VS, e o `data` nunca sai de UAV (só uma barreira UAV entre o compute e o draw, sem transição). Só vale se H1 for grande; precisa conferir quantos pipelines são `expanded` (`f.expanded`).

**B — lote com listas auxiliares:** o desenho do V2 (§3 a §5) segue de pé: gravação eager em `AuxC`/`AuxD`, bump na GPU no `convert`, `HostCache` por lista, partes sem espera na submissão. Duas mudanças de prioridade a partir do que o V2 não via:
- fazer **antes** a etapa 1 do V2 (convert v2 com bump + assinatura de draw por comando, K=1, saída idêntica) — ela já serve a A1;
- a elegibilidade conservadora (pipelines sem stores, sem RT lido) fica como no V2; medir quantos passes ela exclui antes de implementar.

**C1/C2:** só depois da Fase 0; mexem no tradutor (`TRANSLATOR_VERSION=8`) e exigem `victory.exe shaders` antes do run.

## 6. Ordem proposta

1. **Fase 0** (instrumentação + 1 run) → decide.
2. **A1 (+A2 se couber)** — menor risco, valida o convert v2.
3. **B** só se a Fase 0 mostrar latência ≥ 10 ms/frame.
4. **C** só se a Fase 0 mostrar primitivos descartados em quantidade.

Cada passo atrás de uma chave que desliga (`VICTORY_MESH_FUSE=0`, `VICTORY_MESH_BATCH=0`), commit separado, `cargo test -p victory-gpu` em série com WARP, e um run `release` por pacote pronto (barco pilotado).

## 7. Riscos e o que NÃO se valida offline

- **Corretude gráfica** (ordem, estado, geometria sumindo): WARP cobre a saída dos passes, não o jogo. Precisa do seu olho no run e do contador de grupos descartados (`dropped`) no log.
- O replay não roda nesta GPU (ROADMAP #60): não dá para comparar frames offline.
- Mudanças em `list.rs`/partes (B) mexem na submissão do relay (`RELAY=2`): é a área do ERR-033 (queda ~280 s). Qualquer queda nova precisa ser comparada com o run base antes de culpar a mudança.
- Lição da frente CPU: ganho de GPU só vale se estiver na cadeia crítica; decidir no `release`, não no `diag`.

## 8. Fase 0 implementada (`2026-11-30`, ROADMAP #87; só `diag`, não commitada)

- **Itens 1 e 2 do §4 feitos:** `VICTORY_MESH_STAGES=1` (carimbo por estágio; precisa de `VICTORY_GPU_TIMING=1`) e `VICTORY_MESH_LIVE=1` (primitivos vivos × slots desenhados).
- **Item 3 (`MESH_TEST=scissor`) fica fora deste run** (seria um 2º run; só vale se `drawn` sair grande).
- **Item 4:** a linha `uninterrupted runs` continua (as notas de estágio não quebram as sequências).
- **Limite de método:** os carimbos medem cada estágio em série; a sobreposição que o B daria não aparece aqui.

**Linhas a ler no log:** `indirect mesh passes by stage` (ms/frame e µs/passe; fixo, binds, as compute, drawn), `indirect mesh primitives per frame (VICTORY_MESH_LIVE)`, `indirect mesh passes in uninterrupted runs`, `the card's time by command … by first word`.

**Critério (do §4), em HD:** fixo ≥ 8 ms/frame → A; `as compute` − fixo ≥ 10 ms/frame com sequências ≥ 32 → B; vivos ≤ 60% dos slots e `drawn` ≥ 8 ms/frame → C1; nenhum → encerrar o G2. Como o timing infla, comparar proporções com a GPU total do mesmo run.

## 9. Resultado da Fase 0 (`2026-11-30`, ROADMAP #88)

| Parte | Timing run (ms/frame) | µs/passe | Estimativa `release` |
|---|---|---|---|
| Fixo (convert + 3 barreiras; clamp em lote, fora do passe) | 1,3 | ~0,6 | < 1 ms |
| `as compute` | 32,9 | 14,8 | ~11 ms |
| `drawn` | 18,4 | ~8,3 | ~6 ms |
| (`live count`, só diag) | 18,6 | 6–8 | — |

Primitivos vivos: **51,7%** dos slots desenhados. Passes: 2.200–3.300/frame, 96% em sequências ≥ 32.

**Decisão pelo §4:** A descartada (sem custo fixo). B e C1 passam no papel, mas juntas valem ~−5–8 ms de GPU no `release` ≈ +3% de fps, dentro do ruído de rota. B tem o maior risco (listas auxiliares, área do relay/ERR-033); C1 exige tradutor v8 + compactação atômica.

**Encerrado (`2026-11-30`, decisão do usuário):** A, B e C não serão implementadas. A instrumentação da Fase 0 (`VICTORY_MESH_STAGES`, `VICTORY_MESH_LIVE`) fica na árvore só no `diag`, sem commit, para reuso. Reabrir só se a malha passar a pesar bem mais no `release` (ex.: outra cena com muito mais passes) ou se a GPU virar o gargalo único.
