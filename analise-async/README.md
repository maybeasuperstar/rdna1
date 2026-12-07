# Simulação de async compute (Módulo E) sobre o RGP da cidade (2026-12-06)
Reaproveita o decodificador de `../analise-rgp-cidade/` (copiar scripts de lá para /tmp/work/dec, rodar rdf_index.py, extrair os 2 SqttData -> sqtt1 -> se0/se1.*, `pip install msgpack pyelftools`).
Ordem: `mkP.py` (tabela de pipelines) -> `nodes.py` (um nó por evento: tempo possuído, ativo, ocupação, VGPR; grava nodes.pkl) -> `grid2.py` (granularidade por lista, CB), `grid3.py` (granularidade fina), `stats.py`, `top10.py`, `big.py`, `chk.py`, `cbtab.py`.
`sim.py` = simulador fluido de 2 filas (S1..S4); `results.txt` = saída completa. Usar `PYTHONPATH=/tmp/work/dec` (não `python -I`).
