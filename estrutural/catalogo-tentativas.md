# Catálogo de tentativas — VIctory na RX 5600 XT (leitura de D:\projeto-contexto, estado 2026-12-02/03)

Legenda: `#NN` = diário do ROADMAP; `ERR-NNN` = ERROS.md; hash = commit da branch `rdna1` (HEAD `c171619`, 41 commits locais sobre `a-publier 4eb6cfd`). Status: **PADRÃO** (na base), **OPT-IN** (código existe, desligado), **DESCARTADO**, **REVERTIDO**, **PATCH** (guardado em `patches/`, não commitado), **PENDENTE**.

---
## 1. RAM (16 GB, pagefile ~19 GB, SATA SSD único)

| Id | O que foi feito | Resultado medido | Status / motivo |
|---|---|---|---|
| B3.0 (`run-b3-0`) | `WINDOW_KB=1024`+`WINDOW_TAILS=1`+`TEXTURE_POOL=0` juntos | VRAM −0,6–1 GB, mas compartilhada +1,5–2 GB (7,7 > 7,47 GB budget) → OOM `0x8007000E` + device removed em 85 s | DESCARTADO (janelas duplicadas: pedido mais baixo cria cauda maior enquanto a menor ainda é segurada) |
| #91 F2a | `WINDOW_TAILS=1` sozinho | compartilhada 5,54 (=base 5,5), privado 15,85; **GPU dobrou 105–250 ms, ~3,4 fps** | DESCARTADO; F2b perdeu motivo; frente "cortar RAM nossa" F0–F2 encerrada |
| B3.1b | `VICTORY_INPLACE=1` (abrir janela como heap, sem cópia) | cobre só 340 MB de 2,76 GB (12%); page pool é seção reservada, recusada; compartilhada +0,4–0,5 GB | DESCARTADO |
| B3.1c `LIST_POOL=0` | sem pool de host lists | WC −0,8–1 GB, privado −0,5–0,8, compart. −0,5; **+14% frame** | DESCARTADO como padrão (trade ruim) |
| B3.1c `LIST_IDLE=64` | teto do pool | igual ao pool 512 | DESCARTADO/revertido (o que pesa é reuso, não contagem) |
| #23–#25 M4d `3fefb75` | `LIST_REUSE_MOST=16`: aposenta host list após 16 reusos (alocadores só crescem) | "resto" da compartilhada estável 1,09–1,15 GB (sem limite: 1,6 GB e subindo); 82 min/5 cargas sem OOM (#27) | **PADRÃO** |
| #18–#19 M4b `b29998e` | `FORGET_STALE_RANGES`: solta ranges velhos da passada do heap | devolve ~680 MB na carga de cena nova | **PADRÃO** |
| B3.1 PR #58 `08d3cd6` | máscara de padding em placed views | shapes crescem ~3,5× menos; RAM não muda (prevenção) | PADRÃO |
| `4854615`, `d5b52e7`, `8dd7d17` | soltar refs em `release`, `release_on_landing`, throttle sob `shared>=80/90%` | ERR-017/OOM de shared contidos (shared 6,0–6,1/7,47 GB); gate `release` 16–21 min no mundo | PADRÃO |
| #83–#84 F1 | `RAM_PRESSURE_MB=1536` (gatilho por RAM física) | libera ~0,6 GB nosso, mas working set do título sobe 8,95→11,4 GB (Windows reocupa); **fps 6,2→4,8** | DESCARTADO (padrão 0; código mantido). Lição: RAM livre não é alavanca |
| #79 WPR | diagnóstico | 1.894 hard faults, **20,7 s** de thread, máx 370 ms (1.258 no pagefile) | Causa dos travamentos de 35–143 ms; privado ~16–17,6 GB em 16 GB |
| #82 F0 | lastro `ram-ballast.ps1` | usuário pulou por custo | NÃO FEITO |
| #126 | linha `W` (RAM/20 s) | na entrada do mundo privado 9,9→16,2 GB em 10 s, livre 471 MB, working set cortado 9,2→4,8 GB, cache 6,5→0,9 GB, 110–157 mil faults/s; syscall de map 0,02→5–10,8 ms | **FATO NOVO**: causa-raiz do branco/1 fps |
| #124 | juntar `MapViewOfFile3`/unmap em menos syscalls | páginas do título não são consecutivas; não compensa | DESCARTADO |
| #125–#126 `TEXTURE_NO_WAIT=1` (A/B) | refresh não espera remapeamento | espera some, mas fps por fase sem ganho consistente | DESCARTADO (opt-in) |
| #85 | ReBAR / `WINDOWS_BAR_MB` | `GPUUploadHeapSupported=false`, BAR 256 MB, BIOS B550M 5.17 | DESCARTADO (usuário não quer mexer na BIOS) |
| §9.9 `SEC_COMMIT` na page pool | — | commitaria ~4,7 GB | INVIÁVEL |
| #127–#128 LOD/cull (`LOD_SCALE=0.5`, `SMALL_CULL=2.0`, `VEHICLE_LOD_BIAS=0.5`, `LOD_DETAIL` A/B) | port de `detail.rs` (xmem) no loader | sem redução consistente de draws/fps (inconclusivo→negativo) | PATCH `lod-detail-127.patch`, opt-in |

## 2. VRAM (6 GB, budget DXGI ~4,6–5,3 GB, oscila por outros programas)

| Id | O que | Resultado | Status |
|---|---|---|---|
| `VICTORY_TEXTURE_POOL=0` (#B3-pool) | sem blocos de 64 MiB | VRAM −0,8–1,5 GB; **fps 1,4→2,3 (+60%)** | **PADRÃO** |
| `79a9dc0` M5 | `ARENA` 64→4 MiB sem BVH; `mesh_chunks` drena a 90% VRAM; log de recusas `CARD_BUFFERS_MB` | +60 MiB; +300–450 MiB | PADRÃO |
| `e6c33e5` | piso de metade de `MESH_FREE_MB` sem pressão de shared | chunks criados −26% (4,25 vs 5,75 mil/min) | PADRÃO |
| #71 `MESH_FREE_MB=256` | — | churn cai à metade, +24 MiB VRAM, **fps 5,2 vs 5,3** | DESCARTADO (base usa 64) |
| `d1f5111` PR #76 | reserva de targets = 1,5×pico | sem ganho mensurável; VRAM acima do budget continua travando (ERR-031) | PADRÃO |
| `TEXTURE_BUDGET_MB=1024/512` | — | trava fila em ~1,15 GB, ignora reserva dinâmica | DESCARTADO |
| #15 `CARD_ROOM_FOR_TARGETS_MB=0` | — | ganho pequeno: uso real já >90% | DESCARTADO |
| `7bccba5` `GONE_NEUTRAL` | textura 1×1 cinza no lugar de slot nulo | sumiu o preto; pele cinza/folhas quadradas brancas | **PADRÃO** (ERR-032 mitigado) |
| `f47a2be` `AMBIENT_ROOM`, `37a87aa` `NAN_SCRUB` | luz/NaN | não resolveram manchas | OPT-IN (off) |
| `BVH_BUILDER=1` (ERR-030) | — | estoura 6 GB (faults 128→788) | DESCARTADO |
| PR #196 (pular mips) | — | já existe `over_cap()` (1024/512@92%/256@97%) | NÃO PORTADO |
| #102 Paging Fence #101 | `SCRATCH_LOCAL` + mini-pool 16 MiB + `LEVELS_ON_DEMAND` + `MESH_FREE_MB=256` | **5,80 fps/173 ms vs 7,40/135**; VRAM used 5,24–5,57 > budget ~5,0, `texture_room_mb ~400` (fila não vê os heaps novos); chunks −77%, copy-back 21,6→12,6 ms | REVERTIDO (`patches/paging-fence-101.patch`); se voltar: Parte A sozinha, off, com conta de VRAM corrigida |
| #118–#119 M1 `SCRATCH_LOCAL` | só os 3 buffers de lista, sem MakeResident/mapped, NOT_ZEROED | A/B n=33, **−2,2 ms** mediano (22/33), 0 amostras acima do budget | PATCH, ganho pequeno (opt-in) |
| #120–#122 `TARGETS_SETTLE=1` | reserva de targets cai a 64 MiB após 20 s estáveis (crescimento só conta >64 MiB pelo pico) | recusas por VRAM caem a 0; branco continua (streaming do título) | PATCH, opt-in, resultado "inconclusivo" na qualidade |
| #99 RMV | raio-X | Local BAR 513/256 MiB (483 MiB = 2 DescriptorHeaps 4M + gêmeos `Internal` na RAM); 120 CreateCommitted/s (`mesh_scratch`); MIP_DROP economizaria só ~187 MiB | achados; heaps 4M→menores exige limite por heap no tradutor (#119: 1º heap pede 1,245M views, 2º 168 k) — NÃO FEITO |
| #117 VKD3D-Proton | trocar d3d12 por VKD3D+DXVK | todos shaders convertem (com DXC_OPT=all) mas `VK_ERROR_OUT_OF_DEVICE_MEMORY` 333× no menu | DESCARTADO pelo usuário |
| `TEXTURE_MIP_DROP` | economia estimada 187 MiB | não aplicado | NÃO FEITO |
| #137 `TEXTURE_MAX=512` (VIctory-LITE 512/256) | — | padrão já corta para 256 a ≥97 % (estado estável na cidade); 512 fixo aumentaria texturas | DESCARTADO offline |
| #137 `MEM_RESET` em `XMemFreePhysicalPages` (LITE/RAZDA4A-XEN) | — | 8 runs: título libera 0 MB por essa via (aloca 702 MB) | DESCARTADO offline (efeito nulo) |

## 3. Shaders / GPU (tradutor DXIL; `TRANSLATOR_VERSION=8`)

| Id | O que | Resultado | Status |
|---|---|---|---|
| `8c14776`+`8c3a793` (#10) | emulação `SV_Barycentrics` (GS, v6) | 0 recusas, 46/46; **custo GPU 1,63 ms (1,1%)** | PADRÃO |
| padrões 2/4 (`29a4461`,`52db5ea`) | ERR-019 | cena escura; colisão de cache v5 | REVERTIDOS |
| `85820a9` dot4 float (v7) | `v_dot4_i32_i8` via FMA exato | 1,67× microbench; GPU 90,6→78,8 ms | **PADRÃO** |
| #73 `dot4add_i8packed` nativo | — | **resultado ERRADO** no gfx1010 c/ pesos constantes | DESCARTADO — ARMADILHA |
| #72 `opt::WIDE` (`SHADER_OPT=127`) | juntar loads | ISA não muda | DESCARTADO |
| #97 `PORT_CBV=1` | CBV de heap via raw twin | scratch 978→0 (família de textura), `on_gpu 70,6→55,5 ms`, 7,4 fps | **PADRÃO** |
| #98 G1a `6223513` | `IDxcOptimizer` receita R seletiva (`back_edges>=1 && blocks>=64 && phis>=80`) + limpeza INT64 | 6,70→7,40–7,50 fps; 193–199 VGPR/0 scratch; **`-reassociate` piora** | **PADRÃO** (`DXC_OPT=1`) |
| `PORT_CONSTANTS=1` (#56) | heap de 185 MB do título lido no lugar | copy-back 53→19 ms, GPU 96→84 | PADRÃO |
| #38 `BARRIER_TEST=both` | tirar ~2.593 UAV barriers | ≤5–10 ms e quebra visual | DESCARTADO |
| #40 `written_uavs` | — | ~6 MB/frame (<1,5%) | DESCARTADO |
| #58 | `nonuniform`/waterfall nos 10 shaders | 0 handles | hipótese caiu |
| #92–#93 A/B forks (`PORT_GUARD`,`UP_QUEUE`,`JOIN_BARRIERS`) | `diag` | ruído ±50–100 ms > efeito | INCONCLUSIVO; `JOIN_COPIES/LAND_SKIP/CARD_REHASH_RUNS` com contador 0 |
| #96 `INDIRECT_BATCH=2` (`7a91f80`) | clamps ~980→~133 passes | **−17,6 ms (−11%)**, 6/6 ciclos | **PADRÃO** |
| #96 `CARD_AWAKE` | — | não soma ao BATCH=2 | DESCARTADO |
| #100 P1 `MESH_EB` | Enhanced Barriers mantendo offset 0 | −2,4/+1,3/0,0 ms | REVERTIDO |
| #103–#116 P2 `c171619` | convert v2 (bump na GPU, header 256 B, IB 1× por bloco), partes sem espera, **lote de passes de malha numa lista só**, K adaptativo (`MESH_BATCH=8`) | A/B n=72, lote melhor em 69; **−35 ms (−15,5%)**, on_gpu 95→60 ms; ~3.400 passes em ~790 lotes | **PADRÃO** |
| #108–#113 lote com listas A→C→D | — | OOM de VRAM (bloco 16 MiB/lote), bloco devolvido cedo, TDR; causa final: +600 host lists/frame esgotam memória do kernel (`Kernel memory failure`, 1.315 listas) | DESCARTADO (desenho com listas separadas não serve nesta máquina) |
| #50/#88–#89 G2 (A fundir clamp+convert, B lote, C compactação) | Fase 0 `diag` | fixo <1 ms; vivos 51,7%; B+C ≈ +3% | ENCERRADO — depois **vencido** por RGP/#100 e reaberto como P2 |
| #50 `MESH_TEST=skip` | pular malha | só +14% fps (frame limitado pela CPU serial) — medição velha | vencida |
| #100 `MESH_TEST` v8 | — | malha pesa 40–47 ms (133→87–91 ms, 11 fps) | motivou P2 |
| #75–#76 família A | laço gigante, ~205 vivos | sem alavanca barata | encerrado |
| #51c SW1 switches (`THIN`,`JOIN_*`,`CARD_STEPS=2`,`PLACED_ORDER`,`FILL_TITLE`…) | pacote de forks | OOM de VRAM (6,0 GB) | DESCARTADO |
| #99 RGP | raio-X GPU | 43% do frame com 0 waves; ocupação ativa 22,5%; mesh_indirect serializado 55,56 ms; gaps 26,95 ms; NativeCompute v149–v256 28,8 ms | referência |

## 4. Caminho de comando CPU / threading / submissão

| Id | O que | Resultado | Status |
|---|---|---|---|
| `VICTORY_RELAY=2` + `LATE_WAIT_LISTS=48` + `LISTS_FREE_AT_RUN` (`3863207`) + `CARD_STEPS=1` | sobreposição CPU/GPU | **2,5→3,8–4,0 fps (+56%)**; RELAY=2 antigo caía em 20 s (TDR) até M4 | **PADRÃO** |
| #39 `LATE_WAIT_LISTS=128` | — | 8 subm./67 listas → `0x887A0007` | DESCARTADO (48 é o teto seguro) |
| #45 `RELAY_COPY=1` | fetches pela Copy Queue | 2,9→2,2 fps; ERR-033 | DESCARTADO |
| #53 `THIN=1` | — | GPU 103→181 ms, copy-back 38→118 ms | DESCARTADO |
| #28 `WIDE_MERGE=1` | — | neutro | DESCARTADO |
| #34 `1db0a95` | `copy_streamed` AVX2 (PR #1003), `word_runs` (PR #145), `WIDE_THREADS=⅓` | preparo 95→73 ms (−23%) | **PADRÃO** |
| `bfaa455`/#78 `shadow::loose` fora do lock | `LOOSE.write()` preso durante CreateCommitted (10–65 ms) | 6,3 fps/156,8 ms (não isolado) | **PADRÃO** |
| #61–#71, #86 frente list calls | methodstat, pool de budget, `MESH_FREE_MB=256`, lock `HostHeap::textures` | corta 32–45 ms de thread **fora da CPU**, **0 ganho** no release; `~111 ms` (46%) é código do título | ENCERRADA (pool de budget removido, `patches/`) |
| §8b | "on the GPU" = espera da thread de envio, "95% ocupada" = lista na fila | métricas mal lidas até 2026-11-30 | correção de leitura |
| #54b `WC_NO_BACK`+`WC_NO_BACK_HOST` | WC fica na placa/PC vigiado | copy-back 103→54 ms; 3,7→4,7 fps | **PADRÃO** |

## 5. Copy-back / janelas / cópias na VRAM

| Id | O que | Resultado | Status |
|---|---|---|---|
| #43–#44 `CARD_BUFFERS_MB=640`/`MIN_MB=1` | 79 buffers (659 MB) em VRAM | busca CPU 385→~74 MB/frame; `tex_wait` 5,5k→2,9k | **PADRÃO** |
| #35 `CARD_ALL=1`+`MIN_KB=1024` (`be1b0eb`) | todo buffer com lado na placa | copy-back 76→36,7 ms mas GPU 198→232 ms | OPT-IN off |
| #42 `CARD_BUFFERS_MIN_KB=64` c/ teto 256 | — | armadilha FIFO sem promoção | evitada |
| #55 `DISPLAY_MODE=1280x720` | — | 4,7→5,3 fps (+13%) | **PADRÃO (HD)** |

## 6. Texturas / streaming do título

| Id | Resultado | Status |
|---|---|---|
| #119–#123 branco/cinza | recusas por VRAM só 0–51 MiB/passe; **"waiting for their memory" 5.187→6** e volta a 3.749 ao dirigir; fila dstorage nossa p50 ≤12 ms | causa = map/unmap do título lento sob pressão de RAM (#126), não VRAM |
| `LEVELS_ON_DEMAND` | 10.359 uploads com nível sem memória | OPT-IN off |
| `EARLY_TEXTURES_MS=12` | trava lock | evitar (usar 0) |

## 7. Fallback de malha (mesh-compute-fallback, sem mesh shaders no HW)

Ver §3 (P2, G2, #100). Adicionais: `7161c03` elimina ping-pong de `bounded` e re-bind (PADRÃO); `MESH_INDIRECT_MB=16` (PADRÃO); `MESH_BARRIER_EVERY` (derrubou device; removido #49/#77); bench `mesh_indirect/tests/bench.rs` (#105: IBV por comando custava +0,9 ms; corrigido, v2 = v1); **ordem de ferramentas descartadas**: Bundles, adiar `bind_as`, ping-pong de 2 chunks, Enhanced Barriers/aliasing (DESIGN-MESH-BATCH-V2 §2).

## 8. Outros
- **Replay offline** (`capture-2`): `0x887A0006` no `load_contents` (#60). Captura morre no watchdog (ERR-030, #59; patch do watchdog removido).
- **ERR-033** (`0xc0000005` memcpy nulo, script/autosave do título): 8+ ocorrências, ~4,3–4,7 min no mundo do barco; HLE/GPU fora do caminho; **não é nosso**; intermitente (alguns runs de 6–61 min não caíram).
- **ERR-029** (`id=538`, COPY_DEST como root SRV): aberto, pós-FPS. **ERR-017**: resolvido (`df46fae`+`ec9e498`). **ERR-018/019/028**: resolvidos.

---
# (a) Restrições duras e "armadilhas provadas" — nunca retentar sem fato novo

1. `dot4add_i8packed` nativo: errado no gfx1010 com pesos constantes (#73). Só `dot4` float.
2. `opt::WIDE`, `-reassociate`, `-licm`: sem ganho/pioram. `emit/lower.rs` ≈606 KiB de 640 KiB: código novo só em módulo filho.
3. Decidir ganho **só no `release`** (diag infla; tempo de thread bloqueado ≠ cadeia crítica; `GPU_TIMING` cria piso de 54 µs/lista artificial). A/B pareado (`VICTORY_AB`), n ≥ 30 fases, cena igual; ruído de rota ±0,5 fps / ±50–100 ms.
4. Listas separadas por lote de malha (A→C→D) esgotam memória do kernel nesta máquina (#113): só lista única. K grande sem K adaptativo descarta grupos (geometria some).
5. `WINDOW_KB`+`TAILS` (juntos OOM; sozinho `TAILS` dobra GPU), `INPLACE`, `SEC_COMMIT`, ampliar port 1 além de 4 GiB, tiles/`UpdateTileMappings` em heap L0 (derruba device): descartados.
6. `RAM_PRESSURE_MB`, `LIST_POOL=0`, `LIST_IDLE`: RAM livre não é alavanca (Windows reocupa o working set; churn derruba fps).
7. `LATE_WAIT_LISTS≥128` → TDR; `RELAY_COPY`, `THIN`, `CARD_ALL` isolados pioram; `CARD_AWAKE`, `WIDE_MERGE`, `JOIN_*` sem ganho; SW1 inteiro → OOM VRAM.
8. VRAM acima do budget DXGI = tudo ~2× mais lento (VidMm despeja): qualquer pacote que adicione heaps/pools **deve entrar na conta da fila de texturas** (#102). `MESH_FREE_MB=256`, `SCRATCH_LOCAL`, `LEVELS_ON_DEMAND` sozinhos: ganho ≤ 2 ms.
9. VKD3D-Proton: sem VRAM (#117). ReBAR/BIOS: usuário descartou. BVH builder: estoura 6 GB.
10. Replay offline não roda nesta GPU; barreiras do título (`BARRIER_TEST`): ≤10 ms e quebra visual.
11. Medidas "G2 antigas" (+14%/~17 ms) estão vencidas pelo RGP; malha já tem P2; não reabrir G2 A/B/C sem fato novo (teto ~+3%).
12. Juntar syscalls de map/unmap do título: não compensa (#124). `TEXTURE_NO_WAIT`: sem ganho de fps. LOD/cull via loader: sem efeito mensurável.
13. Operacionais: nunca `Remove-Item env:VICTORY_*` (perde `VICTORY_DATA_DIR`/save); subir `TRANSLATOR_VERSION` exige `victory.exe shaders` antes; zero dados do jogo em repo; logs UTF-16LE; Python indisponível; firewall em exes novos; 1 run por pacote; usuário pilota em todo run.

# (b) Frame medido atual

| Cenário / fonte | fps / frame | CPU/GPU | Memória |
|---|---|---|---|
| Barco, `4f61aac` (`v8`), #98 `run-belobug-g1a-v8-release.log` | **7,40 fps / 135,1 ms** (comp. 7,50/133,5; pico 8,90/112,8) | prep 45,8; `on_gpu` 53,4 (espera da thread de envio, não execução); cb 21,4 | VRAM used med 4.724, pico 5.119 / budget 5.054 MB; targets_peak 1.605, texturas 1.278, 2.629 texturas esperando |
| RGP Frame 4926 (`capture-boat-v8.rgp`) | 144,28 ms (6,93 fps) | GPU **43,0% com 0 waves (61,98 ms)**; ocupação ativa 22,5%; mesh_indirect 55,56 ms; gaps inter-CB 26,95 ms (WaitSem 12,87 = PagingFence VidMm; CPU late 11,66); NativeCompute 28,8 ms; GS bary 1,63 ms | RMV: Local BAR 513/256 MiB; Invisible 4.262 MiB pedidos; Host 5.241 MiB; churn ~1,3 GiB/s mesh_scratch |
| Barco com P2 (#115, `c171619`, cena mais pesada ~6k draws) | mediana frame 181 vs 213 ms (lote vs sem); fps 5,13 vs 4,26 (5–7,5k draws) | on_gpu mediana 60 vs 95 ms; prep ~71 | VRAM > budget em 140/353 amostras (máx 5.956/~5.121 MB) |
| Cidade (desde 12-02; #119–#128) | 3–7 fps (135–297 ms), 6–10k draws | on_gpu 59–119 ms; heap passes até 67–85 ms (barco 4–14) | VRAM used 4,1–4,9 GB / budget 4,6–5,3 (oscila); targets 1,2→2,2 GB (crescem em degraus); privado **16,2–17,3 GB**, working set 4,8–10,6 GB, commit ~30/39,8 GB, RAM livre 0,4–3,6 GB, compartilhada GPU 4,9–5,9 GB, page faults 20–157 mil/s |
| Escada histórica | 2,4 (418 ms) → 3,9 → 4,5 → 5,3 (HD) → 6,3 → 6,9 → 7,4 → 7,5 fps | | |
Nota: **não há medição "limpa" absoluta de `c171619` no barco** (P2 é −32 ms relativo; cenário mudou para cidade, números não comparam com #98).

# (c) Questões estruturais que os próprios docs nomeiam

1. **Console de memória unificada × PC com cópias** (DIARIO B3-M; findings.md): tudo que CPU/GPU escrevem e o outro lê tem de ser percebido (write watch, guards, hashes), movido e esperado; ~8–10 GB do console viram ~23 GB (título → janela/staging → VRAM). "O que falta é memória, por causa das cópias." Privado ~16,5 GB > 16 GB físicos → hard faults, syscalls de map 100–500× mais lentas, streaming do título para (#126). As janelas (cópias) são todas "em uso"; nenhuma alavanca barata sobra (DESIGN-JANELAS-RAM).
2. **Frame preso na fila da GPU / código do título**: ~111 ms (46%) da cadeia crítica é código do próprio título fora dos nossos spans (#66); quantidade de list calls do título é fixa; ERR-033 é bug do título.
3. **Fallback de malha** sem hardware: restrições duras (bind_as lê estado mutável na hora; buffer UAV×SRV não coexistem; barreira AMD espera a fila toda). P2 só funcionou em lista única; resta `NativeCompute` v149–v256 (28,8 ms) e GPU ociosa 43%.
4. **Descriptor heaps 2×4M views** (483 MiB no BAR/RAM) só encolhem com limite por heap no tradutor — redesenho (#119), não feito.
5. **VRAM acima do budget** em cenas pesadas/cidade: targets crescem em degraus e nunca descem (nota #115 pós); "investigar vazamento de targets × uso real" pendente. Budget DXGI oscila por outros programas.
6. **PagingFence do VidMm** (WaitSem 12,87 ms): causa é churn de `mesh_scratch`/MakeResident; pacote #101 falhou por conta de VRAM → ainda aberto.
7. Falhas visuais antigas sem causa fechada: pele branca/cinza, vegetação sumindo, cutscenes sem geometria, luz estourada (hipótese: neutro cinza 50% em mapas de material), `dropped N without a host pipeline` (picos 1,3–2,5k).

# (d) Switches atuais (bloco oficial do AGENTS.md; barco/cidade, HD, Series S, `release --features ab`)

`VICTORY_PLANES=1`, `DISPLAY_MODE=1280x720`, `AMBIENT=1`, `TEXTURE_POOL=0`, `MESH_FREE_MB=64`, `PIPELINE_WAIT_MS=1500`, `PIPELINE_WORKERS=3`, `RELAY=2`, `LATE_WAIT_LISTS=48`, `CARD_STEPS=1`, `WIDE_SPIN=100`, `CARD_BUFFERS_MB=640`, `CARD_BUFFERS_MIN_MB=1`, `WC_NO_BACK=1` (`MIN_KB=1024`), `WC_NO_BACK_HOST=1`, `PORT_CONSTANTS=1`, `INDIRECT_BATCH=2`, `PORT_CBV=1` (`PORT_CBV_PLACE=0` se glitch); `VICTORY_AB` removido; `VICTORY_DATA_DIR=D:\victory-data\data`, `CACHE_DIR=...\cache-belobug`.
Padrões no código (sem variável): `MESH_BATCH=8` (K adaptativo; 0/1 desliga), `DXC_OPT=1` (seletivo; `0`/`all`), `GONE_NEUTRAL` on, `FORGET_STALE_RANGES` on, `LIST_REUSE_MOST=16`, `LISTS_FREE_AT_RUN` on, `STREAM_COPY` on, `MESH_INDIRECT_MB=16`, `TEXTURE_MAX over_cap` 1024/512/256, `TEXTURE_BACK` on, `shared_pressure` 80/90%.
Desligados/opt-in: `RAM_PRESSURE_MB=0`, `AMBIENT_ROOM`, `NAN_SCRUB`, `CARD_ALL(_MIN_KB)`, `WINDOW_TAILS`, `INPLACE`, `THIN`, `CARD_AWAKE`, `LEVELS_ON_DEMAND`, `BVH_BUILDER`, `TEXTURE_NO_WAIT`, `MESH_EB`. Pacotes **não commitados** (patches): `SCRATCH_LOCAL` (#118), `TARGETS_SETTLE` (#120/121), `TEXTURE_NO_WAIT` A/B + linha `W` (#125), `LOD_DETAIL` (#127), Paging Fence #101 (reprovado).
