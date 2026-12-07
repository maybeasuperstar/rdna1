# Leitura do SQTT do RGP da cidade (capture-city-a1ce1f4.rgp, frame 8734)

Decodificador próprio, escrito do zero com as tabelas MIT da AMD (rocprof-trace-decoder, via repo FireBurn/OpenRGP só como referência de leitura; nada dele foi compilado nem rodado).
Validação: no capture-boat-v8.rgp reproduz EXATAMENTE os WaveEnds do raio-x antigo (SE0 2.672.131, SE1 2.671.423) e o frame 4926 dentro de ~1% (SE0 ativo 81,62 ms vs 82,30; ocupação ativa 22,2% vs 22,5%).

Pipeline: rdf_index.py (tabela de chunks, grava /tmp/work/T.pkl) -> extrair os 2 SqttData (offset=Q2, tamanho=Q3 da entrada de 64 B) -> sqtt1.c (gcc -O2) gera waves/regs/events/rt por SE -> markers.py (marcadores RGP em USERDATA_2/3 = regs 0xC342/0xC343: evento=0, CB start/end=1/2, barreira start/end=3/4, bind pipeline=0xC) -> own4.py (posse de tempo por classe/pipeline) / mesh.py (lotes Convert-MeshCS-MeshDraw).
Relógio: ciclos de shader -> ticks de 10 ns pelos TIMESTAMP tipo 2 (15,3056 ciclos/tick = 1530 MHz). Frame 8734 = janela 0..312 ms do SQTT; fila ocupada (união dos CBs) = 103,99 ms.
Limites: a captura tem enableInstructionTokens=false (sem tempo por instrução); atribuição wave -> evento é por ordem do CP (dono = último evento antes), não por PC; DX12 não nomeia PSO (nomes vazios), pipelines são identificados por hash -> CodeObject (metadado PAL: vgpr, lds, scratch).
