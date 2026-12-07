from sim import *
base=sum(r['own'] for r in NODES); INF=1e9
print('FINO (cada troca de fila e aresta com prob p), eta=.15 H=3ms')
for s in ['S1','S2','S3','S4']:
    row=[]
    for p in [0,.25,.5,.75]:
        m,sd=run(s,p,.15,.02,3.0,seeds=6,fine=True); row.append('p=%.2f:%.2f'%(p,base-m))
    print(s,'L=20us ',' '.join(row))
for L in [0,.01,.02,.05]:
    m,sd=run('S4',.25,.15,L,3.0,seeds=6,fine=True); print('S4 fino p=.25 L=%.0fus: %.2f'%(L*1000,base-m))
