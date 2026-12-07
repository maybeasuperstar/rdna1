from owned2 import *
import pickle
q,d0,t,c,ivc,evs,bars,lastbind,cbs=run()
P=pickle.load(open('/tmp/work/dec/P.pkl','rb')); psos=pso_names()
def pipe_of(h):
    if h is None or h not in psos: return None
    return P.get(psos[h][1])

t=t.astype(np.float64)
dt_=np.diff(t).astype(np.float64); cc_=c[:-1].astype(np.float64)
CA=np.concatenate([[0],np.cumsum(dt_*(cc_>0))]); CI=np.concatenate([[0],np.cumsum(dt_*cc_)])
def F(x):
    i=np.searchsorted(t,x,side='right')-1
    i=np.clip(i,0,len(t)-1)
    xx=np.clip(x,t[0],t[-1])
    ii=np.searchsorted(t,xx,side='right')-1; ii=np.clip(ii,0,len(t)-1)
    cur=c[ii].astype(np.float64)
    return CA[ii]+(xx-t[ii])*(cur>0), CI[ii]+(xx-t[ii])*cur
def integrate(tt_,c_,a,z):
    fa=F(np.array([a,z],dtype=np.float64)); return fa[0][1]-fa[0][0], fa[1][1]-fa[1][0], z-a
evs.sort(key=lambda e:e['t']); et=[e['t'] for e in evs]
bars.sort(key=lambda b:b['s'])
# pontos de corte
cuts=set()
for a,z in ivc: cuts.add(a);cuts.add(z)
for e in evs: cuts.add(e['t'])
for b in bars: cuts.add(b['s']);cuts.add(b['e'])
cuts=np.array(sorted(cuts))
bs=np.array([b['s'] for b in bars]);be=np.array([b['e'] for b in bars])
def inbusy(x):
    for a,z in ivc:
        if a<=x<z: return True
    return False
ivc_a=np.array([a for a,z in ivc]);ivc_z=np.array([z for a,z in ivc])
def cat_of(e):
    a=e['api'];d=e['dims']
    if a==2 and d==(1,1,1): return 'mesh:Convert'
    if a==32: return 'mesh:MeshCS(indirect cs)'
    if a==31: return 'mesh:MeshDraw'
    if a in (2,4,5,34,15) and d is not None: return 'cs-nativo(api%d)'%a
    if a in (0,1,3,30,8,9): return 'gfx(api%d)'%a
    return 'outro(api%d)'%a
agg=collections.defaultdict(lambda:[0.0,0.0,0.0,0])  # owned, waves, occint, n
pagg=collections.defaultdict(lambda:[0.0,0.0,0.0,0])
barg=collections.defaultdict(lambda:[0.0,0.0,0.0,0])
tot=0
import time as _t; _t0=_t.time()
for i in range(len(cuts)-1):
    a,z=cuts[i],cuts[i+1]
    m=(a+z)/2
    k=np.searchsorted(ivc_a,m,side='right')-1
    if k<0 or m>=ivc_z[k]: continue
    act,oi,tt=integrate(t,c,a,z); tot+=tt
    j=np.searchsorted(bs,m,side='right')-1
    inbar=(j>=0 and bs[j]<=m<be[j])
    ei=bisect.bisect_right(et,m)-1
    if ei<0: r=agg['sem evento (antes do 1o)'];r[0]+=tt;r[1]+=act;r[2]+=oi; continue
    e=evs[ei]; cat=cat_of(e)
    r=agg[cat]; r[0]+=tt;r[1]+=act;r[2]+=oi
    r=agg[cat+' |bar']; r[0]+=tt*inbar;r[1]+=act*inbar;r[2]+=oi*inbar
    pt=0 if cat.startswith(('gfx','mesh:MeshDraw')) else 1
    h=lastbind(e['cb'],pt,e['t']); p=pagg[(cat,h)]; p[0]+=tt;p[1]+=act;p[2]+=oi;p[3]+=tt*inbar
pickle.dump((dict(agg),dict(pagg)),open('/tmp/work/dec/owned2.pkl','wb'))
print('total busy %.2f ms'%(tot/CPT/1e5))
print('%-30s %8s %8s %9s %7s %7s'%('classe','posse ms','%busy','sem waves','ocup%','ocup/ativo'))
for k,v in sorted(agg.items(),key=lambda kv:-kv[1][0]):
    print('%-30s %8.2f %7.1f%% %9.2f %6.1f%% %6.1f'%(k,v[0]/CPT/1e5,100*v[0]/tot,(v[0]-v[1])/CPT/1e5,100*v[2]/max(v[0],1)/720,v[2]/max(v[1],1)))
