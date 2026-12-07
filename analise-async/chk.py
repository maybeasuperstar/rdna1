import pickle,collections
R=pickle.load(open('nodes.pkl','rb'))
CPT=15.3056
cb=collections.OrderedDict()
for r in R:
    d=cb.setdefault(r['cb'],dict(disp=0,dispNat=0,draw=0,own=0,own_disp=0))
    a=r['api']
    if a in(2,4,5,15,34,32): d['disp']+=1; d['own_disp']+=r['own']
    elif a in(0,1,3,30,31,8,9): d['draw']+=1
    if a==2 and r['dims']!=(1,1,1): d['dispNat']+=1
    d['own']+=r['own']
td=sum(d['disp'] for d in cb.values())
pure=[k for k,d in cb.items() if d['draw']==0]
print('total dispatch-like',td,'draws',sum(d['draw'] for d in cb.values()))
print('pure (no draw) CBs',len(pure),'disp in them',sum(cb[k]['disp'] for k in pure),'frac %.2f'%(sum(cb[k]['disp'] for k in pure)/td),'own ms %.1f'%sum(cb[k]['own'] for k in pure))
# so mesh-chain (cb com MeshDraw) 
mix=[k for k,d in cb.items() if d['draw']>0]
print('draw CBs',len(mix),'own ms %.1f'%sum(cb[k]['own'] for k in mix))
cs_pure=sum(r['own'] for r in R if r['cat'].startswith('cs-nativo') and r['cb'] in pure)
cs_mix=sum(r['own'] for r in R if r['cat'].startswith('cs-nativo') and r['cb'] not in pure)
print('cs-nativo own: pure %.2f mixed %.2f'%(cs_pure,cs_mix))
for c in ['mesh:Convert','mesh:MeshCS(indirect cs)','mesh:MeshDraw']:
    print(c,'pure %.2f mixed %.2f'%(sum(r['own'] for r in R if r['cat']==c and r['cb'] in pure),sum(r['own'] for r in R if r['cat']==c and r['cb'] not in pure)))
nat=[r for r in R if r['cat'].startswith('cs-nativo')]
np_=sum(1 for r in nat if r['cb'] in pure); print('native dispatches',len(nat),'in pure CBs',np_, np_/len(nat))
cvn=[r for r in R if r['cat']=='mesh:Convert']; print('Convert (1,1,1) total',len(cvn),'pure',sum(1 for r in cvn if r['cb'] in pure))
# dims of (1,1,1) in pure CBs: eh. conta eventos api2 nativos com dims!=(1,1,1) 
