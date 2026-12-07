# DESIGN-JANELAS-RAM.md — cortar a memória nossa (janelas e vizinhas) sem repetir o que já falhou

> **Data:** `2026-11-30` · **Estado:** só desenho; nenhum código editado. Base: `rdna1` @ `bfaa455` (`D:\victory-belobug`).
> **Fontes:** ROADMAP #81 (`run-belobug-mem-release.log` + `mem-run.csv`), #79 (WPR), B3.1b (`ROADMAP.md:236-237`), `DOCUMENTACAO.md` §9.9, e a leitura de `shadow.rs`, `port.rs`, `inplace.rs`, `residency.rs`, `host/shared_pressure.rs`, `host.rs::sweep`.
> **Regra 1:** nada abaixo é aplicado sem sua escolha de pacote. Um run por pacote pronto; você pilota o barco.

## 1. Resposta curta

"Cortar as janelas duplicadas de ~2,4 GB" **não é um corte único e barato**. As janelas são cópias da memória do título que a placa precisa ler (o D3D12 não lê endereço virtual do título), estão quase todas **em uso** (nenhuma fica ociosa no mundo) e três atalhos já foram tentados e descartados (§3). O que o run #81 acrescenta de novo:

1. **O freio de pressão nunca liga no barco.** Ele é medido pelo budget compartilhado do DXGI (80% de 7.474 MB = 5.979 MB). A compartilhada ficou em **5,5 GB (74%)** o tempo todo, mas a **RAM livre era 711 MB**. O PC está no limite pela RAM física, não pelo budget. Resultado: `bury_lag` 64, teto de `scratch` em 1 GiB, `send_spare` 544 MB, `trim_free` desligado — tudo no modo "folgado". Os mecanismos que olham a RAM física (`VICTORY_RESIDENCY`, `VICTORY_WINDOW_BUDGET_MB`) estão **desligados na base**.
2. **Não sabemos o valor de 1 GB.** O CSV não mostra correlação fps × páginas lidas dentro do barco. Antes de investir em cortes caros, medir quanto um GB a mais ou a menos muda `pages_in` e fps.

Ordem proposta: **F0 (medir o valor, sem código) → F1 (gatilho por RAM física, pouco código, ~0,5–0,8 GB fora das janelas) → F2 (janelas menores sem duplicar, médio) → F3 (só se F0–F2 pedirem)**.

## 2. O que as janelas são (código, para ninguém reabrir)

- `shadow.rs::loose()` entrega a cópia da janela de memória do título fora de buffers; `make_loose()` a cria. Cada janela é **um buffer committed de 4 MiB** (`WINDOW`, grade padrão) na memória do PC (`host.shared_buffer`), preenchido pela CPU só nos trechos pedidos (`put_changed`, `word_runs`).
- Só **um lado** por janela na base (`VICTORY_CARD_WINDOWS_MB=0`, `VICTORY_WINDOWS_OWN` off): o buffer compartilhado é o que a placa lê. Não há duplicação CPU×placa a cortar.
- A janela "duplica" porque o título mantém a memória (page pool em seções, 2,24 GB) e nós mantemos a cópia. A placa lê a cópia.
- **Perguntas por endereço sem tamanho** (`unsized_ask`, views raiz) levam a janela do início da célula de 4 MiB ao fim: o que está abaixo do menor endereço pedido na célula é memória zerada que ninguém lê (run 65: 513 de 782 janelas, 2.052 MB; de 3.236 MB de janelas, 1.988 MB chegaram a ser copiados).
- Quem segura uma janela: tabela `LOOSE` + listas ainda não resetadas + **slots do heap de views** (`HostHeap::kept`) + passada no heap. `let_go_idle` só solta o que **só a tabela** segura e ficou ocioso (`shadow.rs:3237`). Por isso `VICTORY_WINDOW_BUDGET_MB` e o sweep não rendem (B3.1b: 717 de 742 mostradas por slots).

### Medido no run #81 (release, sem relatório por categoria)
Único relatório de pressão (22:57:39): 574 janelas = 2.420 MB; `shadow` 3.035 MB; `send_spare` 544; `mesh` 212 (retiring 148); `scratch` 142; `spare` 124; `staging` 58 MB. Compartilhada total 6,05 GB naquele instante e ~5,5 GB no barco.

## 3. Já tentado e descartado (não repetir)

| Alavanca | Resultado | Fonte |
|---|---|---|
| `VICTORY_INPLACE=1` (abrir a memória do título como heap, sem cópia) | cobre ~12% (340 MB de 2,76 GB); a page pool é seção **reservada**, recusada; abrir trava as páginas e a compartilhada **sobe 0,4–0,5 GB** | B3.1b, §9.9 |
| Ampliar o renderer port 1 além de 4 GiB | hoje vale só para os 185 MB abaixo de 4 GiB (`port.rs` `wanted`: `end <= 1<<32`); acima disso a page pool tem páginas não mapeadas, então `committed()` falha e a janela de 4 MiB não abre inteira | `port.rs:105-109`, censo `inplace` |
| `SEC_COMMIT` na page pool do `xmem` | commitaria ~4,7 GB de seções num PC de 16 GB | §9.9 |
| `WINDOW_KB=1024` **+** `WINDOW_TAILS=1` **juntos** | compartilhada **+1,5–2 GB** → OOM em 85 s. **Nunca isolados** (a nota do ROADMAP #199 mistura os dois) | B3.0 |
| Sweep / `WINDOW_BUDGET_MB` | só soltam ocioso; no mundo nada fica ocioso | B3.1b, M4a |
| Buffer reservado (tiles) para commit só do que se lê | `Map` não vale para recurso reservado e `UpdateTileMappings` em heap L0 de host derrubou o device em outro teste (`inplace.rs`: "REMOVE THE DEVICE") | `inplace.rs:28-36` |

## 4. Plano em fases

### F0 — Medir o valor de 1 GB (sem código no `victory`; só script em `tools\`)
Objetivo: saber se vale cortar e quanto esperar. Duas medidas por dose, no barco, 3 min, com o `mem-sampler.ps1` ao lado, na mesma rota do save:

1. **Dose-resposta com lastro:** `tools\ram-ballast.ps1 -Mb 512` e `-Mb 1024` (aloca e **toca** a memória, `VirtualLock` opcional para forçar residência). Se `pages_in` e/ou fps mudam em escada, então 1 GB livre vale o que a escada indicar; se não mudam, **parar a frente de RAM** e voltar à GPU/título.
2. **Controle:** repetir o run base sem lastro duas vezes (a variação de rota entre runs é de ~±0,5 fps; sem dois controles não se lê efeito de 0,3 fps).

Métricas, nesta ordem: `pages_in` médio (contínua, pouco ruidosa), faults, fps/ms por frame, "memória nova esperada" (soma de threads, #81). Lembrete do #66: tempo de thread ≠ cadeia crítica; a decisão é pelo fps no `release`.

*Alternativa sem lastro:* fechar programas em segundo plano (antes do jogo havia ~3,5 GB em uso por outros processos). Dá o limite superior do ganho, mas não dá dose.

### F1 — Gatilho por RAM física (pouco código; ataca o que NÃO é janela) — IMPLEMENTADO (#83) e DESCARTADO no run (#84: a RAM livre não sobe, o fps cai por churn; padrão 0)
Hoje: `shared_pressure::update(video)` (`host/shared_pressure.rs:56`) liga `PRESSURED` só com `shared_used >= 80%` do budget DXGI. Proposta: somar **ou** `available_physical_ram() < 1,5 GiB` (entra) / `>= 2,5 GiB` (sai), com histerese e amostra de 1 s no `sweep` (já existe `ram_sample()` em `host.rs:488`).

O que isso liga (já existe e já foi testado a 80% do budget): `trim_spare_chunks()` + `send::trim()`, `bury_lag` 16, teto de spare do `scratch` em 32 MiB, janelas ociosas por 1 s/2 frames, texturas em `prefetch_limit`. **Alvo medido:** `send_spare` 544 + `spare` 124 + `scratch` 142 + `mesh retiring` 148 ≈ **0,5–0,9 GB** (sem tocar em janela em uso).

Riscos e como segurar:
- **Churn** (liberar e recriar a cada frame): foi exatamente o erro do `mesh_free` (35.780 chunks). Manter `trim_free` fora; só `trim_free_floor`. Chave `VICTORY_RAM_PRESSURE_MB` (0 = como antes) para A/B no mesmo binário.
- Texturas: `prefetch_limit` menor atrasa a chegada. Aceitável se o `tex_wait` não passar da base (2,9 k).
- Teste offline: função pura `ram_low(avail, previous)` com histerese (3 testes, como `ram_band_*`); `shared_pressure` já tem testes de limiar.

Critério de sucesso do F1: RAM livre mediana ≥ 1,5 GB no barco, `pages_in` −30% ou mais, fps ≥ base, 0 erro.

### F2 — Janelas menores sem duplicar (médio; só se F0 mostrar valor e F1 não bastar)
Teto realista: ~1,2 GB só do que está **abaixo do menor endereço lido** de cada célula (run 65), e menos na prática. Dois problemas separados que o B3.0 misturou:

- **F2a — `WINDOW_TAILS=1` sozinho (teste sem código): RODADO E DESCARTADO (ROADMAP #91: compartilhada igual, GPU ~2×, ~3,4 fps).** um run `release` com só essa chave e o sampler. O B3.0 mudou duas chaves ao mesmo tempo (`WINDOW_KB=1024` fatia as janelas e multiplica sobreposições); `TAILS` sozinho nunca foi medido. Ler `window_cover()`/linhas de janelas no `diag` se houver OOM.
- **F2b — memória do menor pedido por célula (pouco código, só se F2a mostrar duplicação):** a causa da duplicação é "um pedido mais baixo depois cria uma cauda maior" enquanto a menor ainda é segurada por slots/listas. Em `shadow.rs::loose()` guardar, **fora do `LOOSE`** (um `BTreeMap<célula, menor_pedido>` que sobrevive à janela), o menor endereço já pedido em cada célula de 4 MiB; ao criar uma cauda, começar no `min(pedido atual, menor lembrado)` arredondado ao `TAIL_STEP`. Assim a cauda "certa" nasce na primeira vez e a duplicação cai a casos raros (memória do título que muda de padrão). Invariantes a preservar: `note()` e `insert` sob `LOOSE.write()` (comentário de `let_go_idle`), `LOOSE_MAKING` por chave `(start, len)`.
  - Testes: `tail_of`/`longest_tail`/`holder` já têm funções puras; acrescentar caso "pedido baixo depois de alto reaproveita a cauda lembrada" e o teste de concorrência existente (6 threads, uma cópia) com cauda.
  - Medida: `window_cover()` (diag) contra bytes de janelas: a diferença é a duplicação; meta < 5%.

### F3 — Só se pedirem
- **Soltar slots obsoletos:** o heap de views segura janelas por slots que o título não lê mais; como as janelas estão "em uso" só por segurar, um prazo de slot sem leitura abriria elegibilidade ao sweep. Exige provar que nenhum draw lê o slot depois (risco de device removed). Fica por último; precisa do histograma `window_ages` do `diag` (já existe desde M4a) aberto por **shown × held × free**.
- **Compartilhar janelas entre cenas:** não há evidência de janelas repetidas na grade de 4 MiB (cada célula é uma só); descartado.

## 5. Gate offline comum (antes de qualquer run)

```powershell
cargo test -p victory-shader --lib -- --test-threads=1
cargo test -p victory-gpu --lib -- --test-threads=1
cargo clippy --workspace --all-targets
cargo xtask policy
cargo build --release -p victory
```
`shadow.rs` já passa de 6.300 linhas e há teto de 640 KiB/arquivo: código novo do F2 em módulo filho (`shadow/tails.rs`).

## 6. Métricas e pacote de run (a regra "um run por pacote")

| Pacote | Muda | Run | Lê |
|---|---|---|---|
| P0 | só script `ram-ballast.ps1` + 2 controles + 2 doses | 4 runs curtos (3 min no barco) | `pages_in`, faults, fps |
| P1 | F1 (+ `VICTORY_RAM_PRESSURE_MB`) | 1 run `release` com sampler | RAM livre, `pages_in`, `send_spare`, fps, erros |
| P2 | F2a (env) depois F2b | 1 run cada | `shared`, `window_cover`, `pages_in`, fps |

P0 pode vir antes ou em paralelo ao P1; **P0 decide se P1/P2 valem**. Registrar cada run como #82+ no ROADMAP.

## 7. Perguntas abertas

1. Os `mem-sampler` runs acima ficam em `D:\victory-data\mem-run*.csv`; vale ter **um nome por run** (`-Out`) para não sobrescrever.
2. O `diag` com relatório por categoria (M4c) ainda cobre `send_spare`/`scratch`? Conferir se `sysmem.rs` continua somando antes de usar como linha de base do F1.
3. O limiar 1,5 GiB do F1 vem do que vimos (RAM livre 520–1.000 MB no barco); com outros programas fechados o ponto de equilíbrio muda. A chave de ambiente cobre isso.
