# FASE2-ACHADOS.md — O que a Fase 2 (RAM + `DescriptorHeap` no BAR) deixou para a Fase 3

> **Único arquivo da Fase 2 que a Fase 3 precisa ler.** Conclusões, estacionados e condições de reabertura; sem narrativa de run. O detalhe (contrato original, Fase 0 offline, protocolo do F0, tabelas dos logs, patches) está em [`arquivo/fase2/`](arquivo/fase2/) — tabela de onde achar no §7.
> **Fase 2 ENCERRADA em `2026-12-05`.** A Fase 1 ([FASE1-ACHADOS.md](FASE1-ACHADOS.md)) segue valendo: **§2 (invariantes) sem mudança.** Plano macro: [DIAGNOSTICO-ARQUITETURAL-MEMORIA-FPS.md](DIAGNOSTICO-ARQUITETURAL-MEMORIA-FPS.md). Próximo: [DESIGN-FASE3-CPU-GPU.md](DESIGN-FASE3-CPU-GPU.md).
> **Resultado em uma linha:** a Fase 2 não subiu o fps (5,3 fps, igual à base). Cortar RAM nossa não ajuda; o `DescriptorHeap` no BAR e o detile parcial têm teto < 5% do frame. O gargalo que sobra está na Fase 3 (§4).

## 1. Base final (`D:\victory-belobug`, `rdna1`)

| Commit | Conteúdo |
|---|---|
| `a1ce1f4` | Pacote 2.1 "seguro": tetos de RAM em PC pequeno, linha `process memory`, guarda do `before` |

O que entrou em `a1ce1f4` (todos os tetos valem para PC com ≤ 32 GiB de RAM física; este PC tem 15,9 GB):

* **`residency::small_host_ram()`** (`residency.rs`): detecta RAM ≤ 32 GiB **sem** depender de `VICTORY_RESIDENCY=1`.
* **`pool::staging_most()`**: 512 MiB (era 1 GiB) em RAM pequena (`pool.rs`).
* **Limite do scratch** (`SPARE` em `host.rs`, ~l.2195): peças ociosas ficam em `SPARE_MOST` = 128 MiB (em vez de `SPARE_KEPT` = 1 GiB).
* **Buffer de fetch com shrink** (`host.rs`, `fetch_buffer_size` / `fetch_buffer_wrong`): mínimo de 32 MiB, passos de 16 MiB; é refeito se ficar pequeno ou se passar de 64 MiB e o pedido for < 1/8 dele (antes só crescia, pelo resto do processo).
* **Send em RAM**: ficam guardados 192 MiB (era 768; `host/send.rs`) e o buffer novo cresce em passos de 4 MiB, mínimo 8 MiB (era potência de 2).
* **Linha `process memory`** a cada 10 s, incondicional (`vram/mod.rs`, `report_process`): ver §5.
* **Guarda do `Shadow::before`**: o lock de `before` é solto antes de `give_back(bytes)` (antes o guard vivia durante a devolução; `shadow.rs` ~l.3866).

**Chaves novas** (ambas com padrão calculado, só para forçar):

| Chave | Padrão | Efeito |
|---|---|---|
| `VICTORY_SMALL_RAM=0\|1` | `1` se RAM física ≤ 32 GiB | liga/desliga os tetos de RAM pequena |
| `VICTORY_SEND_KEEP_MB=<n>` | `192` (256 com a cópia na placa; 64 sob `shared_pressure`) | MiB de buffers de send guardados entre submissões |

* `TRANSLATOR_VERSION` segue **8** (nada do tradutor mudou na Fase 2).
* **Fora da base:** `Card::staging` continua existindo; o espelho Lazy está só no branch estacionado (§2).
* **Bloco de run:** o oficial de `AGENTS.md` §5 (pools da Fase 1 ligados). `VICTORY_*` nunca é limpo (o save depende de `VICTORY_DATA_DIR`).

## 2. Estacionados (não descartados) — condição para reabrir

| Item | Onde | Por que parou | Reabrir se |
|---|---|---|---|
| **Branch `rdna1-fase2-lazy`** (`7c7aed8`..`68c2c70`, 4 commits sobre `a1ce1f4`) | `crate::lazy` (VirtualAlloc reserve + commit de 64 KiB por VEH no 1º toque) no lado CPU de cópias de placa e snapshots, `Card::staging` removido; `3731c06` retry de memória do send (2 s), `f5b1295` `REFUSED_AT` no relatório de crash, `68c2c70` `lazy::commit_range` antes dos caminhos de kernel | Run `2026-12-04`: 0 ERROR e **sem ganho** (§3); o espelho Lazy ficou 570/570 MiB comitado porque a cópia inicial da janela inteira toca todos os blocos; VEH do processo inteiro é risco sem ganho medido | só com **"copiar só o que é lido"** (a cópia inicial deixar de tocar tudo). Não dar merge sem isso. Backup: [`arquivo/fase2/patches/`](arquivo/fase2/patches/) |
| **Pacote 2.2** (`DescriptorHeap` no BAR de 256 MiB, `TRANSLATOR_VERSION` 8 → 9) | `arquivo/fase2/DESIGN-FASE2-RAM-BAR.md` §4 | Teto **2–5 ms/frame** (1–3%, +0,06 a +0,15 fps); limite duro sem cache 26 ms, não crível. Premissa de latência de descritor (PCIe 3.0, ΔL ≈ 0,8 µs, cadeia de 2 loads) **não medida**. Custo: bump do tradutor, cache de shaders refeito, `lower.rs` perto de 640 KiB, risco ERR-030. Commit não cai (VRAM conta no privado, §3) | um **RGP com instruction timing** do `s_load` de descritor num dos 10 shaders pesados mostrar latência exposta (a opção liga no Radeon Developer Panel, não no `capture-rdts.ps1`) |
| **§3.4** (detile/upload parcial por mip, cap de `STAGING`) | `texture.rs`, `pool.rs` | Teto **≤ 6,8 ms/frame** (≤ 3,6%, +0,2 fps), **realista < 2 ms**. É a parede de textura no preparo (5,3–6,8 ms), da qual o detile é só parte | o preparo de textura passar de ~5% do frame na cadeia crítica |
| `VICTORY_UPLOAD_AHEAD` (detile em thread própria, `texture/ahead.rs`) | desligado por padrão | não está no bloco; fora do escopo da Fase 2 | a Fase 3 tirar o preparo de textura da thread de envio |

## 3. Fatos medidos (fechados; não remedir sem fato novo)

* **F0 (RAM livre × fps):** lastro de 0/1/2/0 GB: fps 4,4 / 5,0 / 8,0 / 4,1; working set do título 10,0 / 4,9 / 3,8 / 5,1 GB; `pages_in/s` 6399 / 3152 / 1680 / 174. Não há escada monotônica de piora (o fps subiu com o lastro), então o critério de reabertura não foi atendido. **RAM livre não sobe fps; a frente "cortar RAM nossa" está encerrada.** Ressalva: as cenas diferiram por fase (carro, brechó, brechó, avenida; 7,1k / 7,6k / 3,6k / 9,5k draws), então a comparação de fps entre fases é fraca; vale a falta de escada. Protocolo: [`arquivo/fase2/F0-PROTOCOLO.md`](arquivo/fase2/F0-PROTOCOLO.md).
* **VRAM comitada conta no `PagefileUsage`** (teste de 1 GiB, `host.uav_buffer`, DEFAULT committed, residente): **+1026–1027 MiB** no privado, +1033–1039 MiB no commit do sistema, WorkingSet +0–1,5 MiB; some ao soltar. Logo **"privado > 16 GB" não é RAM física** (mistura VRAM). Só buffer committed foi medido. Patch: [`arquivo/fase2/patches/vram-commit-1gib-test.patch`](arquivo/fase2/patches/vram-commit-1gib-test.patch).
* **Salto de +6,3 GB na entrada do mundo é ~93% nosso:** em 10 s o privado sobe +6315 MB = DXGI shared L0 +3,4 GB + VRAM do ledger +1,9 GB + espelho Lazy +0,56 GB (5866 MB). O título fica em ~6 GB de privado e quase plano (priv − shared − dedicated: 5,5–6,0 GB por 13 min no F0).
* **Memória do título:** as reservas não comitam; o commit de boot é ~3,85 GB (`xmem.rs:145`) mais ~0,7 GB de páginas físicas `SEC_RESERVE` (`xmem.rs:689`). **Commit sob demanda foi julgado não vale:** ganho ≤ ~2,5 GB de commit e ~0 de RAM física, com risco alto (`watch.rs` VirtualProtect/GetWriteWatch, heaps in place, caminhos de kernel).
* **Pacote 2.1 no run `2026-12-04`: sem ganho vs a base da Fase 1:** shared ~6,0 GB (base 6,04–6,18), `non_local` 5,6, privado 16,7–17,9 GB (base 17–18), **5,3 fps** (base 5,27–5,32). O "antes 6,56 GB" do design estava errado (§7).
* **Frame de ~188 ms (5,0–5,6 fps; logs f0 e f2-p21, n = 8–9 amostras por janela):** CPU de preparo na thread de envio 79–98 ms (41–53%); thread de envio esperando a fila de 48 listas 43–84 ms (23–45%); fila com lista nossa 69–78% do frame. Gargalo **alternado**, não só GPU. A fila ocupada é só teto: no RGP v8 (barco, antes do P2) a GPU executava waves em 57% do frame. Tabelas: [`arquivo/fase2/LOGSTATS-F0-F2P21.md`](arquivo/fase2/LOGSTATS-F0-F2P21.md).

## 4. Achados em aberto, levados para a Fase 3 (sem veredito)

* **Placa sem lista nossa em 22–31% do frame, ~90% disso enquanto a thread de envio prepara** (a placa fica sem trabalho atrás do nosso CPU). Em outros momentos é o contrário: a fila de 48 fica cheia e o CPU espera 43–84 ms (fase 4 do F0, 9,5 mil draws: placa 91% ocupada, CPU esperando 60%). **Cruzar com a cadeia crítica das list calls** (código do título no CPU, ~111 ms; frente "list calls" encerrada sem ganho de fps, mas a cadeia é essa).
* **Caudas de 100–620 ms na espera "title memory to hold still"** (o runtime remapeando a memória do título; linha `texture refreshes per frame`): mediana 0,7–1,1 ms, p90 de 126 ms no f0 inteiro e de 616 ms na fase 1. Não é detile. Causa não identificada.
* **Texturas brancas na entrada do mundo e vegetação piscando** (o usuário vê muito as duas; ERR-034). Pistas: espera de memória no streaming (#123: syscalls de map/unmap lentas sob pressão de RAM; nossa fila dstorage está ok) e o WARN `a texture picked by index changed after its upload` (slots `102069` / `100123`). Sem hipótese confirmada.

## 5. Como ler o log (linhas `release`, `D:\victory-data\*.log`)

Os logs são UTF-16 com cores ANSI: `iconv -f UTF-16LE -t UTF-8 <log> | sed 's/\x1b\[[0-9;?]*[A-Za-z]//g'` (ou `tools/run-summary.sh`).

**`process memory (private commit, resident, page faults since the last line)`**, a cada ~10 s, no log padrão (não depende de `VICTORY_READ_TRACK`):

| Campo | O que é |
|---|---|
| `process_private_mb` | `PagefileUsage` = **commit privado**, MiB. **Inclui a VRAM comitada** e as alocações D3D12 em L0 (teste de 1 GiB), então não é RAM física |
| `working_set_mb` | memória residente (RAM física do processo) |
| `page_faults_total` | faltas de página acumuladas (soft + hard) |
| `page_faults_interval` / `page_faults_per_s` | faltas desde a linha anterior (a 1ª linha conta desde o início) e por segundo; mistura soft e hard |
| `non_local_used_mb` | uso da memória compartilhada (non-local) da DXGI, MiB |
| `uptime_s` | segundos desde o boot |

Para RAM física use `working_set_mb`, não o privado. Para pressão de paginação (hard faults) use o WPR ou o contador `Memory\Pages Input/sec`.

**Linhas de composição do frame** (1 s, médias por frame; a linha `N fps, X ms/frame (…)` sai só a cada ~5 s):

| Linha | Campos que importam |
|---|---|
| `N fps, X ms/frame (… preparing: copies/textures …; Y on the GPU; … copying back)` | `preparing` = CPU de preparo na thread de envio; **`Y on the GPU` = tempo que a thread de envio ESPEROU a placa, não execução da GPU** |
| `the card's clock per frame` | `nothing of ours queued X ms (the card about N% busy)`: % do frame com lista nossa na fila (teto da GPU); `… while the submitting thread was working` = ociosidade atrás do nosso CPU. No início (30 fps, vsync) `idle` pode passar do frame: descartar |
| `submissions sent ahead per frame` / `of the waiting for the card in settles` | `lists in the air` (limite de 48 listas) em contagem e em ms |
| `texture refreshes per frame, all threads` | só aparece com ≥ 1 ms; tempo de **thread** (soma), não de parede; inclui espera do write-watch e "hold still" |
| `descriptor records the title copied into its heap` | sync dos heaps, tempo de thread |

Não existem no `release`: GPU_TIMING, `list calls`, `outside our spans`, `bind: tables`, CPU por thread (precisam do `diag`, `--features diagnostics`). Separar sempre janelas em cena (> 1000 draws/frame) de trechos parados. Logs grandes: subagente com roteiro fechado (o script de extração está em [`arquivo/fase2/scan_logs.py`](arquivo/fase2/scan_logs.py)).

## 6. Lições de processo

* **Comparar sempre com a base medida, não com a lembrada:** o "antes 6,56 GB" de DXGI shared do design não batia com a base da Fase 1 (6,04–6,18); a "queda" esperada não existia.
* **"Blocos nunca tocados" não vale quando a cópia inicial toca tudo:** o espelho Lazy ficou 570/570 MiB comitado porque a cópia inicial da janela inteira toca todos os blocos. Medir o toque real antes de apostar em commit sob demanda.
* **Privado ≠ RAM:** o privado inclui VRAM comitada; medir com `working_set_mb` e `pages_in/s` antes de culpar RAM (teste de 1 GiB).
* **Critério fixo antes do run e cena diferente por fase não decide:** o F0 foi confundido por cena (draws de 3,6k a 9,5k); só o critério "escada monotônica" salvou a leitura.
* **Offline primeiro:** a Fase 0 offline fechou 2.2 e §3.4 sem nenhum run; o teto saiu dos logs e do RGP que já existiam.

## 7. Onde está o detalhe ([`arquivo/fase2/`](arquivo/fase2/))

| Preciso de… | Arquivo e seção |
|---|---|
| Contrato original da Fase 2 (restrições, locks, Pacote 2.1 §3.1–§3.5, Pacote 2.2 §4, bateria de validação) | [DESIGN-FASE2-RAM-BAR.md](arquivo/fase2/DESIGN-FASE2-RAM-BAR.md) §1–§5 |
| Fase 0 offline do 2.2 e do §3.4 (teste de 1 GiB, GPU × CPU, tetos com fonte) | [DESIGN-FASE2-RAM-BAR.md](arquivo/fase2/DESIGN-FASE2-RAM-BAR.md) §6 |
| Protocolo e resultado do F0 (dose-resposta de RAM) | [F0-PROTOCOLO.md](arquivo/fase2/F0-PROTOCOLO.md) |
| Tabelas completas dos logs f0 e f2-p21 (medianas por janela e por fase, catálogo de famílias de linhas) | [LOGSTATS-F0-F2P21.md](arquivo/fase2/LOGSTATS-F0-F2P21.md) |
| Patches: teste de 1 GiB, Pacote 2.1 completo (com Lazy), `lazy.rs` | [`patches/`](arquivo/fase2/patches/) |
