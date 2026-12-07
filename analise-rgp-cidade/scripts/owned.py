from mesh import *
from pipes import *
import bisect
def run():
    q,d0,f0,b0,e0,d1,f1,b1,e1,out=load_all()
    t,c=occ_steps(b0,e0)
    cbs=cbs_and_barriers(out)
    inv0=lambda tick: np.interp(tick, d0['rt']['rt'].astype(float), d0['rt']['shader'].astype(float))
    A=[r for r in q if r['type']==0 and r['frame']==8734 and r['q']==1645813137616]
    iv=union([(r['g0'],r['g1']) for r in A]); ivc=[(inv0(s),inv0(z)) for s,z in iv]
    # eventos + binds por bind point
    evs=[];bars=[]
    for cb in cbs:
        if cb['t1'] is None: continue
        binds={0:[],1:[]}
        for b in sorted(cb['bind'],key=lambda b:b['t']): binds[b['pt']].append(b)
        for e in cb['ev']:
            e=dict(e); e['cb']=cb['id']; evs.append(e)
        for b in cb['bar']:
            if b['e'] is not None: bars.append(dict(s=b['s'],e=b['e'],fl=b['flags']&0x7fff,cb=cb['id']))
        cb['_binds']=binds
    # associa pipeline de cada evento (CS ou GFX)
    for cb in cbs:
        if cb['t1'] is None: continue
    bind_by_cb={cb['id']:cb['_binds'] for cb in cbs if cb['t1'] is not None}
    def lastbind(cbid,pt,tm):
        L=bind_by_cb[cbid][pt]
        i=bisect.bisect_right([b['t'] for b in L],tm)-1
        return L[i]['h'] if i>=0 else None
    return q,d0,t,c,ivc,evs,bars,lastbind,cbs
