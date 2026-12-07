from sim import *
import collections
# lotes
nb=0;md=0;mcn=0
for k,nodes in byiv.items():
    nb+=1+max([r['b'] for r in nodes if r['b'] is not None] or [-1])
print('lotes de malha (Cv+MC+MD) no frame:',nb)
print('MeshDraw',sum(1 for r in NODES if r['cat']=='mesh:MeshDraw'),'MeshCS',sum(1 for r in NODES if r['cat'].startswith('mesh:MeshCS')),'Convert',sum(1 for r in NODES if r['cat']=='mesh:Convert'))
in_batch=[r for r in NODES if r['b'] is not None]
print('own em lotes: Cv %.2f MC %.2f MD %.2f'%tuple(sum(r['own'] for r in in_batch if f(r['cat'])) for f in (lambda c:c=='mesh:Convert',lambda c:c.startswith('mesh:MeshCS'),lambda c:c=='mesh:MeshDraw')))
# wave size dos nativos
ws=collections.Counter()
for r in NODES:
    if r['cat'].startswith('cs-nativo') and r['api']==2: ws[r['wave']]+=r['own']
print('nativos api2 own por wave size:',{k:round(v,2) for k,v in ws.items()})
# utilizacao ativa
a=sum(r['act'] for r in NODES)
uw=sum(r['w']/CW*r['act'] for r in NODES)/a; ur=sum(r['reg']/CR*r['act'] for r in NODES)/a
print('util ativa: slots %.1f%%  VGPR %.1f%%'%(100*uw,100*ur))
nat=[r for r in NODES if r['nat']]
an=sum(r['act'] for r in nat)
print('nativos: act %.2f own %.2f  util slots %.1f%% VGPR %.1f%%'%(an,sum(r['own'] for r in nat),100*sum(r['w']/CW*r['act'] for r in nat)/an,100*sum(r['reg']/CR*r['act'] for r in nat)/an))
# por pipeline: top10 nativos com n dispatches
agg=collections.defaultdict(lambda:dict(own=0,act=0,n=0,v=None,w=None,lds=None,dims=collections.Counter()))
for r in nat:
    d=agg[(r['api'],r['h'])]; d['own']+=r['own'];d['act']+=r['act'];d['n']+=1;d['v']=r['vgpr'];d['w']=r['wave'];d['lds']=r['lds'];d['dims'][r['dims']]+=1
rows=sorted(agg.items(),key=lambda kv:-kv[1]['own'])
tot=sum(d['own'] for _,d in rows)
print('TOP nativos (total %.2f ms)'%tot)
cum=0
for (api,h),d in rows[:12]:
    cum+=d['own']
    print('api%d %s  own %.2f ms act %.2f  n=%d  ms/disp %.3f vgpr=%s wave=%s lds=%s dims~%s  cum %.2f'%(api,hex(h) if h is not None else None,d['own'],d['act'],d['n'],d['own']/d['n'],d['v'],d['w'],d['lds'],d['dims'].most_common(1)[0][0],cum))
# overlap bound por intervalo: sum min(Tc,Tg) para S1,S4
for s in ['S1','S2','S4']:
    g=0
    for k,nodes in byiv.items():
        Tc=sum(r['own'] for r in nodes if assign(s,r)=='C'); Tg=sum(r['own'] for r in nodes if assign(s,r)=='G'); g+=min(Tc,Tg)
    print(s,'sum min(Tc,Tg) = %.1f  (limite trivial)'%g,' Tc total %.1f'%sum(r['own'] for r in NODES if assign(s,r)=='C'))
# ms ocupado por intervalo
ivown=[(k,sum(r['own'] for r in nodes)) for k,nodes in byiv.items()]
print('intervalos',len(ivown),'maiores:',sorted([round(o,1) for k,o in ivown],reverse=True)[:8])
