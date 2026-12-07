
## 14. Runs 2A/2B do Pacote 2.0 (2026-12-06): números das linhas novas

Detalhe e veredito em [DESIGN-FASE3-CPU-GPU.md §7.14](DESIGN-FASE3-CPU-GPU.md); scripts em `analise-pacote2/` (`parse2.py`, `an1.py`, `an2.py`). Em cena (`draws > 1000`, `fps < 12`), mediana por segundo: `behind` 33,7 (2A) | 34,8 ms (2B); 61% do tempo `behind` do 2A está nos 10% piores segundos. `sweep` 12,1 | 10,9 ms (quase tudo `resource::let_go_idle`, ~40 ms por execução com a placa em `VRAM Critical`); `last_refreshes` 9,0 → 0,7 e `lists_steps` 1,65 → 2,7 ms, com `refreshes_ahead` 0,2 → 14,7 ms no 2B. Custo dos sub-timers: 0,15–0,19 ms/frame.
