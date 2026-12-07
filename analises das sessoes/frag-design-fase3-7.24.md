### 7.24 `WaveSize(32)` nos CS wave64, FP16 e limiar do `dxc_opt`: o que o RGP da cidade mostra (análise offline, 2026-12-06; sem código no jogo, sem run; scripts em `analise-wave/`)

**Pergunta (vinda de outra seção do usuário):** forçar `WaveSize(32)` (ou `(32,64)`) nos CS nativos wave64 reduz o custo na RX 5600 XT? **Veredito: não vale como item do Passo 4.** O teto é ~2,5 ms de tempo de GPU (provavelmente menos), com risco de correção alto. O RGA não foi rodado, e o motivo está no fim.

**1. A premissa de código está errada pela metade.**
* `emit/lower.rs:1888`: a redução 64→32 só liga com `host_max_wave() == 32`. Confere. Na RX 5600 XT (`min=32, max=64`) ela não roda.
* `container.rs:219`: `WaveSize(n,n)` só sai se `p.wave_size` for `Some`; senão grava `(0, u32::MAX)` e **o driver escolhe**. `lower.rs:~1988` só põe `Some(wave)` quando `console_lanes || (one_wave && lds>0)`. Ou seja, **não é "todo CS wave64 forçado em `WaveSize(64)`"**: só os que têm lógica entre lanes ou LDS compartilhado sem barreira.
* Corpus `shader-save-belobug` (1.107 CS): 561 sem `WaveSize`, 374 com `(32,32)`, 172 com `(64,64)`.

**2. Quanto da cidade roda em wave64 (metadado PAL do `capture-city-a1ce1f4.rgp`).**
* 2.126 CS: **1.937 wave32, 189 wave64 (8,9%)**. Os top VGPR-bound (197/150/110/256) já são wave32.
* Posse de tempo no frame 8734 (ver ressalva abaixo): CS nativo 36,35 ms = 29,42 wave32 + **6,92 wave64**; MeshCS/Convert wave64 = 1,39 ms. **Total wave64 ≈ 8,3 ms de ~103 ms de fila ocupada.**
* Um único shader tem 2,53 ms (203 dispatches de ~12,5 us, grupo de 64 threads = 1 wave, 701 instruções, 26 VGPR, LDS + `v_readlane` + DPP, sem `s_barrier`). Com wave32 viraria 2 waves por grupo mais barreira; VGPR 26 não limita ocupação. Sem ganho esperado.
* **Ressalva:** "posse" = tempo atribuído ao último evento antes, inclui drenagem de barreira. Um shader de 179 instruções e 7 VGPR aparece com 5,4 ms. Os ms acima são teto, não custo de execução.

**3. Por que esses 189 são wave64 (ISA gfx1010 de cada um, `llvm-objdump`).** Nenhum é "limpo": 163 têm `v_readlane`/`v_mbcnt`/DPP/`permlane` (cruzam metades da wave) e 26 só LDS sem `s_barrier`. É o que `lower.rs:1860-1990` prevê. Forçar wave32 quebra: `v_mbcnt` e `v_readlane` com lane ≥ 32, máscaras como número, LDS compartilhado dentro da wave do console.

**4. A alternativa que já existe no código (e o que ela custa).** Com `host_max_wave()==32` o tradutor roda esses programas em waves de 32 com 2 dwords de LDS de troca por wave do console e barreira de grupo antes de cada acesso LDS (`lower.rs:1888-1945`, testes `wave64_tests.rs`, só Windows/WARP). Ligar isso em RDNA1 exigiria nova condição (usar `min==32`, não `max==32`), e adiciona LDS e barreiras a shaders que hoje rodam nativos em wave64. Ganho incerto, custo certo.

**5. FP16 / `USE_NATIVE_LOW`.** No ISA dos 364 CS com posse, ponderando por ms: conversões `v_cvt_f16/f32` = 0,3% das instruções, `v_pk_`/`_f16` = 0,1%. Só 2 shaders passam de 10% (0,53 ms com 270 cvt/1.193 instr; 0,65 ms com 53/3.127). **Oportunidade < 1 ms**, e muda arredondamento. Não vale.

**6. `dxc_opt` (`emit/dxc_opt.rs:47`: `back_edges>=1 && blocks>=64 && phis>=80`).** Não medido. Já existe `VICTORY_DXC_OPT=all` (sem código). Candidatos naturais são os grandes lineares do top: 31.061 instr/197 VGPR (1,15 ms), 71.155 instr/256 VGPR (0,57 ms), 5.207 instr/150 VGPR (0,78 ms), 8.664 instr/110 VGPR (1,08 ms). Veredito anterior (§5 RGP): 1–2 ms.

**7. Por que o RGA não foi rodado.** O corpus `shader-save-belobug` é anterior à build atual: só 21 dos 189 CS wave64 (0,64 ms no total) e 7 dos 60 maiores CS nativos estão nele, nenhum dos pesados. A ligação RGP→arquivo é exata: `api_shader_hash` (lo,hi) do RGP = bytes[4:20] do DXBC salvo com as metades trocadas. Sem os `.cdxil` dos pesados não há o que compilar. Eu montei uma ferramenta local (`analise-wave/wt`) que traduz `.cdxil` com `set_host_max_wave(32|64)`, compila no Linux e valida o caminho.

**Próximo passo, só se o usuário quiser fechar com número de RGA:** 1 boot da cidade com `$env:VICTORY_SHADER_SAVE="D:\victory-data\shader-save-city"` (diretório novo, sem interpretar fps), depois RGA gfx1010 nos ~12 CS mais caros em: (a) `dxc_opt` selective x `all`; (b) wave32 com troca x wave64, para os wave64 do top. Nenhum exe novo.
