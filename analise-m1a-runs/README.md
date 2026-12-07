# Análise dos runs A/B do M1a (2026-12-06)

Logs: `run-belobug-f3-421-A-release.log` (VICTORY_MESH_ATOMIC=0) e `...-B-...` (=1), em `D:\victory-data\`, UTF-16.
Preparo: `iconv -f UTF-16LE -t UTF-8 log | sed 's/\x1b\[[0-9;]*m//g; s/\r$//'`, depois juntar as linhas que não começam com data (cada registro do tracing quebra em várias linhas; `\s+` nos regex).
`parse_logs.py` (módulo: `load(k)` lê `<k>.j`, `attach()` liga os blocos de 1 s às linhas de fps de 5 s) e `bands.py` (faixas de draws). Só leem.
