### 7.22 Módulo E (async compute): simulação offline de makespan sobre o RGP da cidade (2026-12-06; sem código, sem run; scripts e saída em `analise-async/`)

**Pergunta (gate do §4.2 / `DESIGN §7.8` e `raio-x-multifila.md §4`):** quanto o frame cai com `VICTORY_QUEUES=2`, e vale como plano B se as Enhanced Barriers (§4.2.2) renderem pouco? Fonte: `capture-city-a1ce1f4.rgp`, frame 8734, decodificador do §rgp-cidade (reproduzido: fila ocupada 103,28 ms, igual ao anterior). Cada evento (dispatch/draw/ExecuteIndirect) virou um nó com tempo possuído, tempo com waves, ocupação média e VGPR do `CodeObject`.

**Top 10 do compute nativo** (por pipeline, ms possuídos na fila; total nativo 41,8 ms = 36,4 de `api2` + 5,5 de api4/api5 sem PSO; os 10 = 20,0 ms, 48%):
| # | pipeline (hash) | ms | dispatches | VGPR / wave / LDS | nota |
|---|---|---|---|---|---|
| 1 | `2b42f99b…` | 5,39 | 1 (47,1,1) | 7 / 32 / 0 | um kernel só, 91 waves médias: latência pura |
| 2 | api4 sem PSO | 3,02 | 861 | – | ~3,5 us cada, provavelmente cópia/clear do driver (hipótese) |
| 3 | `0d1992c2…` | 2,53 (0,99 com waves) | 203 (4,1,1) | 26 / 64 / 1 KB | 61% do tempo sem waves (lançamento/barreira) |
| 4 | api5 sem PSO | 2,45 | 16 (512,…) | – | idem api4 |
| 5 | `1e545530…` | 1,78 | 143 (2,1,1) | 48 / 32 / 0 | |
| 6 | `b9b217a8…` | 1,15 | 1 (15,270) | 197 / 32 / 0 | limitado por VGPR |
| 7 | `afe72232…` | 1,07 | 1 (60,34) | 110 / 32 / 18 KB | |
| 8 | `20f91ae0…` | 1,03 | 1 (47,1,1) | 7 / 32 / 0 | mesma forma do #1 |
| 9 | `c8d6b7c8…` | 0,78 | 1 (15,540) | 150 / 32 / 0 | |
| 10 | `7ca7324e…` | 0,77 | 1 (94,1,1) | 7 / 32 / 0 | |
Dois fatos que corrigem premissas: (a) dos 36 ms de `api2`, **29,4 ms já rodam em wave32 e só 6,9 ms em wave64** (metadado PAL), então "destravar WaveSize(32)" não é a alavanca que parecia; (b) a ocupação de 17,5% é média sobre o tempo ocupado, **incluindo 27 ms sem nenhuma wave**; enquanto há waves, os CS nativos usam 33% dos slots e **41% do arquivo de VGPR** (todo o frame: 23,7% dos slots, 28% dos VGPR). Não são "82,5% dos CUs ociosos".

**Onde o compute está em relação ao gráfico.** Só **17,4 ms** (43 CBs sem nenhum draw, ~57% dos dispatches nativos, coerente com os 67% do `#130`) são "lista de compute do título" e poderiam ir à fila COMPUTE nos passos M1–M4. O maior bloco (12,4 ms de CS nativo, incluindo o kernel #1) roda num intervalo ocupado de 13,8 ms com **só 1,2 ms de gráfico** perto: não há com quê sobrepor, e o gráfico anterior já terminou (a GPU ficou ociosa esperando a CPU). A cadeia de malha (Convert 18,7 + MeshCS 24,7 + MeshDraw 9,7 ms; 597 lotes, 4.393 draws) fica quase toda em listas gráficas do título, entrelaçada com o resto em escala de microssegundos.

**Modelo (offline, parâmetros declarados, nenhum medido):** duas filas em ordem; nó = fase morta (sem waves, latência fixa) + fase ativa; ativa roda a taxa min(1, 720 slots/Σwaves, VGPR/ΣVGPR) / (1+η) quando as duas filas estão ativas (capacidade por SE; η = interferência de cache/banda); aresta entre filas custa L (latência de sync); p = probabilidade de dependência real entre blocos vizinhos (o RGP não tem informação de recurso, então a independência é desconhecida); H = quanto a CPU já entregou à frente. Validação: uma fila reproduz 103,28 ms; p=1 em S1 dá −0,4 ms.
Cenários: **S1** = listas sem draw na COMPUTE (o desenho M1–M4); **S2** = todo CS nativo na COMPUTE (M5); **S4** = só `Convert`+`MeshCS` na COMPUTE e `MeshDraw`+gráfico na DIRECT, aresta MeshCS→MeshDraw por lote e anel de R=2 lotes (pipelining da malha, o redesenho do `raio-x §5`); **S3** = S2+S4.

**Resultado (ganho em ms dos 103,28 ms de fila ocupada; teto = p=0, η=0, L=0, CPU sem limite):**
| cenário | teto | realista (η=0,15, L=20 us, p=0,25–0,5) | pior plausível |
|---|---|---|---|
| S1 listas de compute do título (M1–M4) | 3,4 (3,3%) | **0,6–2,0** | 0 |
| S2 todo CS nativo (M5) | 19,9 | **−3 a +6 no grão fino** (5,8 com p=0,25; −2,9 com p=0,5); ~15 no grão por lista, que ignora dependência dentro da lista (otimista) | <0 |
| S4 pipelining da malha | 24,1 | **8 (1–15)**: grão fino p=0,25 → 8,1; p=0,5 → 0,9; por lista p=0,5 → 14,4 | <0 |
| S3 = S2+S4 | 15,4 | −4 a +9 (não melhora o S4: a fila COMPUTE satura) | <0 |
Sensibilidades do S4 (grão fino p=0,25): L=0 → 12,8; 10 us → 11,6; 20 us → 8,1; **50 us → −13,4** (597 lotes = ~1,2 mil arestas entre filas por frame); anel R=1 (sem pipelining) → 1,0, R≥2 → ~15 (por lista). η de 0 a 0,5 tira só 3 ms. O S1 é insensível porque o limite é a falta de parceiro gráfico, não a contenção.

**Veredito.** (1) `VICTORY_QUEUES=2` como desenhado (M1–M4) rende **≤3 ms no teto, ~1 ms provável**: **não vale implementar**, e não é plano B para o §4.2.2 (estimado 4–8 ms). (2) O único cenário com ganho do tamanho do §4.2.2 é **pipelinar a malha** (S4, ~8 ms realista, até ~15), mas ele é redesenho da emissão da malha (listas COMPUTE+DIRECT por lote, anel ≥2, `Wait` GPU por lote), depende **inteiro da latência de sync entre filas (≤~20 us ganha; ≥50 us perde)** e soma custo de CPU de gravação/submissão em dobro num frame que já é limitado por CPU. Tem sinergia com o lote maior do §5 (K 16–24 corta pela metade as arestas). (3) Gate barato que decide o S4: microbench de ping-pong de fence COMPUTE↔DIRECT no RX 5600 XT (mede L; também mede se o driver serializa quando a gráfica usa mesh/GS, risco do `raio-x §3.4`). (4) Para trocar premissas por dados: `VICTORY_CAPTURE` (WAIT/WRITE VALUE por lista) + GPU ms por `kind` nos `CARD_SPANS` (M0 do `raio-x §4`) dão o DAG real; a simulação roda de novo com as arestas verdadeiras em vez de p.
**Conversão em fps:** fila ocupada 103 ms contra frames de 220–264 ms nos runs 2A–3A2: a GPU está ocupada ~40–47% do frame e o resto é CPU/paginação. Qualquer ganho de GPU só vira fps quando o limite do frame passar para a GPU; antes disso o efeito esperado é ~0.
**Limites:** 1 frame (8734), SE0, captura instrumentada (barreiras possivelmente infladas), sem tokens de instrução; η, p, L e H são hipóteses, não medidas; modelo fluido de ocupação (ignora LDS/banda); atribuição wave→evento por ordem do CP.
