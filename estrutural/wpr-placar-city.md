# Análise WPR: wpr-placar-city.etl (CPU / afinidade / hard faults / disco)

Trace: `D:\victory-data\wpr-placar-city.etl` (1,87 GB). Processo `victory.exe` PID 13592. Somente leitura; intermediários em `<user dir>`.

## 0. Janela real do trace e limitações (leia primeiro)

- O trace dura **244,5 s** (timestamps 0,027 s a 244,497 s), não ~15 s. SampledProfile, HardFault, DiskRead/Write cobrem os 244,5 s inteiros.
- **CSwitch e ReadyThread terminam em 62,9 s** (último CSwitch em 62 898 704 us, e é um `wpr.exe`; confirmado por varredura de máximo). Logo: tempo de CPU exato por CPU/thread, ready time e nº de context switches valem para **0 a 62,9 s**; para os 244,5 s uso SampledProfile (~1 amostra = 1 ms de CPU ocupada: em 0-62,9 s o nº de amostras por CPU bate com o tempo ocupado do CSwitch, p.ex. CPU 2: 48 239 amostras vs 48 080 ms).
- Carga estacionária: por buckets de 5 s a CPU do victory (threads pinadas / workers quentes / resto) fica constante de 0 a 244 s (P≈3,5-4,4k ms/5 s, H≈10-19k, R≈8-12k), então qualquer janela de 15 s dá números parecidos aos abaixo.
- Amostras "Idle" do SampledProfile não representam ociosidade (CPU em halt não é amostrada); por isso uso contagem de amostras não-Idle como tempo ocupado.
- `ThreadName` quase não existe no trace; nome vem do campo da T-DCStart (alguns threads do próprio victory.exe têm nome, os do título aparecem como "Unknown", start = `victory-image-<hash>.dll!0x7ffe6a345ea0`).

## Comandos usados (xperf 10.0.26100)

`xperf -a process/-a cswitch/-a hardfault` não foram usados; o `dumper` bruto funcionou e tem todos os campos (WaitTime, CPU, ReadyThread, HardFault ElapsedTime, DiskRead com DiskSvcTime). Tentativa `-a dumper -target machine` falhou (opção inexistente: imprime o help).

```
X="C:/Program Files (x86)/Windows Kits/10/Windows Performance Toolkit/xperf.exe"
# 1) dump completo filtrado por tipo de evento (~25 min; saída ~1,3 GB só de CSwitch)
"$X" -i /d/victory-data/wpr-placar-city.etl -a dumper | awk -F, '{k=$1; gsub(/ /,"",k); if(k=="CSwitch"||k=="ReadyThread"||k=="HardFault"||k=="ThreadName"||k=="T-DCStart"||k=="DiskRead"||k=="DiskReadInit"||k=="DiskWrite"||k=="SampledProfile") print > ("ev_" k ".txt")}'
# 2) CPU/thread/ready: merge por tempo + awk (cs.awk / cs2.awk no scratchpad)
sort -m -s -t, -k2,2n ev_ReadyThread.txt ev_CSwitch.txt | awk -f cs.awk > cs_out.txt
```
`cs.awk`: percorre CSwitch ordenado; mantém por CPU (campo 17 "CPU") o thread atual; intervalo [t_switch_in, próximo CSwitch na mesma CPU] soma CPU ocupada por CPU/processo/thread (Idle = ociosa). Ready time = (CSwitch em que o thread entra) - (ReadyThread desse thread, campo Rdy TID), só para victory.exe. Para "CPUs 8-11 ociosas durante o ready": integral de nº de CPUs ociosas (8-11 e 0-7) entre ReadyThread e o switch-in; considerei só ready >= 100 us. O campo `WaitTime` do CSwitch não foi usado (unidade ambígua).
Hard faults / disco / SampledProfile: awk e perl sobre `ev_HardFault.txt`, `ev_DiskRead.txt`, `ev_SampledProfile.txt` (campos ElapsedTime em us, DiskSvcTime em us).

## 1. Uso de CPU por CPU lógica

### 1a. Exato, janela 0-62,9 s (CSwitch)

| CPU | ocupada | victory.exe | outros |
|---|---|---|---|
| 0 | 62.3% | 49.6% | 12.7% |
| 1 | 60.7% | 50.7% | 10.0% |
| 2 | 76.4% | 67.0% | 9.5% |
| 3 | 76.3% | 67.8% | 8.5% |
| 4 | 52.9% | 40.7% | 12.3% |
| 5 | 54.0% | 40.8% | 13.2% |
| 6 | 65.5% | 53.6% | 11.9% |
| 7 | 67.4% | 57.3% | 10.2% |
| 8 | 53.5% | 35.2% | 18.3% |
| 9 | 56.7% | 42.6% | 14.1% |
| 10 | 78.5% | 60.7% | 17.8% |
| 11 | 75.2% | 62.8% | 12.5% |

Grupos (62,9 s): CPUs 0-7: ocupada 64,5% (victory 53,5% + outros 11,0%); CPUs 8-11: ocupada 65,9% (victory 50,3% + outros 15,6%). Total geral: 65,0% de 12 CPUs (~7,8 CPUs-equivalentes). Por segundo, victory consome ~4,4 s de CPU nas 8 CPUs baixas e ~2,1 s nas 4 altas (estável).

### 1b. Trace inteiro 244,5 s (SampledProfile, amostras não-Idle ≈ ms)

| CPU | ocupada | victory | outros |
|---|---|---|---|
| 0 | 54,4% | 44,4% | 10,0% |
| 1 | 54,1% | 45,4% | 8,7% |
| 2 | 69,8% | 59,6% | 10,2% |
| 3 | 69,8% | 59,9% | 9,9% |
| 4 | 47,9% | 35,6% | 12,4% |
| 5 | 48,5% | 36,4% | 12,0% |
| 6 | 58,0% | 47,0% | 11,0% |
| 7 | 60,0% | 50,7% | 9,3% |
| 8 | 46,1% | 30,7% | 15,5% |
| 9 | 49,9% | 37,0% | 12,9% |
| 10 | 72,0% | 53,4% | 18,7% |
| 11 | 68,5% | 55,0% | 13,5% |

CPUs 0-7: 57,8% ocupada (victory 47,3%); CPUs 8-11: 59,1% (victory 44,0%). Média geral 58,3% (6,99 CPUs-equivalentes); victory.exe 1 356 789 ms = 5,55 CPUs-eq, ~79% de toda a CPU ocupada.

**Conclusões item 1**
- **Não está saturada**: 58-65% médios, nenhuma CPU passa de ~79% (CSwitch) / 72% (amostras). Existem lacunas ociosas, mas pequenas por janela curta (ver item 3).
- **CPUs 8-11 NÃO estão subutilizadas** em relação a 0-7: 59,1% vs 57,8% (trace todo), 65,9% vs 64,5% (0-62,9 s). Elas recebem mais "outros" processos (15,6% vs 11,0%) e menos victory (50% vs 53,5%), mas a soma é igual. O desbalanceamento real é por core físico: cores 1 (CPUs 2-3) e 5 (CPUs 10-11) ~70-78%; cores 2 (CPUs 4-5) e 4 (CPUs 8-9) ~46-57%.
- Distribuição da carga: 7 threads "quentes" do título (5236, 11860, 5816, 5076, 1724, 10808, 8496; não-pinados, rodam nas 12 CPUs) consomem 28-39 s cada em 62,9 s (soma 227 s = 3,6 cores-eq); no trace todo 85-163 s cada. Os 7 juntos fazem ~16-19k ms por 5 s, constante ao longo dos 244 s. As 8 pinadas somam só 50,9 s em 62,9 s (0,8 core-eq).
- Perfil dos quentes (SampledProfile, módulo): 5236 = dll do título 54% + victory.exe 30% + vcruntime140 8%; 11860/5816/5076/1724/10808 = victory.exe ~45% + amdxc64.dll ~17% + dll do título ~12% + D3D12Core ~7% (compilação/driver D3D12 em workers); 8496 = victory.exe 36% + ntoskrnl 27% + amdxc64 13% + ntdll 9% (+ dxgmms2).

## 2. Por thread de victory.exe (top 30 por CPU em 0-62,9 s)

CPU, CSwitch, ready: exatos em 0-62,9 s. "Amostras" = ms de CPU no trace todo (244,5 s). "% 8-11" = fração do tempo de CPU do thread rodado nas CPUs lógicas 8-11. Total de 100 threads victory.exe com CSwitch. As 8 pinadas marcadas **PIN** (todas 0% em 8-11, confirma a afinidade 0xff).

| TID | pin | nome | CPU ms (0-62,9 s) | amostras ms (244 s) | CSwitch | ready ms | ready max ms | % tempo em CPU 8-11 |
|---|---|---|---|---|---|---|---|---|
| 5236 |  | title-thread (dll 0x...5ea0) | 39033 | 162539 | 23314 | 224 | 0.2 | 54% |
| 11860 |  | title-thread (dll 0x...5ea0) | 33357 | 98848 | 53736 | 892 | 5.7 | 40% |
| 5816 |  | title-thread (dll 0x...5ea0) | 32254 | 95932 | 53817 | 1291 | 8.0 | 32% |
| 5076 |  | title-thread (dll 0x...5ea0) | 31830 | 97144 | 54804 | 1300 | 6.0 | 36% |
| 1724 |  | title-thread (dll 0x...5ea0) | 31508 | 95989 | 54637 | 1327 | 6.6 | 31% |
| 10808 |  | title-thread (dll 0x...5ea0) | 31139 | 95150 | 54132 | 1352 | 6.5 | 33% |
| 8496 |  | title-thread (dll 0x...5ea0) | 28270 | 85100 | 101607 | 1045 | 0.6 | 27% |
| 5836 |  | victory-relay | 12343 | 39211 | 42318 | 1122 | 5.6 | 34% |
| 11356 | PIN | title-thread (dll 0x...5ea0) | 8875 | 28747 | 56322 | 986 | 5.2 | 0% |
| 13352 |  | victory XMA decoder | 8155 | 39885 | 47081 | 2437 | 7.1 | 36% |
| 10920 |  | victory-heap-sync | 8043 | 22317 | 67678 | 2882 | 7.4 | 28% |
| 10404 |  | victory-wide-3 | 7715 | 23870 | 60531 | 1820 | 4.8 | 45% |
| 6340 |  | victory-wide-2 | 7680 | 23686 | 60927 | 1836 | 5.3 | 40% |
| 14828 |  | victory-wide-1 | 7650 | 23836 | 58636 | 2204 | 7.7 | 27% |
| 12036 | PIN | title-thread (dll 0x...5ea0) | 7646 | 25690 | 52553 | 1540 | 5.2 | 0% |
| 15908 |  | victory-wide-0 | 7610 | 23592 | 58062 | 2243 | 7.7 | 27% |
| 8540 |  | title-thread (dll 0x...5ea0) | 7064 | 25571 | 13124 | 154 | 1.9 | 58% |
| 12848 | PIN | title-thread (dll 0x...5ea0) | 6892 | 23399 | 49593 | 1813 | 5.5 | 0% |
| 11436 |  | victory-late-wait | 6722 | 18329 | 64746 | 1983 | 6.5 | 37% |
| 16168 | PIN | title-thread (dll 0x...5ea0) | 6568 | 22019 | 43375 | 1267 | 5.9 | 0% |
| 5912 | PIN | title-thread (dll 0x...5ea0) | 6084 | 20825 | 45921 | 2267 | 5.7 | 0% |
| 6172 | PIN | title-thread (dll 0x...5ea0) | 5937 | 19950 | 40889 | 1711 | 5.9 | 0% |
| 8804 |  | title-thread (dll 0x...5ea0) | 5176 | 15710 | 16499 | 149 | 2.6 | 79% |
| 12812 | PIN | title-thread (dll 0x...5ea0) | 5106 | 16902 | 43327 | 2985 | 5.9 | 0% |
| 14736 |  | title-thread (dll 0x...5ea0) | 3883 | 11728 | 11507 | 796 | 4.2 | 9% |
| 2108 |  | victory-aside | 3854 | 12716 | 13314 | 267 | 6.3 | 49% |
| 10856 | PIN | title-thread (dll 0x...5ea0) | 3798 | 11131 | 37117 | 3806 | 5.9 | 0% |
| 14324 |  | title-thread (dll 0x...5ea0) | 3664 | 10941 | 14195 | 1335 | 4.9 | 44% |
| 13740 |  | title-thread (dll 0x...5ea0) | 3188 | 9175 | 12601 | 1657 | 4.9 | 34% |
| 13908 |  | title-thread (dll 0x...5ea0) | 3034 | 8605 | 11127 | 1571 | 5.3 | 8% |

Observações: os 8 pinados só rodaram em CPUs 0-7 (nenhum switch em 8-11). Distribuição por par: 12036, 12848, 5912, 12812, 10856 concentram em CPUs 0-3 (cores 0-1: ~85-90% do tempo); 16168 e 6172 em 4-7 (~80-90%); 11356 em 6-7 (~56%) e 0-5 resto. Ou seja, mesmo com 4 cores permitidos, os 8 pinados se empilham em 2 cores (CPUs 0-3) ou em CPUs 4-7 conforme o thread. Nomes disponíveis: 5836 `victory-relay`, 13352 `victory XMA decoder`, 10920 `victory-heap-sync`; hot workers 10404/6340/14828/15908/11436/2108/4760 têm start `victory.exe!0x...84c0` (threads do runtime do victory, nome não registrado nesses casos). Pipelines: 7560/1232/11204 = `victory-pipelines-2/0/1`; 7888/4560 = `dstorage 1/9`.

## 3. Ready time: 8 pinados vs demais (0-62,9 s)

| grupo | threads | CPU | context switches | ready total | ready/CPU | ready médio por wake | ready total (>=100 us) |
|---|---|---|---|---|---|---|---|
| 8 pinados | 8 | 50,9 s | 369 097 | **16,4 s** | 32% | 48 us | 11,4 s |
| outros victory.exe | 92 | 344,6 s | 1 217 311 | 45,5 s | 13% | 51 us | 33,9 s |

- Ready por thread pinado (ms): 11356 986, 12036 1540, 12848 1813, 5912 2267, 12812 2985, 16168 1267, 6172 1711, **10856 3806**. Máx individual ~5-6 ms (quantum).
- Em média 0,27 thread pinado em estado "pronto esperando CPU" por segundo (readyPin ≈ 250-330 ms/s, constante), vs ≈ 0,7 s/s dos demais victory.
- O ready médio por wake é igual entre pinados e outros (~50 us): a afinidade não gera atrasos maiores por evento; os pinados têm ready/CPU maior porque acordam muito (~140 us de CPU por execução vs ~283 us dos outros).
- **CPUs 8-11 ociosas durante o ready dos pinados?** Em intervalos de ready >= 100 us (11,4 s no total): CPU-ms ociosas nas CPUs 8-11 = 671 ms (média 0,06 das 4 CPUs ociosa = 5,9%); nas CPUs 0-7 = 59 ms (0,5%). Ou seja, quase nunca há CPU 8-11 livre enquanto um pinado espera; e as 0-7 estão ainda mais cheias. No instante exato do ReadyThread (inclui esperas curtas), em média 0,46 das 4 CPUs 8-11 (11,5%) e 0,91 das 8 CPUs 0-7 (11,4%) estavam ociosas, taxa idêntica por CPU. Conclusão: a restrição de afinidade tem custo mensurável mas pequeno (poucos ms de ready tail), e liberá-los para 8-11 só ajudaria em ~6% do tempo de espera, porque as 4 CPUs altas também estão ocupadas pelos workers quentes e outros processos.

## 4. Hard faults (trace todo 244,5 s)

victory.exe: **11 866 hard faults**, soma de ElapsedTime **67,4 s** (latências somadas entre threads; não é tempo de relógio). Outros processos: TextInputHost 3 442, wpr.exe 2 687+1 971, MemCompression 2 359, explorer 1 592, OneDrive 1 326. Só na janela 0-62,9 s: 1 074 faults / 6,2 s (a taxa de faults sobe depois de 62,9 s).

Por arquivo (victory.exe, n / soma ElapsedTime): `pagefile.sys` 5 306 / 41,9 s; `victory-image-<hash>.dll` 3 595 / 20,2 s; `amdxc64.dll` 1 585 / 2,0 s; `victory.exe` 514 / 1,4 s; D3D12Core 144 / 0,35 s; resto desprezível.

Pinados vs demais (victory.exe):
| grupo | faults | tempo somado | pagefile | victory-image.dll | outros |
|---|---|---|---|---|---|
| 8 pinados | 3 828 (32%) | 28,7 s (43%) | 1 223 / 12,4 s | 2 592 / 16,3 s | exe 13 |
| outros | 8 038 | 38,7 s | 4 083 / 29,4 s | 1 060 / 4,1 s | gpu-dll 1 954 / 2,7 s, exe 501, oth 440 |

Por thread (top, n / ms somados / máx ms / pagefile-dll-outros):
| TID | n | ms | máx | pf/dll/oth |
|---|---|---|---|---|
| 7560 `victory-pipelines-2` | 1 876 | 1 755 | 116 | 124/1562/190 |
| 11356 **PIN** | 755 | 4 513 | 257 | 222/533/0 |
| 12036 **PIN** | 647 | 5 236 | 263 | 212/435/0 |
| 5912 **PIN** | 546 | 5 736 | 885 | 158/388/0 |
| 12848 **PIN** | 540 | 3 148 | 228 | 155/385/0 |
| 16168 **PIN** | 423 | 3 161 | 265 | 164/259/0 |
| 6172 **PIN** | 378 | 2 426 | 259 | 166/212/0 |
| 12812 **PIN** | 349 | 3 113 | 275 | 88/261/0 |
| 8804 | 328 | 807 | 54 | 45/283/0 |
| 1232 `victory-pipelines-0` | 311 | 519 | 53 | 82/167/62 |
| 11204 `victory-pipelines-1` | 308 | 653 | 207 | 55/147/106 |
| 5236 (quente) | 277 | 2 751 | 233 | 251/26/0 |
| 10808 (quente) | 232 | 1 570 | 241 | 116/114/2 |
| 11860 (quente) | 205 | 1 808 | 232 | 185/20/0 |
| 10856 **PIN** | 190 | 1 395 | 184 | 58/132/0 |

Leitura: os 8 pinados (threads de gravação/submissão do título) são os que mais pagam hard fault em tempo (28,7 s somados, faults de 200-885 ms), 2/3 deles na dll `victory-image` (código do título, paginado de volta do cache D:\victory-data\cache-belobug\images) e 1/3 em pagefile; os faults de pagefile dominam em tempo (41,9 s de 67,4 s) com ~7,9 ms/fault. Pressão de RAM é o fato central (MemCompression, pagefile).

## 5. DiskIO (trace todo 244,5 s, disco 0 único)

- **Leituras**: 98 119 IOs, **3 487 MB** = **14,3 MB/s médios** (pico 65,6 MB em um segundo, bucket 88 s). victory.exe 63 041 IOs / 2 473 MB (71%); outros 35 078 / 1 015 MB (svchost.exe 284 MB, System 161, MemCompression 120, TextInputHost 87).
- Tamanhos: <16 KB 48 690 IOs; 16-64 KB 33 512; 64-256 KB 14 086; 256 KB-1 MB 1 628; >=1 MB 203.
- Latência de leitura (ElapsedTime total): média 7,9 ms, p50 4,2 ms, p95 17,8 ms, p99 90 ms, máx 1 753 ms. DiskSvcTime médio ≈ 1,0 ms; **fila (Elapsed - Svc) média ≈ 7,0 ms**, ou seja ~88% da latência é fila, não o device. victory.exe: média 9,8 ms (p50 6,5; p95 21,1; p99 106; máx 989 ms; fila 8,7 ms); outros: média 4,6 ms (p50 0,6 ms).
- Arquivos lidos por victory.exe: `levels.rpf` 692 MB (12 133 IOs, 7,8 ms), pagefile.sys 243 MB (5 306, 7,7 ms), `anim.rpf` 134 MB, `ttdb_vehicles.ttpf` 115 MB (15,7 ms), `movies.rpf` 95 MB, cache `victory-image...dll` 85 MB (3 595 IOs, 5,5 ms), `audio.rpf` 83 MB (18,2 ms), terrain ttpf ~64+58 MB.
- **Escritas**: 4 013 IOs, 1 862 MB, latência média 6,9 ms (maioria de System/pagefile e logs).
- Leitura por segundo nos primeiros 4 s: 30/21/25/34 MB (carga inicial), depois tipicamente 0,1-30 MB/s, com picos 45-66 MB/s entre 82-90 s.
