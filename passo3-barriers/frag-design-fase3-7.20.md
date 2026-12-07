
### 7.20 Run P (`2026-12-06`, build `1ee1a03` com `diagnostics`, `VICTORY_D3D12_DEBUG=1`, chave enhanced ligada; log `run-belobug-p3-3p.log`): a mensagem do Debug Layer e a correção (`8837e3b`)

**A mensagem (id 1331, 516 vezes, 3 formas).** O Debug Layer recusa, **por bit**, um sync sem acesso compatível (e vice-versa); a minha premissa do §7.17/§7.19 ("basta cada acesso ter algum sync que o permita") estava errada:
1. `SyncAfter bits COMPUTE_SHADING are incompatible with AccessAfter bits INDIRECT_ARGUMENT|PREDICATION` — `mesh_to_arguments` (commands, converts→execute): eu pedi `EXECUTE_INDIRECT|COMPUTE_SHADING` achando que os dispatches liam `commands`. Só o Convert vincula `commands` (u0, só escreve); o CP lê. **Corrigido: SyncAfter = `EXECUTE_INDIRECT`.**
2. `SyncAfter bits COPY are incompatible with AccessAfter bits UNORDERED_ACCESS` (índice 0 e 1) — `mesh_back_data` e `mesh_back_commands` (volta ao UAV): eu tinha posto `COMPUTE|COPY` para "uma cópia que viesse depois". **Corrigido: SyncAfter = `COMPUTE_SHADING`** (nenhum buffer de scratch recebe cópia na lista; o caminho legado também os deixava em UAV).
Os outros sites (primeiro uso `ALL`/`COMMON`→`COMPUTE`/UAV, entre converts, data→draw `VERTEX|INDEX_INPUT` com `SRV|INDEX_BUFFER`) **não geraram mensagem**.

**Consequência.** O `Close` falhava (0x80070057) em todo lote de malha com a chave ligada: 3 listas recusadas no frame 2721 e o jogo caía.

**Outra mensagem, id 1351 (21 vezes):** `Resources assigned legacy states by barriers or at create time must be transitioned to common state before switching to enhanced barriers`. A mensagem não nomeia o recurso. **Hipótese não provada:** vem da barreira global `ALL→ALL` do `place_copy` (código do Passo 2, `wait_for_all`, caminho que já existia sem a chave: usa enhanced quando o dispositivo suporta, numa lista que também tem barreiras legadas). Se for isso, é anterior ao Passo 3 e vale a mesma regra do §4.2.3 (chave `VICTORY_PLACE_ENHANCED_BARRIER`). Confirmar no próximo run P: se o 1351 sumir da lista de mesh ou persistir só com `place_copy`.

**Não verificado:** a especificação não pôde ser consultada da nuvem (`microsoft.github.io` e `learn.microsoft.com` fora da rede liberada); a regra por bit vem do log.
