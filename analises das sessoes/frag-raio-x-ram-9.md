
## 9. Curva de RAM nos runs 2A–3A2 (2026-12-06, offline, só leitura de log)

Fonte: linha de 10 s `vram: process memory` (privado, working set, non_local), `card memory ledger`, `texture pools/zombies/kept cleanup`; sampler de sistema `mem-f0.csv` (único com RAM livre do sistema). Scripts em `/mnt/project-files/analise-ram-curva/`. Runs: 2A, 2B, 2C, 3A2 + 3B (`p3-2`), 3P e 20 runs antigos com a mesma linha.

**Veredito: patamar alto, não vazamento.**
- Privado: ~4,5 GB no boot, ~8 GB no menu, salta +6–7 GB em 10–20 s na entrada da cena (t≈100–140 s) e fica em 17–18 GB. 2B (469 s) fica em 18,1 GB de t=320 em diante. 2A/2B/2C/3A2 sobem igual (3A2 16,7 GB aos 133 s).
- Run longo `c1-spin100` (94 min): 17,0–18,0 GB o tempo todo, 18,8 GB no fim (non_local sobe a 6,4 GB nos últimos 8 min). O lado CPU cresce 6,66→6,91 GB em 90 min (~+3 MB/min); L_used +0,23 GB. Creep desprezível para runs de minutos.
- **Decomposição empírica:** `privado ≈ R + L_used (ledger da placa) + non_local_used`, com **R = 6,6 GB** (médias por run 6,3–7,0; picos 6,0–7,3) em 12 runs, em qualquer estado (Normal/Tight/Critical). R é o título (~6 GB, `used_mb=6018` de `limit_mb=7776`) + heap nosso. É ajuste, não prova de API (mem-f0.csv: privado 17,8 vs 6,6+5,3 VRAM+6,7 compartilhada = 18,6; sobra ±0,7 GB).
- No cenário típico (2B, t=469 s): privado 18,1 = R 6,8 + VRAM 5,45 + compartilhada 5,85. **A placa responde por ~11 GB dos 18**; o working set é só 4–12 GB (o SO apara o que não é tocado).
- O Critical **não** causa o salto: c2-spin300 e c3 (só Tight) têm o mesmo privado (17,05 GB) e non_local 5,7 GB. O que sobe é a **cena**.
- O 3A2 não é anômalo no log do jogo: 2A/2B/2C/0B/421 também têm 60–90 s abaixo de 5 fps após a entrada da cena (10–12 de 17 janelas de 5 s); o 3A2 é a cauda (1 frame de 36,6 s).

**"Swap 30 GB" do breakpad é commit, não paginação.** `swap.total=40,78 GB` = limite de commit (RAM 16,67 + pagefile ~24); `swap.free=10,67` = commit disponível; commit do sistema 30,1 GB. Nunca esgotou (sobram 10,7 GB). O problema é a RAM **física**: `mem-f0.csv` fase 0 MB de lastro: avail média 585 MB (mín 275), commit do sistema 30,4 GB, **outros processos 13,5 GB de commit** (constante), pages_in média 7,4 mil/s (~29 MB/s, pico 110 MB/s de saída na rampa), faltas do jogo 20 mil/s, pagefile 12%. Com +2 GB de lastro: WS do jogo cai a 3,6 GB e faltas sobem a 44 mil/s (fps não mudou — conclusão do F0).
- O breakpad de 3A tem free 10,7 GB (crash no boot); 3B (`p3-2`) e P (`p3-3p`) morreram em 92 s e ~80 s com privado 9,5 e 10,6 GB, **antes da rampa** — não há dado de RAM livre desses runs, nem prova de que tinham menos RAM que o 3A2.

**Quem segura (o que o log mede):**
| Item | MB | Onde | Obs |
|---|---|---|---|
| Título (memória virtual dele) | ~6000 | R | `used_mb=6018` |
| Texturas "inteiras" por trás da placa | 5567 no título p/ 684 na placa | dentro de R | fonte continua na RAM |
| VRAM (ledger) | 5250–5450 | local | targets 1300–1600, texture_pool 1456, committed_textures 580–660, frame_buffers 503–523, scratch 140, slack ~1170 |
| non_local (compartilhada) | 5000–6500 | L0 | **composição NÃO medida no log**; sobe 1,1→5,5 GB na entrada da cena |
| Texturas ociosas "só slots seguram" | 1200–1425 (14–17 mil slots; 800–1000 MB pooled + 411–422 MB committed lidos "never") | VRAM/L0 | KEPT_CLEAN desligado; "never" são lidas bindless (encerrado) |
| Staging de textura | 128 | L0 | pequeno |
| Zumbis de textura | 0 | — | não é vazamento |

**Cortes (MB estimados, risco):** ver mensagem da thread; a ordem é (1) fechar apps em segundo plano e logar RAM livre (0 código), (2) contador de bytes L0 por categoria na linha de 10 s + avail/commit do sistema (código pequeno, risco ~0), (3) anel de alocadores de lista (2–4 GB de non_local, estimativa antiga de §5 item 2, não remedida). Resolução menor NÃO entra (usuário fica em 1280x720).
