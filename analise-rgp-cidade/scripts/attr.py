from seg import *
def attribute(se=0):
    d=load(se); f=rtmap(d['rt']); w=d['w']
    out,bad=parse(se)
    cbs=cbs_and_barriers(out)
    evs=[]
    for cb in cbs:
        if cb['t1'] is None: continue
        binds=sorted(cb['bind'],key=lambda b:b['t'])
        bi=0;cur=None
        for e in sorted(cb['ev'],key=lambda e:e['t']):
            while bi<len(binds) and binds[bi]['t']<=e['t']: cur=binds[bi];bi+=1
            e=dict(e);e['cb']=cb['id'];e['bind']=cur['h'] if cur else None;e['pt']=cur['pt'] if cur else None
            evs.append(e)
    evs.sort(key=lambda e:e['t'])
    et=np.array([e['t'] for e in evs],dtype=np.int64)
    idx=np.searchsorted(et,w['begin'],side='right')-1   # evento mais recente ate o inicio da wave
    return d,f,w,evs,et,idx,cbs
