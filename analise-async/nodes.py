# constroi um "no" por evento do frame 8734: tempo possuido, ativo, integral de ocupacao
exec(open('own4.py').read().split("agg=collections.defaultdict")[0])
import pickle
N=len(evs)
own=np.zeros(N);act=np.zeros(N);oi=np.zeros(N);ib=np.zeros(N)
evi=[]
for i in range(len(cuts)-1):
    a,z=cuts[i],cuts[i+1]; m=(a+z)/2
    k=np.searchsorted(ivc_a,m,side='right')-1
    if k<0 or m>=ivc_z[k]: continue
    a_,o_,tt=integrate(t,c,a,z)
    j=np.searchsorted(bs,m,side='right')-1
    inbar=(j>=0 and bs[j]<=m<be[j])
    ei=bisect.bisect_right(et,m)-1
    if ei<0: continue
    own[ei]+=tt;act[ei]+=a_;oi[ei]+=o_;ib[ei]+=tt*inbar
rows=[]
for k,e in enumerate(evs):
    cat=cat_of(e)
    pt=0 if cat.startswith(('gfx','mesh:MeshDraw')) else 1
    h=lastbind(e['cb'],pt,e['t'])
    p=pipe_of(h); st=(p or {}).get('stages',{}); cs=st.get('.cs',{}) or (next(iter(st.values()),{}) if st else {})
    rows.append(dict(t=e['t'],cb=e['cb'],api=e['api'],dims=e['dims'],cat=cat,h=h,own=own[k]/CPT/1e5,act=act[k]/CPT/1e5,oi=oi[k],inbar=ib[k]/CPT/1e5,vgpr=cs.get('vgpr'),wave=cs.get('wave'),lds=cs.get('lds')))
pickle.dump(rows,open('nodes.pkl','wb'))
print(len(rows),'own total',sum(r['own'] for r in rows))
