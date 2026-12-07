# Plano de refatoração estrutural — VIctory em 16 GB RAM / 6 GB VRAM (`2026-12-03`)

> Base: `rdna1` @ `c171619`. Raio-X feito por 5 agentes Sonnet (somente leitura), relatórios completos em [`estrutural/`](estrutural/):
> [RAM](estrutural/raio-x-ram.md) · [VRAM](estrutural/raio-x-vram.md) · [shaders](estrutural/raio-x-shaders.md) · [CPU](estrutural/raio-x-cpu.md) · [catálogo do que já foi tentado](estrutural/catalogo-tentativas.md).
> Números marcados *est.* são estimativas sem medição.

## 1. Diagnóstico em uma frase

**O VIctory não tem gerente de memória.** Cada objeto é um `CreateCommittedResource` próprio, cada byte que o console tem uma vez vira 2–3 cópias, e a residência é uma *espera* (`MakeResident` + PagingFence) e não uma *política*. Os sintomas que a gente perseguiu em separado têm todos a mesma raiz:

| Sintoma medido | Mecanismo estrutural |
|---|---|
| Privado 16–17,6 GB, hard faults, título "lento" (~111 ms de código do título na cadeia) | Janelas L0 (2,4–3,3 GB), allocators (~1,1 GB do driver), staging/snapshots/spares (~1–1,5 GB): tudo residente em L0 = **páginas travadas pelo VidMm** (`shared` 5,9–6,5 / 7,47 GB). O que sobra de RAM física para as páginas do título é pouco → o Windows apara o working set do título → hard faults *dentro do código do título* *(mecanismo inferido; medir na Fase 0)* |
| VRAM no teto (`used ≥ budget`), texturas esperando, pele branca/borrada | 8 reguladores independentes (`sweep`, host.rs:539) com limiares 68–100 %; reservas fantasmas em `room()` (resource.rs:1802); só a fila de texturas freia, então ela absorve todo crescimento. **`over_cap` (resource.rs:1306) corta texturas novas para 256 px quando `used/budget ≥ 97 %`, que é o estado estável** → texturas nascem pequenas |
| GPU 43 % do frame sem nenhuma wave (RGP), WaitSem 12,9 ms = PagingFence | Churn de alocação (~120 `CreateCommitted`/s de scratch de malha, chunks, args) + `MakeResident` síncrono |
| 10 computes quentes = ~40 % da GPU, 193–199 VGPR vs 140 no console | SGPR/SALU viram i32 por lane (uniformidade descartada, lower.rs:574), `legacy_mul` expandido (~31 % do DXIL num shader quente), loads imutáveis sem CSE entre blocos (opt.rs:884) |
| `prep` ~46–54 ms, `tables()` 92,7 ms de tempo de thread | Descritores espelhados por cópia 1-a-1, `RecordHash` por draw, locks globais no caminho quente. **Mas** o ganho de CPU só aparece se a GPU descer junto (teto ~15–25 ms) |

## 2. Módulos novos (ordem recomendada)

### Fase 0 — Placar (1 pacote offline, 1 run na cidade) — **implementado (#129), aguardando o run**
Somente logs `release`, sem mudar comportamento:
- **ledger** por classe: bytes VRAM (targets, texturas, malha/scratch, card copies, descritores) e bytes L0 residentes (janelas, allocators, staging, snapshots); diferença real (DXGI) × estimada.
- **targets**: soma × união dos intervalos de endereço (o título faz aliasing de transientes? até ~500 MB em jogo).
- **over_cap**: histograma de níveis pulados por textura nova.
- **hard faults/s nas threads do título** (contador por `GetProcessMemoryInfo`/`QueryWorkingSetEx` amostrado) + página travada × paginável.
- tier de tiled resources do device; contadores `CopyDescriptors`/`Create*View` por frame.
- commit por chunk de 16 MiB do page pool do `xmem`.

**Gate:** decide se A ou B vem primeiro e mata hipóteses antes de código grande.

### Módulo A — `victory-gpu/src/vram/` (gerente único de VRAM)
Substitui os 8 reguladores por: `budget` (amostrador DXGI único + `RegisterVideoMemoryBudgetChangeNotificationEvent`), `ledger` (bytes reais por classe e cotas), `classes` (`SetResidencyPriority` + `Evict` seletivo: targets > buffers do frame > texturas quentes > frias), `frame_ring` (substitui scratch de malha/indirect por anel por fence: zero `CreateCommitted` no frame), `tex_pool` (heaps placed/reserved com compactação), `target_alias` (se a Fase 0 provar aliasing).
- A1 `frame_ring` primeiro: baixo risco, ataca o churn e o PagingFence.
- A2 cotas no lugar das reservas fantasmas + `over_cap` dirigido pela cota de texturas (não pelo `used%` cru).
- Ganho *est.*: +1,0–1,4 GB de espaço para texturas, menos espera de PagingFence. Risco: ledger subestimar (lição do #101), tiled em Navi10 nunca testado.

### Módulo B — `victory-gpu/src/vmem/` + `xmem` (uma única cópia da memória do título)
> **Desenho detalhado (2026-12-03):** [DESIGN-MODULO-B-VMEM.md](DESIGN-MODULO-B-VMEM.md) — pacotes B0 (contadores) · B1 (anel de allocators) · B2 (pool em chunks + port 1) · B3 (pool placed + diretor) · B4 (privada gráfica) · B5 (limpeza).
Page pool do `xmem` em seções `SEC_COMMIT` **por chunk de 16 MiB, criadas sob demanda** (não as ~4,7 GB de uma vez, motivo do descarte antigo em DESIGN-JANELAS-RAM) + `OpenExistingHeapFromFileMapping` (não trava páginas e o título continua podendo desmapear, inplace.rs:16-21). Buffers placed direto no heap da seção → **a janela L0 deixa de existir** (já é L0 hoje: mesma latência PCIe para a GPU, sem a cópia nem o copy-back).
- B1: ring de command allocators por fence (independente; driver ~1,1 GB → *est.* −0,4–0,6 GB).
- B2: mover o port 1 (185 MB, <4 GiB) para heap de FileMapping (prova do conceito).
- B3: pool inteiro acima de 4 GiB, com fallback por cópia para buracos não mapeados (44 % das janelas).
- Ganho *est.*: −2,0–3,0 GB de L0 travada. Riscos: `shared` budget (aberturas contam inteiras), commit (28,5/~35 GB), página aparada lida pela GPU, sem tile mappings nesse heap (remove o device).

### Módulo C — tradutor `TRANSLATOR_VERSION 9` (em módulos filhos, lower.rs tem só ~35 KB de folga)
- C1 `legacy_mul` enxuto via finitude por dataflow (através de phis/loads) + CSE/hoist entre blocos de loads imutáveis + contador de laço só quando o trip não é limitado.
- C2 `uniform.rs`: análise de uniformidade para manter valores de SGPR escalares (`waveReadLaneFirst` nas fronteiras). Alvo 193 → ≤168 VGPR nos quentes; *depende de confirmar a hipótese na Fase 0 de shaders (RGA/census)*.
- Ganho *est.*: 2–5 ms/frame. Não emitir HLSL/SPIR-V (VKD3D descartado por VRAM).

### Módulo D — CPU (por último)
R1 higiene (contadores thread-local, menos locks globais), R2 `BindCache` por lista com geração. R3 (heap de views estável, sem espelho) só com contador provando volume. Ganho *est.* 5–10 ms na cadeia, só vale depois de A/B/C.

## 2b. Áreas novas candidatas (levantadas 2026-12-03, ainda não varridas a fundo)

- **E — Multi-fila na GPU (async compute real)** — varrido, ver [raio-x-multifila.md](estrutural/raio-x-multifila.md). Confirmado: todas as listas do host são `DIRECT` (`host.rs:1081`, `4387-4413`); o título tem 5 filas, o host só guarda `kind` (`queue.rs:36`). A sincronia entre filas do título é por **espera/escrita de valor em memória** (`list.rs:2211`), emulada na CPU (Held, `queue.rs:133-205`), sem nenhum wait do lado da GPU. Dado antigo (captura pré-relay): só **~15 % dos dispatches** estão na fila de compute; o resto (incluindo os computes quentes) está em listas gráficas. Dos 62 ms ociosos do RGP, ~27 ms (PagingFence + CPU atrasada + KMD) e ~25 ms (cadeia da malha) async compute não resolve. **Ganho est.: +1,5–4 %, teto +6–9 %**, custo/risco altos (TDR, copy-back por fila). **Decisão proposta:** só a medição barata (contadores por `kind` + GPU ms por fila nos `CARD_SPANS`) entra na Fase 0; encerrar E se compute independente < 10 % da GPU.
- **F — Agendador de threads** — varrido, ver [raio-x-threads.md](estrutural/raio-x-threads.md). ~60 threads nossas + ~9 do título. Confirmado: **nenhum gancho de afinidade** (`SetThreadAffinityMask`/`XSetThreadProcessor` não interceptados), só prioridade (`kernel.rs:410-435`, IDLE..LOWEST → BELOW_NORMAL); `cores.rs` é no-op no 5500 (`cores.rs:263`); `WIDE_SPIN=100` gira até ~38 ms de thread/frame em 4 threads; XMA acorda 500×/s ocioso; pool do `xasync` sem teto. Média de uso ~2 de 12 núcleos: a tese de sobrecarga **não está provada** (o tempo fora da CPU é page fault/driver, #68/#79). **Ganho est.: 0 a +4 %**, mais robustez que fps. **Decisão proposta:** entram na Fase 0 o log das afinidades/prioridades pedidas pelo título (`VICTORY_STACKS`) e um WPR CPU de 10 s na cidade (Ready time por thread do título, quem roda no irmão SMT durante o prep); job system só se o Ready time for alto.
- **G — Texturas inteiras na GPU.** Detile hoje é na CPU (`texture.rs:1498`) para staging UPLOAD e depois cópia. Com o Módulo B, um compute de detile leria direto da memória do título → sem staging em RAM, sem detile na CPU. Medir antes o custo de CPU do detile.
- **B ampliado:** o Módulo B na prática redesenha a coerência inteira (`shadow.rs` + `watch.rs` + mapeamento do `xmem`): as guardas/`VirtualProtect` e o lock nosso de map/unmap (título esperou `1–8,5 s`/20 s, #123) somem para a memória com backing único.
- Malha: G2 segue encerrado pelo usuário; só com fato novo.

## 3. Não repropor (ver catálogo)
Paging Fence #101, lote de malha com listas separadas, G2, P1 MESH_EB, VKD3D, SW1/THIN, RELAY_COPY, CARD_ALL, CARD_AWAKE, WIDE_MERGE, LATE_WAIT_LISTS≥128, RAM_PRESSURE_MB, LIST_POOL=0, WINDOW_TAILS, INPLACE (como estava), BVH_BUILDER, ReBAR, TEXTURE_BUDGET_MB, MESH_FREE_MB=256, opt::WIDE, replay offline, dot4 nativo com pesos constantes.

## 4. Correções de leitura dos relatórios
- O relatório de RAM estimou allocators em "~5 GB WC"; o medido nos docs é a parte do driver em **~1,09–1,15 GB** com `LIST_REUSE_MOST=16` (list.rs:317). Usar o medido.
- `VICTORY_TEXTURE_MIP_DROP` não existe; os botões reais são `VICTORY_TEXTURE_MAX` (`over_cap`) e `held_only`.
- Limite da policy é 655.360 B (640 KiB); o comentário "570 KiB" em `xtask/src/policy.rs:13` está defasado.

## 5. Resultado da Fase 0 (`#130`, 2026-12-03) e nova ordem

| Sinal | Número (mediana no mundo) | Consequência |
|---|---|---|
| Janelas L0 (cópias da memória do título) | **3.940 MB** (máx 4.412) de 4.989 MB nossos na memória compartilhada | **B é o maior corte de RAM** |
| Page pool do `xmem` | 4.679 MB, 98 % dos chunks de 16 MiB tocados e cheios | `SEC_COMMIT` custa só ~130 MB de commit: **veto antigo derrubado** |
| RAM do processo | privado 18,1 GB, working set 5,8 GB, livre 441 MB; hard faults 67 s somados em 244 s (pagefile ~7,9 ms cada) | pressão de RAM confirmada |
| Descritores | ~150 mil + ~87 mil cópias de slot por frame; `amdxc64` quente em 5 threads do título | **D/R3 sobe** para logo depois de B |
| Filas | 67 % dos dispatches em listas de compute | E reaberto, mas só com tempo de GPU por fila |
| Afinidade | 8 threads presas em lógicos 0–7; CPU não saturada (58–65 %) | remapear rende ~6 % da espera: **descartado** |
| Targets | união 97–100 % da soma | **`target_alias` descartado** (≤ 91 MB) |
| `over_cap` | 28 % das cópias novas cortadas ≥ 1 nível | entra no A como cota |
| Malha | até 372 MB aposentando | `frame_ring` no A |

**Ordem nova:** B (`vmem/`: pool em `SEC_COMMIT` + heaps `OpenExistingHeapFromFileMapping`, sem janelas) → R3 (heap de descritores estável, sem cópia por slot) → A (`frame_ring`, cotas, `over_cap` por cota) → C (tradutor v9) → E (só com medição de GPU por fila).

## 6. Estado em `2026-12-03` (noite)

| Fase | Situação | Fonte |
|---|---|---|
| Fase 0 (placar) | **feita** | #130 |
| B (`vmem/`) | **encerrado**: B0 feito; B1 sem ganho de memória (#132); B3 morto (janelas recentes 7 % num chunk, #134); B4 reprovado no gate (#132); B2 só servia ao B3 | #132, #134 |
| R3 (descritores) | **encerrado**: R3-0 feito; R3-1 reprovado (+139 mil criações/frame, #136); R3-2 = ganho zero (cópia 7 ns/slot, ~1 ms/frame) | #136, DESIGN-R3 §5 |
| **A (`vram/`)** | **próxima fase**. A1 `frame_ring` evolui o `SCRATCH_LOCAL` (#119: −2,2 ms, `MakeResident` pela metade), que nunca entrou na base | #118–#119 |
| C (tradutor v9), E (multi-fila) | não começados | — |
| Fora do plano | `#137` lista de RT do VIctory-LITE (`SKIP_PIPELINES` em `release`): **sem ganho mensurável** (≤ ~5 ms, #138) | #137, #138 |

**Run do #137 junta o `SCRATCH_LOCAL` como 2º interruptor do A/B** (`VICTORY_AB=15,VICTORY_SKIP_PIPELINES,VICTORY_SCRATCH_LOCAL`, 4 combinações): confirma o −2 ms do #119 na base atual e serve de linha de base para o A1. Ficam de fora, com motivo: `TARGETS_SETTLE` (efeito atrasado de ≥ 20 s, não cabe em fases de 15 s; o branco é o streaming do título, #122), `ALLOC_RING` (0 MB, #132), `TABLES_IN_PLACE` (pior, #136), `TEXTURE_NO_WAIT` e `LOD_DETAIL` (sem ganho), Paging Fence #101 (pior), `PLACAR` (só contagem).
