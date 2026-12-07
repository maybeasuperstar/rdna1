> **ARQUIVO MORTO da Fase 1 (encerrada em `2026-12-04`).** Conclusões, invariantes e estacionados estão em [FASE1-ACHADOS.md](../../FASE1-ACHADOS.md); este arquivo só guarda o detalhe. Seções citadas como "§N" referem-se a este arquivo ou aos irmãos nesta pasta.

# Histórico, Censo, RGA e Evidências — Detector de Leitura por Índice (`SLOT_READS`)

> **Documento vivo de referência:** [DESIGN-DETECTOR-LEITURA.md](DESIGN-DETECTOR-LEITURA.md) (contrato ativo, invariantes, regras de PS/cache/host e checklist).
> Este arquivo preserva **verbatim** os levantamentos históricos, tabelas de censo (3.087 programas), medições de RGA, comparação 2A.3 × 2A.4, desvios do rascunho e notas de investigação extraídos de `DESIGN-DETECTOR-LEITURA.md` (`2026-12-04`, base `D:\victory-belobug` `rdna1` @ `23b970f`).

---

## §1. O que o código atual já tem (verificado em `23b970f`)

| Fato | Onde | Uso neste desenho |
|---|---|---|
| Todo descritor lido pelo shader (tabela, heap por índice, lane) vira **`createHandleFromHeap(index)`** num único funil | `emit/shader.rs:561` `heap_handle_at`, chamado por `handle()` em `emit/lower.rs:7944–8042` | ponto de inserção do store |
| O índice é calculado no próprio shader: `(base + offset + soffset) >> 5` (`>> 4` para sampler) | `lower.rs:8432` `heap_index` (uniforme: `Loaded`/`Phi`/`Select`), `lower.rs:8328` `lane_heap_index` (por lane: `Fetched`/`Lanes`/`LanePhi`) | o valor a gravar |
| O que a CPU já enxerga é leitura **por tabela** (`RootType::Table`); o que ela não enxerga é `RootType::ResourceHeap` | `lower.rs:8437` (`heap_index` aceita as duas), `lower.rs:8069` (`raw_twin` já distingue `picked`) | modo 1 instrumenta só `ResourceHeap`; modo 2 também `Table` |
| Há **root UAV nosso**, lido pela CPU depois: `SLOT_FAULTS` (`u253`, espaço 1) | declarado em `shader.rs:71`; store em `lower.rs:3634–3652`; "ours" em `pipeline/host.rs:678`; bind em `draw.rs:2160–2175`; leitura em `memory.rs:683` | molde exato do `SLOT_READS` |
| O `SLOT_FAULTS` **não tem bounds check do hardware**; ele limita no shader: `place = (page % (MEMORY_FAULTS−1)) + 1`, dword 0 é sumidouro, e o store vai num ramo protegido (`begin_guarded`) | `lower.rs:3633–3652` | o `SLOT_READS` limita igual (§2.3) |
| Root signature: nenhuma checagem de 64 DWORDs no nosso código; `root_signature()` só loga `root signature: …` e devolve `Err` | `pipeline/host.rs:1483–1527`; aviso em `draw.rs:2043` e `lower.rs:3264` (o builder de RT já quase estoura) | §2.2 |
| Constantes de root de um estágio = `user_data_dwords()` **arredondado a múltiplo de 4** | `emit/mod.rs:374–382` | por isso o modo "época em root constant" custa até +4 DWORDs por estágio (§2.2) |
| Heap de views: `2^22` slots, título `[0,count)`, dinâmicos até o slot nulo `2^21−1`, gêmeos raw em `2^21+i`; tabela lateral por slot já existe (`strides`, 24 MiB, upload, root SRV `SLOT_STRIDES`) | `descriptor/host.rs:1593–1597, 1752, 1785–1799`; `draw.rs:2098, 2406` `heap_buffers` | índice do título = slot do heap (identidade); `heap_buffers(list)` acha o `HostHeap` da lista |
| CPU já guarda por slot "última leitura por tabela" em décimos de segundo (`tabled`, `tabled_read_at`, `slot_read`) e a classe por textura (`classify`) | `descriptor/host.rs:1830–1835, 2908`; `vram/kept.rs:88–190` | o detector é um 2º carimbo **no mesmo formato** (`gpu_read_at`), comparável 1:1 |
| Limpeza do `kept` já existe, atrás de `VICTORY_KEPT_CLEAN=1`: candidatas → `clean_slots` (neutro escrito antes, `clear_twin`, `keep` → `retire_resource`, cópia do host só sai com `references==1`) → `CLEANED_EPOCH` → reativação por `Made::set` | `descriptor/host.rs:2383–2513`, `583`; `resource.rs:2194` `let_go_idle` | o consumidor da etapa 3; só muda a **regra de candidata** |
| Fila de espera de texturas: `TextureQueue` com ordem "já olhadas primeiro, depois nova/velha alternando" | `descriptor/host.rs:1067–1205` (`all_due`, `in_order`) | o consumidor da etapa 2: uma classe nova na frente |
| GPU→CPU por lista que aterrissou: `deferred().backs` + `read_backs(list)` no relay | `host.rs:4200` | modelo do readback do bitmap |

**A confirmar na implementação (não li até o fim):** (i) que `RootType::ResourceHeap` é de fato o caso de "índice vindo de dado" nas 10.186 texturas; o modo 2 existe justamente para provar isso com números; (ii) que `begin_guarded` pode ser aberto no meio de `handle()` sem quebrar o cache `self.handles` (a chave usa `self.cur`, que muda depois do ramo); (iii) `tabled_out()` ligado durante a observação (sem ele `slot_read` não carimba e o recall não existe).

---

## §3.1 Os buffers e §3.2 Ciclo de readback (rascunho original — ver §12 para o estado `UNORDERED_ACCESS` adotado no host)

### §3.1 Os buffers

| Objeto | Tamanho | Onde | Contabilidade |
|---|---|---|---|
| bitmap UAV por **heap de views** (`HostHeap` não-sampler; hoje 2) | `READS_COUNT × 4` = **8 MiB** cada → **16 MiB** | DEFAULT, `ALLOW_UNORDERED_ACCESS`, zerado na criação, estado inicial `COMMON`; **volta a `COMMON` a cada `ExecuteCommandLists`** (disciplina do código: os shaders escrevem por promoção implícita de buffer, sem barreira nossa) | `ledger::Scratch` (~0,3 % do budget de 5,1 GB) |
| readback por heap | `count × 4` (heap 1 ≈ 5,0 MB, heap 2 ≈ 0,67 MB) | READBACK (RAM do PC, ~5,7 MB) | RAM, não VRAM |
| fonte de zeros, uma só | `max(count) × 4` ≈ 5 MB | UPLOAD, zerada uma vez | RAM |
| `gpu_read_at` por slot | `count × 4` B (= `tabled_read_at`) | RAM da CPU, `AtomicU32` em décimos de segundo (`coarse_tenths`) | RAM (~5,7 MB) |

Total extra: **16 MiB de VRAM e ~17 MB de RAM** (a RAM está no limite: ver [DESIGN-FASE1-VRAM.md §6.4](DESIGN-FASE1-VRAM.md), mas 17 MB é < 0,1 % do privado). Criação **preguiçosa** no 1º bind com `SLOT_READS` de cada heap, **fora de qualquer lock** (folha da hierarquia, §5.3), 1 `MakeResident` por buffer, nunca no caminho quente. A lista que usa o bitmap o retém (`list.keep`), como `heap_buffers` faz com o buffer de strides.

### §3.2 Ciclo de readback (fila, fence, sem stall — rascunho pré-§12)

Período **P = 2 s** (`VICTORY_READ_PERIOD_MS`, mín. 500). Sem thread nova nem `WaitForSingleObject`.

1. **Pedido, gravado no INÍCIO da lista X, antes de qualquer draw dela.** Quando `reads::due(heap)` (atômico: passou P e não há pedido em voo), a lista X ganha, **na frente de tudo**: barreira `COMMON→COPY_SOURCE` no bitmap; `CopyBufferRegion(bitmap[0..count×4] → readback)`; barreira `COPY_SOURCE→COPY_DEST`; `CopyBufferRegion(zeros → bitmap[0..count×4])`; barreira `COPY_DEST→COMMON`. O bitmap sai da lista X como entrou (`COMMON`), então a lista seguinte começa no estado que a disciplina do código supõe (mesma de `rings_common`, [DESIGN-FASE1-VRAM.md §1 item 3](DESIGN-FASE1-VRAM.md)), e os shaders das listas A, B, … usam a **promoção implícita** de buffer `COMMON→UAV`, sem barreira nossa. Como entra no início: a decisão é tomada onde a lista é aberta/primeiro usa o heap (`heap_buffers(list)`, `draw.rs:2406`, que já roda 1×/frame/heap) e o pedido é **emendado na posição 0** dos passos da lista (`deferred().copies`, mesmo mecanismo de `refreshes_coming`/`take_coming`, `host.rs:6823–6841`). **A confirmar na implementação:** que os passos de cópia são gravados antes dos draws da lista; se não forem, o pedido vai numa **lista Direct própria e curta** submetida antes (nunca no meio de uma lista com draws).
2. **Sem perda de escritas.** Tudo roda na Direct queue em ordem de submissão: os stores das listas anteriores já terminaram quando a cópia começa (a barreira `COMMON→COPY_SOURCE` espera pelas escritas), e os das listas seguintes só começam depois do zeramento. Nenhum "lido" some entre o readback e a limpeza. O custo é uma bolha de fila a cada P (medir: `reads_barrier_us`).
   * **Teste D3D12 real, com debug layer ligada** (como o do zumbi, `vram/zombies.rs`): sequência lista A (shader escreve por promoção implícita) → lista X (pedido) → lista B (escreve de novo), na **mesma** `ExecuteCommandLists` e em **diferentes**; sem nenhum erro de validação de estado/promoção; o conteúdo do readback bate com o escrito por A e o de B aparece só no ciclo seguinte.
3. **Aterrissagem.** O pedido entra em `deferred()` da lista (como `backs`); `read_backs(list)` (`host.rs:4200`), no relay depois que a lista rodou, chama `reads::land(heap)`: varre o readback e, para cada dword ≠ 0 em `[0,count)`, grava `gpu_read_at[slot] = agora` (AVX2 sobre palavras, como o `word_runs` do repo; ~1,25 M dwords ≈ 0,3–1 ms, fora do caminho crítico) e libera o pedido. Pedido de lista que nunca roda é rearmado após 3 P.
4. **Carimbo = hora da aterrissagem**, que é **depois** da leitura real (atraso da fila ≈ 0,1–0,5 s com 48 listas no ar). Idade calculada a partir dele é **subestimada**, ou seja, errada do lado seguro para "frio".
5. `reads::due` pula o ciclo se o anterior não pousou (`landing_skipped_in_flight`).

---

## §5. Integração detalhada com o que já existe

### §5.1 Portão do §1.1 (neutral → RETIRED → fence)
A limpeza reusa `clean_slots` sem alterar o protocolo: descritor neutro escrito **antes** da soltura do recurso, `clear_twin`, `keep` → `retire_resource` com o carimbo `STARTED + queued`, cópia do host só sai com `references==1` depois que o fence (`FINISHED − bury_lag`) passa. **O detector não chama `Evict()`** nem `SetResidencyPriority`: continua valendo que `Evict` em recurso presente em `HostHeap::kept` dá `0x887A0006`. Listas já gravadas e ainda no ar que leem o slot por índice enxergam o neutro (heap bindless lido na execução), no pior caso 1 frame de cinza; o recurso antigo segue vivo pelo fence. Mudança em `clean_slots`: a conferência "lido por tabela há ≥ 30 s" (`read_at != 0 && now − read_at ≥ 30`, `host.rs:2492–2495`) passa a ser `(read_at == 0 ∨ idade ≥ 30) ∧ gpu_cold(slot)`, **relida logo antes de neutralizar** (o dado do readback tem até P + atraso).

### §5.2 Geração por slot no `make_listed`
O 2A.3 usou uma **época global** (`CLEANED_EPOCH`, `descriptor/host.rs:583`) porque o cache `ListViews` é por *registro*, não por slot (o pedido original, geração por slot, não era checável ali). O detector neutraliza em lote **logo após cada aterrissagem** (no máximo 1 passada por P = 2 s), então a época sobe ≤ 0,5×/s, igual ao teto de 1×/s do 2A.3. Contador novo `listviews_dropped` (quantos caches por thread foram descartados) decide: se custar CPU visível, a saída é geração por slot **no `HostHeap`** (`AtomicU32` por slot, lida por `make_listed` junto de `made`) em vez de época global. Reativação **não** sobe a época (o slot é refeito por `hosted`, que já invalida o que precisa).

### §5.3 Hierarquia de locks (§2 do DESIGN-FASE1)
* `gpu_read_at`, `hot` e o estado de pedido/estágio são **atômicos**; nada novo toma lock.
* `vram/reads.rs` entra como **folha** (nível 6): mutex só para a fila de pedidos em voo; **nunca** chama criação D3D12, `retire`, nem locks dos níveis 1–5. A criação dos buffers e as barreiras/cópias do pedido acontecem **fora** desse mutex.
* `reads::land` roda no relay (como `read_backs`) sem segurar `submitted`; só lê o readback e grava atômicos. A limpeza segue a ordem atual: `placed` (partes de 512, solto) → fila (solto) → um lock de slot por vez.

---

## §6.3 A GPU muda quando a VRAM cai? (comparação 2A.3 × 2A.4, pedida antes de implementar)

Fonte: [DESIGN-FASE1-VRAM.md §6.10](DESIGN-FASE1-VRAM.md), leitura dos logs `run-belobug-fase2a3-kept.log` e `run-belobug-fase2a4.log` por subagente (`2026-12-04`; não refeita para este documento). 2A.3 ficou em `Critical` 40/40 amostras, `used` 114 % do budget; 2A.4 (piso de cota) baixou para `used` 96 % e `Critical` 7/19.

| | 2A.3 (sem piso) | 2A.4 (piso) |
|---|---|---|
| fps sem stalls | 5,20 / 5,05 | 5,32 / 5,10 |
| `on_gpu` média / mediana (ms) | 84,3 / 73,7 | 60,5 / 68,4 |
| **janela de mesma duração** `on_gpu` | **59,7** | **60,0** |
| fps na janela de mesma duração | 5,27 | 5,32 |
| `heap buffers` passes por frame | 0,96 | 0,96 |
| `heap buffers … passes` ms média / mediana | 13,1 / 7,6 (máx 128) | 8,6 / 6,0 (máx 35,5) |

**Leitura:** sem stalls e em janela comparável, `on_gpu` e fps são iguais (59,7 × 60,0 ms; 5,27 × 5,32); a vantagem aparente de `on_gpu` na tabela cheia é de janela (7 min de stalls de 750–1050 ms em 2A.3). Só o tempo dos `heap buffers … passes` cai, com poucas amostras (B tem 37, ledger com 19 linhas). **A VRAM no teto não é limite de fps neste título.**

**Consequência registrada para o pacote:** se, depois do pacote, a GPU continuar sem mudar dentro do budget, o pacote **fecha na etapa 2** (fila `hot`, que ataca a textura cinza/branca visível e não depende de fps) e a **etapa 3 passa a ser opcional**: ela é implementada e protegida pelo portão, mas sua aprovação **não** é exigida para fechar. A etapa 3 só se justifica por: (a) VRAM ≤ 97 % sem o piso de cota (objetivo da Fase 1) e (b) devolver RAM/VRAM que outras frentes (Fase 2A, BAR) precisem. Se o `gpu_cold_30s_mb` da etapa 1 for < 300 MB, nem isso.

---

## §6.4 Resultados da Etapa 0 (`2026-12-04`; microbench de GPU cancelado)

**Ferramenta (só medição, nenhum byte de saída do tradutor mudou):** `VICTORY_SHADER_CENSUS=<arquivo> victory translate <corpus>` ganhou as colunas `stage`, `root_dw`, `user_dw`, `root_cbvs/srvs/uavs`, `rp_table`, `rp_heap`, `rp_sampler_heap` (`apps/victory/src/translate.rs`) e o tipo `heap_handle` (`createHandleFromHeap`) em `emit/bitcode/census.rs`; programas que o `dxc_opt` reescreve perdiam a linha e agora a mantêm sem as contagens de instrução. Corpus oficial inteiro: **3.087 programas** (1.346 VS/PS, 1.106 compute, 635 malha), `VICTORY_PORT_CBV=1`. Alterações **não commitadas**.

**Censo de root DWORDs (custo próprio por estágio, SRV/UAV do título como tabela de 1 DWORD):**

| Estágio | n | máx `root_dw` | > 24 | com parâmetro `ResourceHeap` (leitura por índice) |
|---|---|---|---|---|
| Ps | 1.117 | 18 | 0 | 872 (78 %) |
| Vs | 229 | 22 | 0 | 59 (26 %) |
| Ms (malha) | 635 | 19 | 0 | 626 (99 %) |
| Cs | 1.106 | 48 | 26 | 648 (59 %) |

* **O teto de 64 DWORDs não é problema para pipelines gráficos:** pior par VS+PS = 22 + 18 = 40, **42** com o `SLOT_READS` compartilhado; malha + PS = 37. Compute roda sozinho (máx 48 + 2 = 50). Os 26 compute acima de 24 (valores 28–48, `user_dw` ≥ 24) são o perfil dos programas com tabela de user-data derramada e já ficam de fora pela regra `is_spilled`. **Consequência para o §2.2:** a regra `TRACK_MAX_OWN = 24` pode ser trocada por "instrumenta tudo, exceto `is_spilled`" (teto efetivo 50 ≤ 64); a rede 3 (variante `TRACK=0` sob demanda) continua, só que agora como seguro e não como caminho esperado.
* **Alcance do modo 1:** 2.205 de 3.087 programas (71 %) têm `ResourceHeap`; é neles que o store entra. O modo 2 acrescenta as tabelas (quase todos os programas).

**Os shaders pesados de compute (família de 255–256 VGPR) separam-se em dois grupos:** `776d835d`, `87df9971` e `915ed81e` têm **1 parâmetro `ResourceHeap`**, então o modo 1 **os instrumenta**, justamente os que estão no teto de VGPR (255/256, com scratch no `87df9971`/`915ed81e`, [PLANO-GPU-FPS.md](../../PLANO-GPU-FPS.md)); `39f0e9ae`, `47d8c225`, `8b437ab6`, `8cbd7f5b` e `f4611739` são só tabela (modo 1 não os toca). `8bbcbda6` não apareceu no censo por esse prefixo. **Ação no RGA da implementação:** esses três são o caso de teste obrigatório (§7.2); a exceção por shader é o plano B.

**RGA sintético do store** (kernel de microbench, gfx1010, driver real, `D:\victory-refs`; matriz NH ∈ {4, 12, 24} × pressão × `TRACK` 0/1/2; **o kernel não chegou perto de 256 VGPR**, então não vale como prova do caso extremo):
* store em todas as lanes: código **+9 %**, VGPR **0 a +3** (em um caso −1), scratch 0;
* store com ramo de primeira lane (`waveIsFirstLane`): código **+37 %** (2 instruções de ramo por handle) e, em um ponto (NH = 12, sem pressão), **+14 VGPR** e +12 SGPR;
* leitura estática: o **store em todas as lanes é o melhor candidato**; o ramo só se justifica se o microbench mostrar penalidade de tempo no store repetido na mesma linha. **Isso inverte o padrão do §2.1** (ramo): fica "todas as lanes" como padrão provisório até o microbench.

**Microbench de GPU: NÃO RODAR DE NOVO (`2026-12-04 13:08`).** O 1º run do `run-trackbench.ps1` reiniciou o PC: bugcheck `0xD1` (`DRIVER_IRQL_NOT_LESS_OR_EQUAL`, IRQL 8, leitura; minidump `C:\WINDOWS\Minidump\120426-16718-01.dmp`). É erro de driver, não o `0x116/0x117` de GPU travada; sem depurador instalado, o módulo não foi identificado e a relação com o `trackbench` é só de horário, não provada. O código nunca tinha rodado antes (derivado do `shaderbench`). **Decisão:** o padrão do store fica "todas as lanes" pelo RGA estático, e o custo real é medido onde já temos instrumento seguro: `GPU_TIMING` dos shaders no run de validação (critério da Etapa 1) e, antes dele, o RGA dos 3 shaders de 255–256 VGPR com o emissor pronto. Texto original do microbench: `trackbench` (`D:\victory-refs\microbench\src\bin\trackbench.rs`) + 31 kernels em `microbench\hlsl\track\bin` (NH 8/16 × ALU 0/16/64 × `TRACK` 0/1/2 × flags concentradas/espalhadas) + `run-trackbench.ps1`. Critério de aprovação do store escolhido: ≤ +1 % de tempo contra `TRACK=0` em ALU 16/64 e ≤ +3 % em ALU 0. Exe novo: criar regras de firewall Inbound + Outbound Block antes (AGENTS.md §1.6).

---

## §6.5 Estado da implementação do emissor e censo de cobertura (`2026-12-04`)

**Emissor (feito, testado offline):**
* `emit/shader.rs`: `SLOT_READS = 252`, `READS_COUNT = SLOT_STRIDES_COUNT`, `FORCE_EARLY_DEPTH_STENCIL`; contadores `index_reads/tracked/kills/exports/uav_use` (`EXPORT_DEPTH/STENCIL/COVERAGE`), `early_off()`; `root_uav_handle(SLOT_READS)` não conta como UAV próprio.
* `emit/read_track.rs` (filho de `lower.rs`, como o `nan_scrub.rs`): `VICTORY_READ_TRACK` 0/1/2 (padrão 0), `track_read()` (store `rawBufferStore.i32` de `1` em `umin(index, READS_COUNT−1)<<2`), `without_tracking()` (retradução do PS que só descarta), `Stats.why`, `WHY_*`, `Stats {index_reads, tracked, dropped}`.
* `emit/lower.rs`: gancho nos 4 caminhos de `handle()` (índice **antes** do `raw_twin`), `kills`/`exports` nos pontos de discard/export, retradução em `lower_counted` só para "discard isolado".
* `victory-gpu/src/shader_cache.rs`: `VICTORY_READ_TRACK=<modo>` entra na chave **só quando ligado** (traduções antigas mantêm a chave).
* `apps/victory/src/translate.rs` (censo): `rt_reads`, `rt_tracked`, `rt_dropped`, `rt_why`; `SLOT_READS` conta 2 DWORDs.
* Testes (`size_tests.rs`, `mod.rs`): modo 0 = bytes idênticos aos de antes; modo 1 grava só o que o shader escolhe por índice, modo 2 também o de tabela; consulta de tamanho também marca; PS liso, só discard, e depth/stencil/coverage com e sem discard (`a_pixels_early_tests_decide_how_it_is_tracked`); DXIL validado por `dxil.dll`.

**Cobertura estática medida (censo, corpus de 3.087 programas, `VICTORY_PORT_CBV=1`, regra revisada do §2.1b; todos traduziram):**

*Modo 1 (leitura por índice; o que decide a etapa 3):*

| Estágio | programas | leem por índice | rastreados | buraco (`dropped`) |
|---|---|---|---|---|
| Cs | 1.106 | 497 | 497 | 0 |
| Ms (malha) | 635 | 274 | 274 | 0 |
| Vs | 229 | 8 | 8 | 0 |
| **Ps** | 1.117 | **768** | 572 | **196 (25,5 % dos que leem por índice)** |

PS que leem por índice, por motivo (`rt_why`): **500** sem nenhum (rastreados com `[earlydepthstencil]`); 17 só depth; 12 só UAV próprio; 13 depth+discard; 29 UAV+discard; 1 depth+discard+UAV (esses 72 rastreados **sem** o flag: o early-Z já estava desligado); **196 só discard = o buraco real**. (Nenhum PS com `SV_StencilRef` ou `SV_Coverage` lê por índice.)

*Modo 2 (regra anterior, só para referência):* 441 de 1.011 PS recusados; a regra nova recusa só o discard-isolado.

**Número do buraco:** 196 programas PS, **estáticos**: quantos são desenhados e quanto de textura leem só o run mostra (contador `untracked_index_binds`, §7.3). Opções, **decisão do usuário**: **A** aceitar (etapas 1–2 completas; sem limpeza enquanto um desses PS for lido por índice); **B** amostragem (variante rastreada só 1 frame a cada período de readback: custa o late-Z nesse frame e exige a variante por frame no host); **C** medir o custo do late-Z antes de escolher (precisa de um run).

---

## §7.2 RGA dos 10 shaders pesados (modo 1 e modo 2, `2026-12-04`)

Os 10 shaders de compute pesados estão em **193–256 VGPR**, alguns no teto com scratch ([PLANO-GPU-FPS.md](../../PLANO-GPU-FPS.md), [RAIO-X-RGP-GPU.md](../../RAIO-X-RGP-GPU.md)); +2 VGPR transitórios (endereço, dado) podem empurrar um deles para spill. Protocolo (RGA, `D:\victory-refs\rga`): compilar os 10 com `TRACK=0`, `1` e `2`; **aprovado** se nenhum perde patamar de ocupação, nenhum ganha ops de scratch e o p95 do resto sobe ≤ 2 VGPR. Reprovou em algum → esse shader entra na lista de exceções (`reads_untracked`), o que **bloqueia a etapa 3** enquanto ele estiver ligado (§7.3). O store sai o mais cedo possível (índice uniforme costuma vir de `s_load` no começo), para a vida útil dos 2 VGPRs ser curta.

**RGA dos 10 shaders com o emissor real, store em todas as lanes (`2026-12-04`, gfx1010, driver instalado, `VICTORY_PORT_CBV=1`; `D:\victory-refs\rga`, `tools/rga-mkrs.pl`; 9 de 10: `8bbcbda6` não gera programa no `translate`, e é irmão de `776d835d` com as mesmas contagens):**

* **Modo 1 (o padrão final): os 10 saem com o MESMO hash de DXIL do modo 0.** Nenhum deles lê textura por índice (leem por tabela). Nada a medir.
* Modo 2 (só validação), mudaram 5:

| shader | VGPR 0→2 | scratch B 0→2 | ops de scratch 0→2 | instr. 0→2 |
|---|---|---|---|---|
| `87df9971` / `915ed81e` | 256→256 | 2080→2128 | 712→653 | 9.041→9.617 (+6 %) |
| `776d835d` | 256→256 | 1856→1856 | 640→656 | 7.989→8.334 (+4 %) |
| `39f0e9ae` | 256→256 | 1072→1072 | 707→**849 (+20 %)** | 72.306→79.796 (+10 %) |
| `fdce2a0a` | 109→111 | 0→0 | 0→0 | 9.639→9.775 (+1 %) |

Os outros 4 (`47d8c225`, `8cbd7f5b`, `f4611739`, `8b437ab6`) não leem textura: idênticos. **Critério do §7.2** ("nenhum ganha ops de scratch"): `39f0e9ae` e `776d835d` **reprovam em modo 2** (mais ops de scratch); ocupação não cai em nenhum (256 VGPR já no teto; `fdce2a0a` 109→111 fica no mesmo patamar de 112). Consequência: o run de validação em modo 2 pesa mais na GPU desses shaders e **não vale para decidir fps** (já era a regra do §7.4); o modo 1 não os toca.

---

## §7.4 Custo por amostra na RDNA1 e §7.5 Outros riscos (notas históricas)

### §7.4 Custo por amostra na RDNA1
Por handle de recurso: 1–2 `v_mov` + 1 `buffer_store_dword` por wave (uniforme, em ramo de 1 lane). RDNA1 não tem store escalar, então sempre é VMEM. Muitos waves escrevendo na mesma linha de 64 B (textura lida por milhares de waves) convergem no mesmo canal do L2; esperado desprezível. **Não foi medido:** decisão por microbench na gfx1010 (`D:\victory-refs\microbench`): store de 1 lane com ramo × todas as lanes no mesmo dword × sem store, em um loop de amostras; critério ≤ +1 % no loop. Modo 2 instrumenta mais handles (tabelas): **só o modo 1 vale para decisão de fps**; o run de validação em modo 2 não decide fps.

### §7.5 Outros riscos
* **Bolha de fila a cada P:** 3 barreiras + 2 cópias de 5 MB; medir `reads_barrier_us`; se > 1 ms, passar P para 4 s.
* **Buffer não zerado/estado errado:** criar zerado e em `COMMON`; o teste D3D12 real com debug layer da §3.2 cobre a sequência de estados e a promoção implícita (inclusive pedido e escrita na mesma `ExecuteCommandLists`).
* **Lista descartada no meio do pedido:** o rearme após 3 P cobre; nunca bloqueia.
* **`tabled_out()` desligado** invalida o recall: o portão trata "sem amostra" como reprovado, não como aprovado.
* **Heap de sampler e heaps que não são do título** (`mesh_vs`, fallbacks): o `SLOT_READS` só é ligado em shader do título instrumentado; sem bind, `once!` e o draw segue sem o store (o root descriptor ligado é o único caminho), nunca índice fixo em heap alheio.

---

## §8. Telemetria completa (release, linha `texture reads`, a cada 10 s)

`read_track_mode`, `read_stage`, `reads_buffers_mb`; `landings`, `landing_skipped_in_flight`, `scan_us_mean/max`, `reads_barrier_us`; `slots_flagged_per_landing`, `gpu_hot_now`, `gpu_cold_30s(_mb)` × `blind_mb` (2A.4); `recall_samples/hits/pct`; `untracked_index_binds`, `read_track_root_dwords_headroom_min`; fila: `queue_hot_waiting`, `hot_wait_ms_p50/p90`, `cold_wait_ms_p50`; limpeza: `slots_neutralized`, `slots_reactivated`, `reactivation_ms_p50/p90/max`, `gray_slot_seconds`, `neutralize_paused`, `listviews_dropped`, `never_back_30s`, `returned_mb`. Os contadores do 2A.3/2A.4 (`texture kept cleanup`) continuam.

---

## §10. Desvios do rascunho original e pontos para veto

1. **(APROVADO em `2026-12-04`)** **Bandeira (`1`) em vez de época vinda de root constant.** Motivo: a exigência de conferir os 64 DWORDs. A época custa até +4 DWORDs por estágio (arredondamento a múltiplo de 4, `emit/mod.rs:381`) e faz um registro por draw; a bandeira custa só os +2 do UAV por pipeline. Preço: a CPU precisa zerar o buffer a cada readback (cópia de zeros dentro da mesma lista, §3.2) e a resolução da idade é P (2 s). Se preferir época, o desenho muda em §2.1/§2.2/§3.2 (sem zeramento; +`USER_READ_EPOCH`, código `0x107`, com a regra de teto de root mais apertada).
2. **Buffer fixo de 8 MiB por heap** (16 MiB de VRAM) em vez de dimensionado por heap: é o preço de o limite do índice ser constante de tradução e de o desenho não depender do layout dos heaps. Dimensionar por heap exigiria um dword de root com o limite (+4 por estágio pelo arredondamento).
3. **Governador que pausa só a escolha de novas candidatas** quando a reativação passa de 20 % (§4): não é desligar etapa, mas é um mecanismo que você não pediu. Cortável.
4. **`auto` para em `Queue` em modo 1**, a menos que `VICTORY_READ_CLEAN=1` (sem recall não há portão): consequência direta do "padrão final = 1" com o portão de recall.
5. **Fallback por retradução sem instrumento** (§2.2, rede 3) aumenta o escopo do pacote; sem ele, um par de estágios acima do teto vira pipeline recusado. É a parte de maior custo de implementação.
6. **(NOVO; regra revisada)** PS instrumentado só leva `[earlydepthstencil]` se o early-Z ainda existe e ele não descarta; PS com depth/stencil/coverage/UAV próprio é rastreado sem o flag; só o PS que **apenas descarta** não é rastreado (buraco, §2.1b). Em PSO com `AlphaToCoverageEnable`, PS com o flag usa a variante sem store.
7. **(NOVO)** **Store de todas as lanes, sem ramo de primeira lane** (§2.1), porque o microbench foi cancelado (§6.4). Reversível numa função.

## §12. Desvios do host em relação ao §3.2 (`2026-12-04`, para veto)

8. **Bitmap permanentemente em `UNORDERED_ACCESS`** (não volta a `COMMON` a cada `ExecuteCommandLists`): o pedido faz `UAV → COPY_SOURCE → COPY_DEST → UAV` dentro da lista que o toma, antes de qualquer draw dela, e nenhuma outra lista supõe outro estado. Assim a ordem em que as listas foram gravadas, ou se dividem um `ExecuteCommandLists`, não muda nada. **Testado em D3D12 real com a debug layer** (`readgpu::tests::the_flags_are_copied_out_zeroed_and_back_in_unordered_access_with_no_layer_error`: escrita, pedido, duas listas no mesmo envio, pedido de novo; valores conferidos e 0 erro da camada).
9. **`SLOT_READS` é root descriptor "nosso" por estágio rastreado** (+2 DWORDs, como `SLOT_FAULTS`), ligado ao buffer do heap de views ligado (ou a um buffer-sumidouro sem heap); root > 64 DWORDs → pipeline refeito com as variantes sem store (rede 3); a menor folga de DWORDs vai no log (`root_headroom_min_dwords`).
10. **O pedido é gravado em `heap_reads`** (`draw.rs`), na primeira ligação do heap em cada lista; a aterrissagem (`read_backs`) varre o readback depois que a lista rodou. Lista descartada → rearme após 3 P.

---

## §11.1 O que o run registra (linha `texture reads`, a cada 10 s, só no log `D:\victory-data\*.log`)

* **Simulação da etapa 3 com o portão fechado:** `sim_would_clean_mb/_slots/_textures` (o que seria limpo no último olhar: textura do `kept` que nenhum PS rastreado leu pelo tempo frio e que nenhuma tabela leu há 3 s, em heap com flags chegando), `sim_would_clean_max_mb` (o maior de todos os olhares) e **`sim_windows`, `sim_windows_open`, `sim_open_pct`**: das janelas de 60 s com flags chegando, quantas teriam o portão aberto (nenhum PS sem rastreio desenhado na janela; vale sem o estágio e sem o opt-in). É o que decide a B **sem outro run**.
* **`untracked_binds`** (total) e **`untracked_top`**: os PS sem rastreio realmente desenhados, com a contagem de binds de cada um (top 8), **por hash, só no log** (AGENTS.md regra 5). **Nenhum hash em `D:\victory-belobug`.** Uma B restrita futura escolhe os PS **em runtime**, por contadores/flags da sessão (`reads` do `HostShader` e a contagem de binds), nunca por lista no código.
* `landings`, `skipped`, `rearmed`, `flagged_last`, `scan_mean_us/max`, `asked_back`, `governor_paused`, `root_headroom_min_dwords`, `variants_without_flags`, `gate_open/gate_why`, `stage`, `clean_allowed`.
* **Sem rastreio conta para o portão:** palavra final do cache ausente = "sem rastreio" (**fecha** o portão, nunca "não lê por índice"); PSO com `AlphaToCoverageEnable` que cai na variante sem store, ou pipeline refeito pela rede 3 (root > 64 DWORDs), também conta (a variante reporta `BY_INDEX` sem `TRACKED`).

## §R. Resultados dos runs do detector em modo 1 (`2026-12-04`, resumos; movidos do DESIGN-DETECTOR-LEITURA §14, §17 e §20)

### §R1. Run `leitura` (pool OFF, `READ_CLEAN=0`)
0 `ERROR`, sem `0x887A`; scan ~0,65 ms (máx 4,8 ms); sem rearme; `root_headroom_min` 13 DWORDs; 0 variantes sem store. **Critério da B (§11.2) atendido:** com a cena renderizando (> 1000 draws/frame) o portão não abre (1 janela de ~14, e só na transição); abriu 8 de 8 só no trecho parado (85 draws/frame), que não vale. Simulação em cena: ~600–800 MB limpáveis (pico de 1,65 GB no trecho parado, sem valor). 170 PS sem rastreio desenhados; os 8 mais ativos são ~54 % dos binds. Decisão da B: do usuário (antes: critérios da etapa 2, used/budget e classificação por PSO, §15).

### §R2. Run `leitura2` (pool OFF, `HOT_HOLDOUT=8`, `READ_CLEAN=0`)
0 `ERROR`/`0x887A`; scan 0,78 ms médio (máx 4,0 ms). **Etapa 2 não demonstrada:** 5 janelas em cena com ≥ 20 slots em hot e holdout: 3 `true` (uma por bucket saturado, 32 s × > 32 s), 2 `false`; hot p50 ficou em 12–32 s nas janelas tardias, o mesmo patamar do holdout. **Portão:** 0/16 janelas, projetado com a variante early também 0/16: dos 8,29 M binds sem rastreio, só 13,8 % (1,15 M) estão em PSO que não escreve profundidade/stencil (103 dos 224 PS, nenhum "misto"); 86 % estão em PSO que escreve (alpha-test). **used/budget** em cena: média 91,3 %, máx 92,8 % (< 97 %): a condição da B (§6.3) não foi atingida. Sim da etapa 3: 845 MB no fim, máx 1,27 GB.


### §R3. Run `leitura3` (pools do 2A LIGADOS, `HOT_HOLDOUT=8`, `HOT_ADMIT` off)
0 `ERROR`/`0x887A`; scan 0,83 ms. **Etapa 2 reprovada:** com a espera contada da última escrita, hot p50 ≈ holdout p50 (50–100 ms nos dois, em Observe e em Queue): a prioridade não dá ganho de mediana; só 1 de 5 janelas em Queue passou (por um outlier de 12 s no holdout). O p50 de 12–32 s do run 2 vinha do `since` herdado (aqui o relógio `since` segue em 12–32 s e o da última escrita em 50 ms); a cauda (p90) sim é de slots recusados por falta de sala. **VRAM com pool ligado e etapa 3 fechada:** `Critical` desde a entrada do mundo (pool de 1264 MB em ~60 s), `used` 101–102 % do budget em cena (47 de 58 amostras ≥ 97 %): a meta de ≤ 97 % **não** é atingida só pelo detector até a etapa 2. Portão 0/7 (projetado com a variante early também 0/7; 215 PS sem rastreio, só 16,6 % dos binds em PSO sem escrita de profundidade); simulação 370 MB no fim, máx 858 MB.
