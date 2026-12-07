from sim import *
base=sum(r['own'] for r in NODES); INF=1e9
def cnt_fences():
    pass
print('base %.2f'%base)
for s in ['S1','S2','S3','S4']:
    m,_=run(s,0,0,0,INF,seeds=1); print('TETO',s,'gain %.2f (%.1f%%)'%(base-m,100*(base-m)/base))
print('== p sweep (eta=.15, L=20us, H=3ms, R=2)')
for s in ['S1','S2','S3','S4']:
    row=[]
    for p in [0,.25,.5,.75,1.0]:
        m,sd=run(s,p,.15,.02,3.0,seeds=6); row.append('p=%.2f:%.2f±%.2f'%(p,base-m,sd))
    print(s,'  '.join(row))
print('== L sweep p=.5 eta=.15 H=3')
for s in ['S1','S2','S3','S4']:
    row=[]
    for L in [0,.005,.01,.02,.05]:
        m,sd=run(s,.5,.15,L,3.0,seeds=6); row.append('L=%.0fus:%.2f'%(L*1000,base-m))
    print(s,'  '.join(row))
print('== S4 p=.5: ring R sweep (L=10us)')
for Rg in [1,2,4,8]:
    m,sd=run('S4',.5,.15,.01,3.0,Rring=Rg,seeds=6); print('R=%d: %.2f'%(Rg,base-m))
print('== eta sweep p=.5 L=10us H=3')
for s in ['S1','S2','S3','S4']:
    row=[]
    for e in [0,.15,.3,.5]:
        m,sd=run(s,.5,e,.01,3.0,seeds=6); row.append('eta=%.2f:%.2f'%(e,base-m))
    print(s,'  '.join(row))
