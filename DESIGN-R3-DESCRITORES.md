# DESIGN-R3-DESCRITORES.md — descritores sem cópia por lista

> **Data:** `2026-12-03` · **Estado:** desenho + contadores R3-0 implementados (#133, offline, não commitado, junto do B0.1). Base: árvore #131.
> **Fontes:** [PLANO-REFATORACAO-ESTRUTURAL.md](PLANO-REFATORACAO-ESTRUTURAL.md) §5 (#130), [estrutural/raio-x-cpu.md](estrutural/raio-x-cpu.md) §2 e R3, run #132 (`run-belobug-b0b1-release.log`), leitura de `descriptor.rs` (`Heap::host`, `mirror`, `sync_heaps`), `descriptor/host.rs` (`HostHeap::mirror`, `make_listed`, `copy_from`/`copy_to`, `dynamic`, `constant_twinned`), `draw.rs` (`tables`, `table_entry`, `needs_snapshot`), `port_cbv.rs`. *est.* = sem medição.

## 0. Resumo

O shader traduzido já é *bindless* (SM 6.6 `ResourceDescriptorHeap[i]`, `i` = o índice do console) e a heap host espelha a do título slot a slot. O volume de cópias vem quase todo de **tabelas "frescas"**: toda tabela que tem um CBV é refeita, **por lista**, em slots dinâmicos (`draw.rs` `tables`), porque o D3D12 quer CBV em 256 bytes e o console aceita 16. Com `VICTORY_PORT_CBV=1` (bloco base) isso deixou de ser necessário para **88 %** das CBVs de tabela (6,3–6,6 mil/frame lidas in place no #132, ~0,9 mil copiadas), mas a tabela inteira continua sendo refeita.

Números do #130/#132 (mundo, por frame): **~150 mil** `CopyDescriptorsSimple(1)` de views da lista (`copy_from`, tabelas frescas), **~87 mil** de views criadas (`copy_to`), **~20 mil** tabelas dinâmicas de ~120 mil slots; `sync_heaps`: 339 páginas mudadas, 694 mil slots olhados, 4 mil espelhados, **38 mil slots de tabelas deixados para os draws**, 16,6 ms de thread (3,8 ms esperados no submit).

## 1. Pacotes

| Pacote | O que é | Risco | Ganho *est.* |
|---|---|---|---|
| **R3-0** | contadores: tabelas frescas por motivo (`placar fresh tables`) — **implementado** | nenhum | decide R3-1 |
| **R3-1** | tabela com todas as CBVs in place usa **os slots do próprio título** (sem tabela fresca) | médio | −60 a −120 mil cópias/frame, −metade das tabelas dinâmicas |
| **R3-2** | cópias em lote: uma `CopyDescriptors` por tabela fresca (faixas) e por página no `sync_heaps` | baixo | CPU: −30 a −50 % do custo de cada cópia restante |
| **R3-3** | arena estável de views + indireção no shader (o R3 original do raio-X) | alto | só se R3-1/2 deixarem > 5 ms de cadeia |

### R3-0 — contadores (no run do B0.1)

`draw.rs` `tables`, no ponto onde a tabela fresca é feita: motivo `Span` (passa do fim da heap do título, sem CBV), `InPlace` (tem CBV e **todas** foram dadas in place pelo `PORT_CBV`: os slots do título bastariam), `Copied` (alguma CBV copiada). Linha `placar fresh tables per frame (R3)`: tabelas e slots por motivo.
**Gate R3-0 → R3-1:** `InPlace` ≥ 50 % dos slots das tabelas frescas.

### R3-1 — tabelas com CBV in place nos slots do título (`VICTORY_TABLES_IN_PLACE=1`, padrão 0)

> **Implementado (#135, offline, não commitado, sobre #133):** `victory-gpu/src/draw/title_tables.rs` (novo: `on`, `every_constant_in_place`, `from_title`) + gancho em `draw.rs` `tables` (depois da chave da tabela; cache por lista `title_tables`, limpo em `tables_done`) + motivo `Fresh::Title` no placar (`… slots read through the title's own slots (R3-1)`). Liga só com `PORT_CBV` in place; alternável por `VICTORY_AB=<s>,VICTORY_TABLES_IN_PLACE` no `release --features ab`. Diferença do desenho: tabela > 64 slots espelha só o que o shader nomeia, escolhe por índice ou é CBV (o resto fica com o `sync_heaps`/fila de texturas, como no caminho direto) — marcar `slot_tabled` sem espelhar deixaria o slot velho. Testes: puro `a_table_is_the_titles_only_if_every_constant_buffer_is_in_place_on_16_bytes`; host (GPU real) `a_title_slots_constant_buffer_in_place_has_a_raw_twin_of_its_bytes` (gêmeo raw do slot do título em `raw + index`; hoje `0` por frame em produção). O teste WARP de draw ponta a ponta não foi feito (exigiria heap/vistas/shadows globais); o run A/B cobre.

- Em `tables`, um grupo com `has_cbv` deixa de ser `needs_snapshot` quando **toda CBV da tabela** está em memória in place (`shadow::find(..).in_place()` e `raw_ok`). A decisão é cacheada pela mesma chave da tabela fresca `(tabela, n, RecordHash)`, por lista.
- O grupo vai pelo caminho direto (`table_entry`), mas para **as `n` entradas** (não só as usadas: o shader pode indexar a tabela): `host.mirror(título + k, handle, true)`, que já faz o gêmeo raw da CBV in place (`constant_twinned`). O `mirror` tem o atalho `quick` (registro igual → nada): uma tabela reusada em várias listas é feita **uma vez**, não uma por lista.
- Os slots dessas tabelas continuam marcados `slot_tabled` (o `sync_heaps` os deixa para o draw), como hoje.
- **Premissa (a mesma do `PORT_CBV` e do port 1):** o que a placa lê de uma CBV é o que o título escreveu antes de submeter; e o título não reescreve um registro de tabela entre gravar o draw e a GPU rodá-lo (as tabelas não-CBV já vivem com isso).
- **Teste offline:** WARP no molde de `port_cbv`: tabela com 2 CBVs in place + 1 SRV, indexada por constante; o draw lê os bytes do título pelos slots do título; registro trocado entre duas listas → segunda lista lê o novo.
- **Sucesso:** `copy_from` −50 % ou mais, tabelas dinâmicas −40 %, `bind: tables`/preparo ↓, fps p50 ≥ base, visual igual, 0 ERROR.

### R3-2 — cópias em lote

- Tabela fresca: em vez de `n` × `CopyDescriptorsSimple(1)` (`copy_from` por slot), juntar as origens da lista numa `CopyDescriptors(1 destino de n, n origens de 1)` por tabela.
- `sync_heaps`: espelhos da mesma página num lote só.
- Teste: puro (montagem das faixas) + WARP (tabela de 64 slots copiada em lote = slot a slot).

### R3-3 — arena estável + indireção (só se necessário)

Como no raio-X: cada `View` vive num slot host criado uma vez; o shader lê `[tag, i, geração]` da heap do título por SRV raw e indexa a arena. Exige `TRANSLATOR_VERSION` +1, cache de shaders refeito (risco ERR-030 a frio) e uma carga escalar a mais em shaders já com spill (gfx1010). Não entra antes de R3-1/R3-2 medidos.

## 2. Run

**Run 2 = B0.1 + R3-0** (só contagem, `VICTORY_PLACAR=1`; `ALLOC_RING` desligado), cidade, pilotando. Lê: `placar vmem recent pool windows` (decide se o B3 morre) e `placar fresh tables` (decide R3-1).

## 3. Resultado do run 2 (#134, `2026-12-03`)

- **Gate R3-0 → R3-1 aprovado:** no mundo (n=208, p50 por frame) as tabelas frescas são `15,1 mil` `InPlace` (`94,7 mil` slots) + `846` `Copied` (`~19 mil` slots) + `0` `Span` → **`InPlace` = `83 %` dos slots** (min `73 %`).
- Teto *est.* do R3-1: `copy_from` `163 mil` → ~`68 mil` (−58 %), tabelas dinâmicas `22,2 mil` → ~`7 mil` (−68 %); o atalho `quick` do `mirror` só melhora isso (tabela repetida entre listas feita uma vez).
- As `Copied` (`~19 mil` slots, ~`22` slots por tabela) ficam para o R3-2 (cópia em lote).

## 4. Resultado do run 3 — R3-1 A/B (#136, `2026-12-03`)

- **Reprovado.** Ligado, `copy_from` cai 84 % e as tabelas dinâmicas 61 %, mas os descritores **criados** (`copy_to`) sobem de `96,6 mil` para `235,9 mil` por frame: o total de cópias sobe 9 % e cada criação é mais cara que a cópia de uma vista já feita da lista.
- **Por quê:** o título escreve registros novos nos slots das tabelas a cada frame (anel): o atalho `quick` do `mirror` quase não acerta (gêmeos raw de CBV em slots do título: `317 → 16,6 mil`/frame). A tabela fresca não era cópia redundante entre listas; era a tradução de um registro novo, feita do jeito mais barato (cópia de vista cacheada por gravação, `make_listed`).
- **Frame:** pareado contra as fases vizinhas desligadas, mediana `+7,5 %` a `+13 %` (pior); não pareado, igual. `VICTORY_TABLES_IN_PLACE` fica 0.
- **O que sobra do R3:** só o R3-2 (cópias em lote por tabela fresca, `CopyDescriptors` de faixas), que reduz chamadas mas não volume; ganho *est.* pequeno e não medido. O R3-3 (arena + indireção) também esbarra no registro novo por frame.

## 5. Teto do R3-2 medido (microbench, `2026-12-03`)

Teste ignorado `descriptor::host::tests::r3_2_copies_one_by_one_and_by_table` (`cargo test --release -p victory-gpu --lib -- --ignored --nocapture r3_2`), na RX 5600 XT, com o volume do run 3 (`139.200` slots em `17.400` tabelas de 8, origens espalhadas): **um a um `0,95 ms` (7 ns/slot); em lote por tabela `0,94 ms` (7 ns/slot)**; criar a vista no slot `7,96 ms` (57 ns cada). **R3-2 = ganho zero**: a cópia de descritor custa ~1 ms de thread por frame no total. O custo de `bind: tables` (~15 µs/chamada, #63/#69) está na nossa lógica em volta (lookups, locks, `readable`, refresh), não na API de cópia. Também explica o R3-1: +139 mil criações × 57 ns ≈ +8 ms de thread/frame só de API. **Frente R3 encerrada.**
