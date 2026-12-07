
### 7.18 Run 3A2 (`2026-12-06`, build `d6b3e42`, bloco 2D, `VICTORY_MESH_ENHANCED_BARRIER` não definida; log `run-belobug-p3-3a2.log`): boot ok, run **inválido como baseline**, raio-X das barreiras

**Boot.** `EnhancedBarriersSupported true` e `a list casts to ID3D12GraphicsCommandList7 true` na RX 5600 XT; as 3 chaves novas `asked false`; boot do bloco 2D como esperado (`PORT_GUARD`, `REFRESH_FRONT`, `SWEEP_NO_SETTLE`, `LET_GO_FAST` on). O travamento do `a5dc8d1` (§7.17, errata) não se repete.

**Por que o run não vale como baseline.** Entrou na cidade às 13:20:21 e ficou só ~30 s em cena, a 0,2–3,3 fps (5.100 ms/frame às 13:20:32; 8–10 mil draws). Às 13:20:52 uma etapa `copies` demorou **34.861 ms** (`refreshes_ahead` 8.686 ms/frame na linha; frame de 36.570 ms, 88 MB) e o **watchdog do título** matou o processo (`+0x2215c35`, é o `mov [0],0` do ERR-030; **não é o mesmo bug do 1º crash**, que era meu e estava no boot). Causa da parada: **não provada**. Indícios de paginação: no breakpad, memória livre 818 MB, `memory.load 95%`, swap livre 10,7 de 40,8 GB (no 1º crash: 29,9 GB livres); `process_private` 16,7 GB (os runs 2A–2C também chegaram a 16–18 GB). Contra-indício: `refreshes_ahead` máximo por linha foi 19 ms (2A), 493 ms (2B), 18 ms (2C) e agora **8.686 ms**; o 2D (REFRESH_FRONT + SWEEP_NO_SETTLE) nunca tinha rodado. Nada do que o `fase3-passo3-barriers` muda com a chave desligada espera ou aloca (só contadores atômicos e o mesmo `ResourceBarrier`).

**Sinais do 2D, no que deu para ler (≈ 15 janelas, sem valor estatístico)**
* `LetNoHost` (`used once with no host copy now`): **990–1.550 por olhada** (era 0): o fix do `has_host` funciona. Mas **~20.200 texturas com cópia seguem seguradas** (slot/lista) e revistas a cada olhada. Por olhada: scan 1,3–3,2 ms, contagem de blocos ociosos 5,9–11,7, laço principal 4,8–9,1 ⇒ **~12–22 ms** (2C: 17,7; critério ≤ ~3 **não atendido**). `clean_kept` pulado em todas.
* `SweepSettle`: `sweeps_without_a_settle` > 0, sem `settle` (n = 0) ✓.
* `behind` nas janelas estáveis: 30–110 ms (mediana ~56); `last_refreshes` ~1 ms e `refreshes_ahead` 18–90 ms (o padrão do 2B). TexTail/p90 de `behind` contra o 2B: **não comparável** (poucas janelas, cena em paginação).
* Visual: **não relatado**.

**Raio-X das barreiras** (linhas de 1 s nas janelas com 8–10 mil draws, 13:20:26–13:20:51, por frame; as linhas são de ~1 fps)
| Site | por frame | mortas |
|---|---|---|
| total contado | 10–29 mil (típico ~20 mil) | **~330–460 (≈ 2%)** |
| mesh: converts→execute, data→draw, volta ao UAV (cada) | 3–8,7 mil | ~0 |
| mesh: entre dois converts | 1–5,5 mil (some quando K=1) | 0 |
| mesh: 1º uso do scratch na lista / anéis no fim | 20–42 / 43–57 | 0–50% / – |
| `barrier_groups` do título (todas viram UAV global) | 830–1.140 | 5–12% |
| `ensure_state` (textura) | ~720 | ~31% |
| `barrier()` do título (UAV global por buffer) | ~14 (9) | ~28% |
| clamp indireto | ~220 | – |
| `place_copy` espera antes / depois | ~45 / ~45 | **78%** do "antes" |
Leitura: as barreiras do fallback de malha são **~85–90%** das barreiras contadas (3 por passe, mais as entre converts); barreiras mortas são ~2% (o gate "deduplicar UAV consecutivo" **não abre**); `wait_for_all` é ~90 por frame (o §4.2.3 fica baixo na fila). O alvo do 3B é o certo.
