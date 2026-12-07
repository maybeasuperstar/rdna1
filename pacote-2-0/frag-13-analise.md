

## 15. Fix de `resource::let_go_idle` e Run 2C (`2026-12-06`, `fase3-passo2-cpu` `61cc2e5`)

O `sweep` de ~40 ms por execução (§14) era a varredura de `resource::let_go_idle` sob `VRAM Critical`. Fix atrás de `VICTORY_LET_GO_FAST` (ligada; `=0` desliga): texturas sem cópia no host saem de `by_age` (flag `has_host` sob o lock de `made`, no lugar de `gone`, que nunca zera), `clean_kept` só roda quando algo lê o que ele acha (1 olhada em 64 para o relatório `kept`), e `HOST_WRITTEN`/`PIECES` são consultados para o que vai ser largado. Sub-timers novos por parte (`LetScan/LetClean/LetBlocks/LetMain/LetLow`). **Não medido no jogo.** Run 2C: `PORT_GUARD=1` + `SWEEP_NO_SETTLE=1`, sem `REFRESH_FRONT`. Critério e detalhe: `DESIGN-FASE3-CPU-GPU.md §7.15`.
