# analise-ram-curva (2026-12-06)
Curva de RAM dos runs 2A/2B/2C/3A2/3B(p3-2)/3P e 20+ runs antigos. Fonte: linha de 10 s `vram: process memory` + `card memory ledger` + `texture pools/zombies/kept cleanup`, e o sampler de sistema `mem-f0.csv` (D:\victory-data).
Os logs run-belobug-*.log são UTF-16-LE com ANSI: decodificar com `bytes.decode('utf-16-le')` e tirar `\x1b\[[0-9;]*m` (iconv trunca p3-3p). Rodar sem `-I` (importam rec.py/series.py da mesma pasta).
- `python3 series.py LOG.txt 3` série de 10 s; `python3 resid.py PASTA run1 run2 ...` residual do privado.
