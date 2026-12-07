

### 7.16 Veredito do Run 2C (`2026-12-06`, build `61cc2e5`, log `run-belobug-p2-2c.log`)

**Validade.** Config correta (`linha:28`; boot: `PORT_GUARD on`, `SWEEP_NO_SETTLE on`, `LET_GO_FAST on`, `REFRESH_FRONT off`, sem WARN de `VICTORY_AB`), 0 `ERROR`, 0 device removed. **Run curto:** 4,25 min no total, 101 s de cena (84 s na banda `8k+`, contra 119 s no 2A e 164 s no 2B), cena mais pesada (mediana 10.145 draws; 2A 9.755; 2B 8.226). Visual: o usuário não relatou nada até aqui (**a confirmar**). Números abaixo: cena (`draws > 1000`, `fps < 12`), 2A | 2B | 2C; análise em `/mnt/project-files/analise-pacote2/` (`an3.py`).

**O que o 2C prova (mecânico, não depende de cena)**
* `sweep` por frame: média **15,1 | 11,4 | 4,8 ms**, máximo 244 | 161 | **20 ms**. Execução cheia do sweep: média 41 | 44 | **17,7 ms**, máximo 487 | 242 | **67 ms**.
* `SweepSettle`: **n = 0** (antes 0,09 e 0,04 por frame, de 70–660 ms): as bolhas acabaram; `SweepNoSettle` 0,04 por frame.
* `PORT_GUARD` fixo: espera no lock dos guards, média 41,0 | 5,9 | **4,4 ms/frame** (mediana 40,3 | 3,7 | 2,4); mecanismo do 0B.0 reproduzido de novo.

**O que o 2C NÃO entrega**
* **Critério `SweepLetResource ≤ ~3 ms` NÃO atendido: 17,7 ms.** Por olhada (~1 por segundo): scan 2,7 ms (~30 mil texturas), `clean_kept` 0,7 em média (44,7 na olhada em 64 que roda inteira; ~16 ms por olhada antes), idle count dos blocos 9,4 ms, laço principal 7,8 ms.
* **O filtro `has_host` não filtrou nada neste jogo:** `LetNoHost = 0` em todas as linhas. `by_age` tem ~26 mil cópias ociosas **com** cópia (de ~30 mil varridas), e só ~77 por olhada saem; as outras são seguradas por slot ou lista (`references`/`strong_count`) e são revistas a cada olhada (~300–360 ns cada em `in_blocks` e no laço principal: `host_wrote`, `try_lock`, `references`, `block_of`). O ganho veio de `clean_kept` (~16 ms) e da reordem de `host_wrote`, não do filtro. A hipótese do §7.15 sobre "texturas sem cópia" estava errada para este jogo.
* `sweep` por frame de 4,8 ms, não ≤ ~2 ms.
* **`behind` típico não caiu.** Banda `8k+`, média | mediana: 2A 102 | 34,4; 2B 63 | 38,3; 2C **76 | 49,0**; p90 (cena toda) 323 | 138 | 183. Os −14 ms do `sweep` (média) foram compensados por `last_refreshes` + `lists_steps` (mediana `8k+`: 10 | 3 | 27 ms; `TexTail` mediana/média 9,2/56 | 1,1/2,8 | 15,0/32,6; refresh de texturas de todas as threads, mediana 16 | 15 | 38 ms).

**`PORT_GUARD` sozinho segura a cauda?** Pelo critério do §7.15: espera do GUARDS ✓; `update_free` mediana 47,8 | 36,7 | 29,5 ms ✓ (média 219 | 63 | 99 ✗); `TexTail` ✗; p90 de `behind` ✗ (183 contra 138). **Não segura como o 2B.** Duas ressalvas: (a) run curto e cena diferente, o que pesa nas medianas; (b) o 2C muda 3 coisas de uma vez sobre o 2A (`PORT_GUARD`, `SWEEP_NO_SETTLE`, fix). **Hipótese não verificada** para a piora de `last_refreshes`/`TexTail`: sem o `settle` do sweep as submissões continuam em voo durante os refreshes, que antes encontravam a placa esvaziada.

**Veredito (proposto):** adotar **`LET_GO_FAST` ligada**, **`SWEEP_NO_SETTLE=1`** (bolhas sumiram; falta confirmar o visual) e **`PORT_GUARD=1`**. `REFRESH_FRONT` **fica como candidato a entrar**: sem ele a cauda e o `TexTail` voltam (evidência: 2B vs 2C), com ele o custo é `refreshes_ahead` (+8 ms de mediana no 2B). Falta uma combinação nunca rodada: **2D = `PORT_GUARD=1` + `REFRESH_FRONT=1` + `SWEEP_NO_SETTLE=1` + `LET_GO_FAST`** (pode servir de linha de base do Passo 3). **Resto do `let_go_idle` (~17 ms por execução):** as ~26 mil cópias seguradas são revistas a cada olhada; candidatos (não feitos): rever só 1 olhada em N, ou guardar o veredito "segurada por slot/lista" por textura até mudar.
