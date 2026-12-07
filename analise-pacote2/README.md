# Análise dos runs 2A/2B do Pacote 2.0 (2026-12-06)
Logs: `run-belobug-p2-2a.log` (controle) e `...-2b.log` (`VICTORY_PORT_GUARD=1` + `VICTORY_REFRESH_FRONT=1`), `D:\victory-data\`, UTF-16, build `e966028`.
Preparo: `iconv -f UTF-16 -t UTF-8 log | sed 's/\x1b\[[0-9;?]*[A-Za-z]//g'`, juntar linhas que não começam com data, normalizar espaços, gravar `<k>.j` (k = `2a`/`2b`) no diretório de trabalho.
`parse2.py` (módulo: `load(k)`, `attach`, `band`) lê as linhas novas do Pacote 2.0; `an1.py <caminhos>` imprime média/mediana por faixa de draws (ex.: `python3 -I an1.py behind bystage.last_refreshes flush.fin_ms`); `an2.py` lê a linha `title memory by kind` (espera nos guards). Só leem. Cena = janelas de 5 s com `draws > 1000` e `fps < 12`.
