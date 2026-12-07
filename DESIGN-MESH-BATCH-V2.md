# DESIGN-MESH-BATCH-V2.md — batching do `mesh-compute-fallback` com listas auxiliares (Onda 2 / B1)

> **Data:** `2026-11-30` · `D:\victory-belobug` @ `e6c33e5` + instrumentação `diag` solta (`copystat.rs`, `host.rs`, `draw.rs`: `mesh_runs`, `note_end`, `command_key`).
> **Estado:** **IMPLEMENTADO E COMMITADO (`2026-12-02`, `c171619`)** numa forma diferente da seção 3: tudo numa lista só (as listas auxiliares `A → C → D` esgotaram a memória do kernel no ROADMAP `#113`). Aprovado no A/B do `#115` (−32 ms/frame). Histórico do desenho original abaixo.
> **Estado anterior:** DESENHO, **ENGAVETADO (2026-11-30)**: o bench sintético (`mesh_indirect/tests/bench.rs`) mostrou que o batching ideal economiza só **~11 ms/frame** (18,8 → ~7,7 ms para 2.570 passes; ~6% do frame), não os ~40–50 ms que o cronômetro do jogo sugeria (26 µs/passe no jogo contra 7,3 µs no bench: o resto é trabalho real dos programas e custo dos carimbos). Retomar só se uma medição `release` mostrar que a malha pesa bem mais. Nada disto está implementado. Sem `VICTORY_MESH_BATCH` no binário.

## 1. Por que (medido, `diário #47/#48`)

- `indirect_mesh_fallback` roda **~2.570 passes/frame**; **95% deles em sequências ininterruptas de ≥32** (13 sequências/frame, ~190 passes e ~12 pipelines cada). O que encerra a sequência: fim da lista (~10/frame), `draw`, `indirect kind`, `mesh` direto, `dispatch`, `alias copy` (1–3/frame cada).
- Custo: **~66 ms de 180 ms** de GPU por comando (~37%): `as compute` 16,6 µs + `drawn` 8,9 µs por passe, com só ~7 grupos por passe → **custo fixo por passe** (convert 1 thread + 3 drains de barreira + 2 `ExecuteIndirect`), não vazão.
- Hoje cada passe faz: `convert` (Dispatch 1×1×1) → barreira `commands UAV→ARG` → EI compute → barreira `data UAV→read` → EI draw → barreira de volta (`data`+`commands`) → `recycle`. Ordem fixa `c1 d1 c2 d2 …`: o `recycle` e o estado único de cada chunk impedem qualquer sobreposição.

## 2. O que a documentação e o código descartam (não repetir)

| Ideia | Por que não |
|---|---|
| **Bundle** para o draw | `ExecuteIndirect` em bundle exige `CountBuffer` nulo **e assinatura com UMA operação** (sem troca de raiz). A nossa assinatura de draw troca a SRV `t0` por comando. Bundle também não aceita `ResourceBarrier`/`OMSetRenderTargets`/viewports. |
| Adiar `bind_as` (snapshot) | `bind_as` lê raiz, root views e descritores do título **na hora da chamada** (e escreve slots de heap do host, `memory::ready`, barreiras de textura). Não há snapshot barato. |
| Ping-pong de 2 chunks por lista | dobra os ~16 MiB/lista (com ~48 listas no ar = centenas de MiB) e anula o ganho de VRAM do Commit 3. |
| Barreiras *Enhanced* / aliasing de placed resources | API/driver não garantido na RDNA1; aliasing de buffer sem conteúdo definido. |
| Só juntar barreiras (`VICTORY_JOIN_BARRIERS`) | as 3 barreiras por passe são dependências reais (RAW/WAR do mesmo chunk). |

## 3. Arquitetura: **gravar eager em listas auxiliares, executar reordenado**

Durante uma sequência de passes, cada passe **grava na hora** (o `bind_as` continua no instante da chamada, com os descritores íntegros), mas em **3 listas host** diferentes que rodam em ordem `A → AuxC → AuxD`:

```
A    (a lista principal do título até aqui): clamp + convert de cada passe (nada de textura/estado do título)
AuxC (compute):  bind compute + EI compute de cada passe          ← bind_as(compute) eager
AuxD (draw):     bind graphics + EI draw de cada passe            ← prepare_from(..., first=1) eager
```

Barreiras **por lote de K passes** (não por passe), nos limites das listas:
1. fim de A: `commands UAV→INDIRECT_ARGUMENT`;
2. fim de AuxC: `data UAV→NON_PIXEL_SHADER_RESOURCE|INDEX_BUFFER`;
3. fim de AuxD: `data read→UAV` e `commands ARG→UAV` (protocolo atual: o chunk "descansa" em UAV; decai a COMMON no fim do `ExecuteCommandLists`, como hoje).

Ganho esperado: de `3K` barreiras + `2K` EI + `K` converts para `~4` barreiras + `2K` EI + `K` converts por lote. Convert sem barreira entre passes (regiões disjuntas).

### 3.1 Dados do lote (bump na GPU) — "convert v2"
- Hoje cada passe reserva o chunk inteiro (`VICTORY_MESH_INDIRECT_MB`=16 MiB, pior caso). Com K passes por lote, **o chunk é compartilhado e alocado por bump na GPU**: o `convert` lê/escreve um contador de **bytes usados** (palavra nova nas `notes` da lista) e cada passe grava seu `V|I|P` em regiões **contíguas por passe** (alinhadas em 256). `reset` do contador no 1º passe do lote (`plan[...] = 1`).
- Como `t1`/`t2`/IB deixam de ser "início de região" fixos, **a assinatura de draw passa a trazer por comando**: `SRV t0, SRV t1, SRV t2, [IBV], Draw` (draw indexado: IBV no início da região de índices, `StartIndex=0`, `BaseVertex=0`; expandido: `StartVertex=0`, sem IBV). A de compute continua `UAV u0,u1,u2 + Dispatch`.
- Estouro do chunk: grupos que não cabem são descartados e **contados** (word 6 das notes, já existente). `K` é limitado (`VICTORY_MESH_BATCH=<K>`, padrão 8 na 1ª versão; `capacity` do layout mais pesado ≈ 460 grupos; máx medido 299 grupos/dispatch, média ~7/passe). Ajustar K pelo contador de descartes.

### 3.2 Estado por lista (a parte difícil)
- `State` guarda caches do que está ligado **na lista que está sendo gravada**: `host_pipeline`, `host_roots[2]`, `host_heaps`, `host_heaps_set`, `host_targets`. Com 3 listas, esses campos viram um `HostCache` **por lista** (troca ao alternar: `swap_cache`). Cada lista auxiliar nasce com `State::replay(host)` (já existe: religa topologia, RTs, viewports, scissors, blend, stencil, depth bounds e zera os caches), exatamente como o `cut` por espera de valor de memória.
- `HostList` (texturas assumidas, twins, `keep`, scratch, épocas, `deferred`) é **uma por lista auxiliar**: cada uma é internamente consistente e o *prelude* de submissão transiciona as texturas entre listas na ordem de execução (mecanismo de `Part`, já em produção).
- Os chunks (`MeshScratch`) ficam com a lista que continua gravando e são **movidos** para a lista de continuação (`C`) no flush (flag `first` preservada); A/AuxC/AuxD os mantêm vivos por `keep`.

### 3.3 Partes e submissão
- Hoje partes (`List.earlier: Vec<Part>`) só são consumidas em `queue::submit_cut`/`detach_parts` (modo `cuts`). `list::detach` e `host.execute(&now)` **ignoram `earlier`**. Antes de usar partes para o lote: `detach`, `execute`, `execute_late`, `tables_done`/`release_tables`, `reset` e o relay precisam tratar `earlier` **sem esperas** (partes sem `waits` entram na mesma entrada/`ExecuteCommandLists`).
- Flush do lote (em `list.rs`, onde há `&mut List`): fechar A, AuxC, AuxD; empurrar `Part{A}`, `Part{AuxC}`, `Part{AuxD}`; nova lista `C = fresh_list()` + `State::replay(C)`; mover `MeshScratch`.

### 3.4 Regras de flush (qualquer outro uso da lista fecha o lote)
- Gancho central: `list::host_list()` (e `with_state` de qualquer caminho que **não** seja o do passe de malha) faz `flush_batch` antes de devolver a lista. Só o `execute_indirect`→`indirect_mesh_fallback` usa o acessor "do lote".
- Também fecham: passe com pipeline diferente em **RT/DSV/viewport/scissor/blend/stencil** (estado dinâmico que as listas auxiliares receberam por `replay`), lote cheio (K), `reset`/`close`/submissão, e **elegibilidade** abaixo.

### 3.5 Elegibilidade (reordenar `c1 d1 c2 d2` → `c1 c2 d1 d2` é seguro?)
Só entra no lote o passe cujo pipeline:
- **não escreve** buffers/UAVs no estágio de malha nem no de pixel (`t.stores == false` nos dois) — senão `d_j` poderia produzir o que `c_k` (k>j) lê, ou `c_k` produzir o que `d_j` (j<k) lê;
- não lê como textura (SRV de compute) nenhum dos alvos de render/profundidade atuais;
- está sem `VICTORY_MESH_TEST=2` (scissor de teste) nem `diagnostics` com `skipped`.
O que não for elegível roda como hoje (flush antes).

## 4. Etapas (cada uma commitável e validável offline; a flag mantém o padrão igual a hoje)

1. **Convert v2 + assinatura de draw por comando, K=1** (comportamento igual ao atual): `mesh_indirect.rs` (HLSL, `plan`, `Regions`), `signature` (draw 64/40 bytes), `draw.rs` (sem `SetGraphicsRootShaderResourceView(t1,t2)`/IB fixos), testes em WARP (`mesh_indirect/tests.rs`). **Gate: saída idêntica à de hoje.**
2. **Partes sem espera na submissão comum** (`detach`/`execute`/`execute_late`/`tables_done`/`reset`/relay): teste com lista cortada artificialmente (sem mudar o jogo).
3. **`HostCache` por lista + lote K>1** atrás de `VICTORY_MESH_BATCH` (off): `State::swap_cache`, aux lists, flush central, elegibilidade, contadores (`batched passes`, `flushes by cause`, `dropped groups`).
4. **Medição:** `diag` com `VICTORY_GPU_TIMING=1` (a linha de sequências e `between commands` já existem) + `release` com `RELAY=2`; critério: `indirect mesh as compute`/`drawn` por passe de 26 µs → ≤10 µs e fps do barco > 3,8–4,0.

## 5. Riscos
- **Corretude gráfica** (ordem/estado) não se valida offline além do WARP; o replay (`docs/replay.md`) grava a saída D3D12 do host e **não** valida código novo de gravação em `draw.rs`.
- Partes na submissão comum nunca foram usadas fora do modo `cuts`.
- `K` grande sem contador de descartes pode sumir geometria; começar com K=8 e olhar `dropped`.
- Texturas lidas por compute e escritas por draw no mesmo lote (inversão de ordem): coberto só por elegibilidade conservadora.
