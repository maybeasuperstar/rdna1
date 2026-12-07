# Context notes for the `rdna1` branch (VIctory on an RX 5600 XT)

Working notes from the RDNA1 effort: experiments, dead ends, measurements and
plans. Mostly Portuguese. They are kept so the ideas that were tried (and why they
failed) are not lost; the code is on the `rdna1` branch.

Start with:

- `SUMARIO-IDEIAS.md`: index of every idea and plan, with status.
- `ERROS.md`: error register (what broke, what was tried).
- `ROADMAP.md`, `PLANO-GPU-FPS.md`, `DESIGN-FASE3-CPU-GPU.md`: plans and designs.
- `DIARIO-HISTORICO.md`: run-by-run history.
- `AGENTS.md`: the maintainer's working-context file (not the public one on `rdna1`).

This copy was sanitized: the title's name and executable are written "the title"
/ "the retail executable", shader and pipeline hashes are `<hash>`, and personal
paths are `<user dir>`. Scripts and patches that depended on those values will not
run as is. Local run logs, captures and profiler files are not included.
