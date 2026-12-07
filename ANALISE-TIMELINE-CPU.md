# ANALISE-TIMELINE-CPU.md — Investigação offline do `timeline-lc.210` / `.270` e plano de ação (fora da GPU)

> **STATUS (`2026-11-30`, noite):** o §2A (`shadow::loose`) foi corrigido em `bfaa455`; o WPR do §3 foi rodado (`wpr-boat-release.etl`, ROADMAP #79) e a árvore de decisão caiu na 1ª linha: **hard faults no pagefile** (1.894 faults, 20,7 s, máx 370 ms) = pressão de RAM. O §2B (`HostHeap::textures`) fica para depois dos cortes de memória. **Atualizado (ROADMAP #86):** medido nos 3 relatórios, o comboio só aparece no `.210` (1 vez em 3 frames; teto ~11 ms/frame nessa janela); o "500 ms no `.270`" não se confirma (lá o lock quente é o `texture::Staging::refresh`). Não implementado.

> **Data:** `2026-11-30` · **Escopo:** entender e atacar os `~103–111 ms` fora da GPU na cadeia crítica do frame (HD `1280x720`, barco, base `a04f79c` ~5,3 fps / ~187 ms).
> **Fontes analisadas (100% offline):** `D:\victory-data\timeline-lc.210.txt`, `timeline-lc.210.json`, `timeline-lc.150.txt`, `timeline-lc.270.txt`, `run-belobug-timeline-lc-diag.log`, `D:\victory-belobug\crates\victory-gpu\src\timeline\{hooks.rs,record.rs,report.rs}`, `shadow.rs` e `descriptor/host.rs`.
> **Nota de coordenação:** documento criado à parte para não conflitar com a outra sessão ativa nos shaders/RGA. Não foram feitas edições em `D:\victory-belobug` nem em `AGENTS.md`/`ROADMAP.md`/`PLANO-GPU-FPS.md`.

---

## 1. Achado principal: os `~111 ms` de `outside our spans` NÃO são CPU pesada do jogo

No [timeline-lc.210.txt](file:///D:/victory-data/timeline-lc.210.txt) (3 frames, média `238,8 ms` no `diag`), a cadeia crítica do frame é dominada por **4 bloqueios contínuos** nas threads de gravação/renderização do título (`3152`, `22380`, `6528`, `16764`):

| Thread | Papel no jogo | Bloco `outside our spans` | Momento no `timeline-lc.210` | `ran` (CPU) no frame inteiro | `waited` (embrulhado) |
|---|---|---|---|---|---|
| **`3152`** | Worker de render (acordado por `6528` em `+0x43c421e`) | **`142,84 ms`** | `277,81 → 420,91 ms` | `27,5 ms` / `238,8 ms` | `78,5 ms` |
| **`22380`** | Worker de render (`+0x43c421e`) | **`79,96 ms`** | `580,87 → 661,23 ms` | `32,3 ms` / `238,8 ms` | `82,9 ms` |
| **`6528`** | Coordenador de render (`title-main` espera por ela) | **`72,01 ms`** | `4,80 → 77,33 ms` | `6,9 ms` / `238,8 ms` | `207,4 ms` |
| **`16764`** | Worker de render (`+0x43c421e`) | **`34,62 ms`** | `121,48 → 156,10 ms` | `24,3 ms` / `238,8 ms` | `116,0 ms` |

### Provas forenses extraídas do `.json` + `timeline/hooks.rs`
1. **No bloco de `142,84 ms` da `3152` (`277,81 → 420,91 ms`), o processo inteiro + GPU congelam esperando só a `3152`:**
   - `1120` (submit/Present) dorme `160,20 ms` em `WaitForSingleObject(0x9b4)` esperando `3152` (`265,18 → 425,38 ms`).
   - `6528` dorme `180,81 ms` em `WaitForSingleObject(0x1170)` esperando `3152` (`244,60 → 425,41 ms`).
   - Todos os outros 4 workers (`22380`, `16764`, `18304`, `15744`) e `5544 "title-main"` estão dormindo.
   - A GPU (`tid=0`) termina a `submission 24785` em `279,18 ms` e fica **100% ociosa por ~142 ms**.
   - **E o congelamento acontece NO MEIO da gravação de uma única command list** na `3152`: `list calls` termina em `278,07 ms` (`cpu: 11`) → **142,84 ms de silêncio absoluto** → próximo `list calls` começa em `420,91 ms` (`cpu: 11`), sem nenhum `Close`/`Reset` no meio!
   - O mesmo ocorre na `22380` (`581,83 → 661,88 ms`, `cpu: 7` antes e depois, sem `Close`/`Reset`).
2. **NÃO é CPU nem nenhum wait/lock padrão do Windows:**
   - [timeline/hooks.rs](file:///D:/victory-belobug/crates/victory-gpu/src/timeline/hooks.rs#L107-L213) **já embrulha 28 APIs** (tanto na IAT do título quanto na do `victory.exe`): `WaitForSingleObject[Ex]`, `WaitForMultipleObjects`, `Sleep[Ex]`, `EnterCriticalSection`, `AcquireSRWLockExclusive/Shared`, `WaitOnAddress`, `SleepConditionVariableSRW/CS`, `_Mtx_lock`, `GetWriteWatch`, `VirtualProtect`, `ReadProcessMemory`, `VirtualQuery`, `VirtualAlloc`, `VirtualFree`.
   - Mesmo assim, a `3152` tem `ran = 27,5 ms` + `waited = 78,5 ms` = `106 ms` em um frame de `238,8 ms` — sobram **`~133 ms` fora da CPU** sem passar por nenhuma dessas 28 funções!
3. **A pista decisiva veio da `16764` (`121,48 → 156,10 ms`, `34,62 ms`):**
   - Em `78,59 ms`, `16764` entra em `WaitOnAddress` esperando `self.textures.lock()` dentro de `HostHeap::queue_texture` ([descriptor/host.rs:2695](file:///D:/victory-belobug/crates/victory-gpu/src/descriptor/host.rs#L2695)).
   - Em `121,48 ms`, `16764` acorda (adquire o mutex!). O corpo protegido pelo mutex (`TextureQueue::written` `:1087` / `remove` `:1111`) é uma **operação O(1) em `HashMap` de ~100 ns**!
   - **Mesmo assim, `16764` segura `self.textures.lock()` por `34,62 ms` (`121,48 → 156,10 ms`)**, sem nenhum span nem wait embrulhado, até finalmente soltar em `156,10 ms` e acordar `12800 "victory-heap-sync"`!
   - **Conclusão fortíssima:** uma operação O(1) de 100 ns em memória só pode travar `34,62 ms` fora da CPU se o **kernel do Windows suspendeu a thread no meio de um acesso à memória ou chamada de sistema não-hookada** — **suspeito #1: Hard Page Fault lendo do `D:\pagefile.sys`!** (O processo compromete ~17,6 GB em 16 GB de RAM, com mediana de `3.890` page faults/frame, p75 `6.271`.) Outros candidatos possíveis (a confirmar no ETW): bloqueio dentro de `d3d12core.dll`/`amdxc64.dll` (cujas IATs não são hookadas por `hooks.rs`) ou wait não embrulhado (`WaitForMultipleObjectsEx`, `NtWaitForKeyedEvent`).
4. **Por que o sampler `victory-sample` não gravou a pilha de `3152`/`22380`/`6528`/`16764`:**
   - Em [timeline/record.rs:335-365](file:///D:/victory-belobug/crates/victory-gpu/src/timeline/record.rs#L335-L365), `TITLES: [AtomicU32; 4]` só recebe `title_thread()` na thread de submissão (`1120`). Todas as 524 amostras durante o gap da `3152` foram da `1120` dormindo em `ntdll+0x166464`.

---

## 2. Auditoria 100% offline dos locks (achado concreto já pronto para corrigir)

Além do congelamento acima, o `timeline-lc.210.txt` (e `.270.txt`) revelou dois pontos de contenção importantes no nosso código:

### 2A. BUG REAL DE LOCK: `shadow::loose()` segura `LOOSE.write()` global durante alocação D3D12 (`shadow.rs:5844-5917`)
- **Evidência no `timeline-lc.210.txt` (linhas 638–640 + JSON):**
  - `victory-views-1/2/3` travam **`62,2 ms` cada uma** em `WaitOnAddress at shadow::loose < shadow::lookup < descriptor::host::buffer_copy / make_twinned | ended by 14844 "victory-aside"`.
  - `22380` (worker de render do título!) trava **`40,16 ms`** (`102,68 ms`) no mesmo `shadow::loose < shadow::lookup < descriptor::host::buffer_srv`.
- **Causa exata em [shadow.rs:5844-5917](file:///D:/victory-belobug/crates/victory-gpu/src/shadow.rs#L5844-L5917):**
  ```rust
  let mut map = LOOSE.write().unwrap_or_else(|e| e.into_inner()); // linha 5844 — trava TODOS os leitores globais!
  ...
  if let Some(placed) = crate::port::place_for(...) ...           // linha 5863
  if let Some((buffer, data)) = window_mapped_for(len) ...        // linha 5870 (CreateCommittedResource)
  let (buffer, data) = host()?.shared_buffer(len)?;               // linha 5882 (CreateCommittedResource 4 MiB + Map + wait_resident: 10–65 ms!)
  let (buffer, card) = match window_card_for(len) { ... };        // linha 5886 (2º CreateCommittedResource!)
  ```
- **Por que é grave:** qualquer thread (`victory-aside`, `victory-views`, ou worker de render) que precisa criar **uma** janela nova de 4 MiB bloqueia `LOOSE.read()` em **todas** as outras threads do processo (inclusive as threads de gravação do título que só querem ler uma janela que já existe!) por até `40–65 ms`!
- **Como corrigir (100% offline, baixo risco, sem mudar comportamento):**
  1. Segurar `LOOSE.write()` apenas para checar se `(start, len)` já existe ou já está sendo criado.
  2. **Soltar `LOOSE.write()` ANTES** de chamar `place_for`, `window_mapped_for`, `host()?.shared_buffer(len)` e `window_card_for(len)`.
  3. Para evitar alocação duplicada da mesma janela por 2 threads simultâneas: usar uma pequena tabela `LOOSE_MAKING: Mutex<HashMap<(u64, u64), Arc<(Mutex<Option<Option<Arc<Shadow>>>>, Condvar)>>>` (ou padrão *single-flight* por chave `(start, len)`), ou simplesmente alocar fora do lock e, ao readquirir `LOOSE.write()`, conferir se outro thread inseriu nesse meio tempo (e descartar o excedente raro).
     - **Atenção ao invariante de `let_go_idle()`** (comentário em `shadow.rs:5819`): `note(&shadow)` e `map.insert((start, len), shadow)` continuam acontecendo sob `LOOSE.write()` antes de devolver o `Arc<Shadow>`, preservando 100% a segurança contra evicção concorrente!
  4. **Teste unitário/concorrência:** adicionar teste em `shadow.rs` garantindo que `LOOSE.read()` não fica bloqueado durante criação de janela e que duas threads pedindo o mesmo `(start, len)` obtêm o mesmo `Arc<Shadow>` sem vazamento.

### 2B. Comboio no `HostHeap::textures` (`descriptor/host.rs:2695`) — **84 ms no `.210`, 500 ms no `.270`**
- **Evidência no `timeline-lc.210.txt` (linhas 607, 611, 620):**
  - `16764` (`42,9 ms`), `15744` (`84,5 ms`) e `12800 "victory-heap-sync"` (`77,3 ms`) travam em `self.textures.lock()` dentro de `HostHeap::queue_texture`, que trava `1120` (submit) por **`84,4 ms`** em `submit: waiting for the heaps' records`.
- **Causa (2 fatores combinados):**
  1. `TextureQueue::written()` (`descriptor/host.rs:1087`) e `remove()` (`:1111`) são O(1) rápidos, **mas** `all_due()` + `census()` (`descriptor/host.rs:1959-1960`, `:1131`, `:1260`) percorrem **todos os ~10–15 mil slots** sob `self.textures.lock()`, e `texture_slots_remapped()` (`:2075`) / `slots_written_under()` (`:2140`) também seguram `self.textures.lock()` sobre loops de slots.
  2. Se a thread que está segurando `self.textures.lock()` (ex.: `16764` às `121,48 ms`!) sofre um **hard page fault / preempção de `34,6 ms`**, ela gera um **comboio de lock** que trava `12800`, `15744` e `1120` por `84 ms`!
- **Ação recomendada:** primeiro rodar a **Opção B (WPR/ETW)** abaixo para confirmar se os `34,6 ms` na `16764` e os `142,8 ms` na `3152` são *hard page faults* do `D:\pagefile.sys`. Se `self.textures.lock()` ainda aparecer quente depois disso, mover `census()` (só estatística) para fora do caminho crítico / usar `RwLock` ou fila lock-free de entrada (`SegQueue`/canal MPSC drenado no `all_due`) para que `queue_texture()` nunca bloqueie as threads de gravação (`16764`/`15744`) nem o `victory-heap-sync` (`12800`)!

---

## 3. Opção B (RECOMENDADA — zero código, no `release`): Captura WPR / ETW de 5–10 s

> **Ferramentas já verificadas como instaladas nesta máquina:**
> - `C:\WINDOWS\system32\wpr.exe` (perfis `CPU`, `DiskIO`, `FileIO`, `VirtualAllocation`, `GPU`, `GeneralProfile`)
> - `C:\Program Files (x86)\Windows Kits\10\Windows Performance Toolkit\xperf.exe`
> - `C:\Program Files (x86)\Windows Kits\10\Windows Performance Toolkit\wpaexporter.exe`

### Passo 1 — Comandos para o usuário rodar (PowerShell **como Administrador**, em paralelo com o jogo `release` já no barco)

1. Abrir o jogo normalmente no `release` (base HD `a04f79c`) e **chegar no barco pilotando** (onde os frames estão em ~187 ms / ~5,3 fps).
2. Num **PowerShell aberto como Administrador**, iniciar a gravação (captura CPU + CSwitch + Hard Page Faults + DiskIO + FileIO sem pesar no FPS):
   ```powershell
   wpr -start CPU -start DiskIO -start FileIO -filemode
   ```
3. Pilotar o barco por **8 a 10 segundos** (basta ~40–50 frames; se der uma travadinha nesse trecho, melhor ainda!).
4. Parar e salvar o `.etl`:
   ```powershell
   wpr -stop D:\victory-data\wpr-boat-release.etl
   ```
   *(Se algo der errado e quiser cancelar sem salvar: `wpr -cancel`.)*

### Passo 2 — Como a outra sessão deve analisar `D:\victory-data\wpr-boat-release.etl` 100% offline

Usar `xperf.exe` (já instalado em `C:\Program Files (x86)\Windows Kits\10\Windows Performance Toolkit\xperf.exe`) para extrair as 3 respostas decisivas em texto (sem precisar abrir GUI do WPA):

```powershell
$xperf = "C:\Program Files (x86)\Windows Kits\10\Windows Performance Toolkit\xperf.exe"
$etl   = "D:\victory-data\wpr-boat-release.etl"

# 1. Hard Page Faults (confirma na hora se há swap no D:\pagefile.sys ou leitura de disco bloqueando as threads de render!)
& $xperf -i $etl -o D:\victory-data\wpr-hardfaults.txt -a hardfault -summary

# 2. CSwitch / ReadyThread / Wait (mostra tempo total bloqueado vs rodando por thread do victory.exe e quem acordou!)
& $xperf -i $etl -o D:\victory-data\wpr-cswitch.txt -a cswitch -summary

# 3. Disk I/O por processo e arquivo (mostra latência de leitura/escrita em pagefile.sys vs arquivos do jogo!)
& $xperf -i $etl -o D:\victory-data\wpr-diskio.txt -a diskio -summary

# 4. Amostras de CPU (para checar hotspots reais no release sem peso do diag)
& $xperf -i $etl -o D:\victory-data\wpr-profile.txt -a profile -detail
```
*(Para eventos individuais de hardfault com TID, timestamp, duração em µs e caminho do arquivo: `& $xperf -i $etl -o D:\victory-data\wpr-hardfaults-events.txt -a dumper -range ...` filtrando `HardFault`, ou `wpaexporter` com um perfil `.wpaProfile`.)*

### Árvore de decisão após ler o `wpr-boat-release.etl` (para a outra sessão agir certo)

| O que o `.etl` mostrar nos gaps de `80–143 ms` das threads de render | Diagnóstico exato | Ação correta |
|---|---|---|
| **Muitos `HardFault` no `D:\pagefile.sys` (latência de dezenas/centenas de ms nas threads do `victory.exe`)** | **Thrashing de 16 GB RAM!** O working set do processo está sendo despejado para o pagefile em `D:\`, travando threads no meio de list calls e gerando comboios de lock (`self.textures.lock()`). | Atacar **commit/working set na RAM** (encolher janelas/staging duplicados, aliviar memória privada/WC, rever pool de listas/uploads, ou fechar apps em segundo plano / testar impacto de working set). **Não** gastar tempo otimizando micro-CPU enquanto houver swap! |
| **Zero/poucos `HardFault`, mas `CSwitch` mostra espera longa dentro de `d3d12core.dll` / `amdxc64.dll` / `dxgkrnl.sys`** | Contenção interna do driver D3D12/WDDM (ex.: `CreateCommittedResource` / `MakeResident` / lock do device D3D12 fora dos spans de list calls). | Identificar qual chamada D3D12 fora de `list calls` está disparando (além do `shadow::loose` do §2A) e tirar do caminho crítico / fazer pool. |
| **Zero `HardFault`, espera longa em `ntdll` / `WaitForMultipleObjectsEx` / função do `the retail executable`** | Espera interna do próprio motor do jogo (ex.: job system esperando DirectStorage / streaming / `title-main` / relógio). | Cruzar quem acordou a thread no `CSwitch` / `ReadyThread`: se quem atrasou foi uma thread nossa (`dstorage`, `xmem`, `mapping`, `victory-heap-sync`, `1120`), atacar a thread que segurou o sinal! |

---

## 4. Opção A (alternativa/complemento no `diag`, ~5 linhas): Amostrar threads de gravação no `victory-sample`

Só usar **se** o WPR (Opção B) não puder ser rodado como Administrador ou se quiser ver as pilhas diretamente sobrepostas no `timeline-lc.json` do `diag`.

**Onde editar (`D:\victory-belobug`, apenas `#[cfg(feature = "diagnostics")]`):**
1. **[crates/victory-gpu/src/timeline/record.rs:335-350](file:///D:/victory-belobug/crates/victory-gpu/src/timeline/record.rs#L335-L350):**
   - Aumentar `static TITLES: [AtomicU32; 4]` para **`[AtomicU32; 16]`** (as 1 thread de submit + 5–8 workers de gravação + `6528`).
   - Manter a mesma lógica de `title_thread()` (registra o `GetCurrentThreadId()` se ainda não estiver na lista).
2. **[crates/victory-gpu/src/list.rs](file:///D:/victory-belobug/crates/victory-gpu/src/list.rs):**
   - Chamar `crate::timeline::title_thread()` uma vez na entrada de `reset` (ou `execute_indirect` / `draw`) — custo de 1 load atômico (`if !on() { return; }`) quando desligado.
3. **[crates/victory-gpu/src/timeline/hooks.rs:179-185](file:///D:/victory-belobug/crates/victory-gpu/src/timeline/hooks.rs#L179-L185):**
   - Opcionalmente adicionar wrapper para `WaitForMultipleObjectsEx` (hoje só existe `WaitForMultipleObjects`).

**Limitação importante da Opção A (motivo de preferir a Opção B):** o `victory-sample` usa `SuspendThread + GetThreadContext` em user-mode, então ele **não distingue** um *hard page fault* de disco de uma instrução comum do jogo (só mostra o RIP), além de rodar no `diag` (mais pesado que o `release`).

---

## 5. Resumo executivo da ordem recomendada para a outra sessão

1. **100% offline, já pode implementar direto (sem depender de nada):** corrigir **`shadow::loose()` ([shadow.rs:5844-5917](file:///D:/victory-belobug/crates/victory-gpu/src/shadow.rs#L5844-L5917))** para **não** segurar `LOOSE.write()` durante `shared_buffer()` / `window_card_for()` / `place_for()` (elimina bloqueios globais de `40–62 ms` em `victory-views` e workers de render).
2. **Medir 1 vez no `release` com a Opção B (§3 — `wpr -start CPU -start DiskIO -start FileIO -filemode`, 8–10 s no barco):** rodar os 4 comandos `xperf` do §3 e seguir a árvore de decisão acima para matar de vez os `~111 ms` de `outside our spans` (e o comboio de `34–84 ms` em `HostHeap::queue_texture`).
3. **Se `self.textures.lock()` ainda aparecer quente após eliminar eventuais hard faults:** desacoplar `queue_texture()` (`descriptor/host.rs:2695`) do lock de `all_due()`/`census()`.
