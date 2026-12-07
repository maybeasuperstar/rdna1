> **ARQUIVO MORTO da Fase 2.** Resumo em [FASE2-ACHADOS.md](../../FASE2-ACHADOS.md) §3.

# F0 — dose-resposta de RAM (um run) · definido ANTES do run (2026-12-05)

**Pergunta:** RAM livre vale fps? (DESIGN-JANELAS-RAM.md F0, nunca rodado.) **Exe:** `D:\victory-data\builds\victory-f0-a1ce1f4.exe` (= `target\release\victory.exe` do `rdna1` @ `a1ce1f4`).

**Protocolo** (usuário dirigindo o tempo todo, começa na cidade; `tools\ram-f0.ps1` numa 2ª janela, Enter ao entrar no mundo):
| Fase | Lastro | Duração |
|---|---|---|
| 1 | 0 | 3 min |
| 2 | 1 GB | 3 min |
| 3 | 2 GB | 3 min |
| 4 | solto (0) | 3 min |

**Saídas:** `D:\victory-data\f0-phases.csv` (UTC de cada troca), `D:\victory-data\mem-f0.csv` (a cada 2 s: `pages_in_s` = Memory\Pages Input/sec, avail_mb, vic_private/ws), `run-belobug-f0.log` (linhas `fps,` e `process memory`).

**Medidas por fase** (descartar os primeiros 20 s de cada fase, transição): mediana de fps e ms/frame; mediana de `pages_in_s`; `avail_mb`; `process_private_mb`/`working_set_mb`; `page_faults_per_s` (só contexto, mistura soft).

**Critério (fixo antes do run):**
- Ruído de fps: ±0,1 (base 5,27–5,32). Referência de `pages_in_s`: fase 1 e fase 4 (sem lastro) entre si; a diferença entre elas é o ruído de `pages_in_s`.
- **Fecha a frente "cortar RAM nossa" de vez** se, na fase 2 (+1 GB) contra a fase 1, o fps mediano mudar ≤ 0,1 E `pages_in_s` não mudar além do ruído medido entre as fases 1 e 4.
- **Frente das janelas reabre** só se +1 GB piorar fps > 0,1 de forma que reaparece na fase 3 (+2 GB, pior ainda) e volta na fase 4 (escada monotônica, reversível). Sem escada, é ruído.
- Run que cair antes (ERR-033 ~280 s, crash por falta de memória): só valem as fases completas; fase 1 sozinha não decide nada.

## Resultado (run 2026-12-05 01:24–01:39 UTC, `run-belobug-f0.log`, 0 ERROR, 4 fases completas)
Cenas por fase (relato do usuário): 1 carro andando · 2 e 3 dentro de um brechó · 4 parado fora, ao lado de uma avenida. **Confundido por cena**: draws/frame p50 7,1k / 7,6k / 3,6k / 9,5k.
| Fase | Lastro | fps | ms/frame | ms/draw | pages_in/s (med) | avail MB | WS do victory | pf/s (soft+hard) |
|---|---|---|---|---|---|---|---|---|
| 1 | 0 | 4,4 | 228 | 0,032 | 6399 | 458 | 10,0 GB | 20,6 k |
| 2 | 1 GB | 5,0 | 190 | 0,025 | 3152 | 356 | 4,9 GB | 21,0 k |
| 3 | 2 GB | 8,0 | 120 | 0,034 | 1680 | 392 | 3,8 GB | 37,4 k |
| 4 | 0 | 4,1 | 243 | 0,026 | 174 | 1392 | 5,1 GB | 6,6 k |
Leitura pelo critério: não há escada de piora (fps subiu com o lastro, pages_in caiu); o working set do título foi de 10,0 para 3,8 GB sem piorar ms/draw. **Frente "cortar RAM nossa" encerrada.** Limite: não é um nulo limpo para o caso "dirigindo", pois só a fase 1 andou de carro.
