import pickle,collections
R=pickle.load(open('nodes.pkl','rb'))
CPT=15.3056;t0=R[0]['t']
cbs=collections.OrderedDict()
for r in R:
    d=cbs.setdefault(r['cb'],dict(n=collections.Counter(),own=collections.Counter(),t=r['t'],t1=r['t'],oi=0))
    d['n'][r['cat'].split('(')[0]]+=1; d['own'][r['cat'].split('(')[0]]+=r['own']; d['t1']=r['t']; d['oi']+=r['oi']
print(len(cbs))
tot=0
print('idx cb  start_ms  own_ms   CSnat  Cv   MC   MD   gfx   | counts')
for i,(k,d) in enumerate(cbs.items()):
    o=sum(d['own'].values()); tot+=o
    print('%3d %6d %8.1f %7.2f | cs %6.2f cv %5.2f mc %5.2f md %5.2f gfx %5.2f oth %5.2f | n cs=%d cv=%d mc=%d md=%d g=%d'%(i,k,(d['t']-t0)/CPT/1e5,o,d['own']['cs-nativo'],d['own']['mesh:Convert'],d['own']['mesh:MeshCS'],d['own']['mesh:MeshDraw'],d['own']['gfx'],d['own']['outro'],d['n']['cs-nativo'],d['n']['mesh:Convert'],d['n']['mesh:MeshCS'],d['n']['mesh:MeshDraw'],d['n']['gfx']))
