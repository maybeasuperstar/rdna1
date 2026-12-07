from tl import *
def load_all():
    q=load_q()
    d0,f0,b0,e0=build(0); d1,f1,b1,e1=build(1)
    out,bad=parse(0)
    return q,d0,f0,b0,e0,d1,f1,b1,e1,out
def cbs_and_barriers(out):
    cbs=[];cur=None
    for t,idn,w,te in out:
        if idn==1: cur=dict(id=(w[0]>>7)&0xfffff,t0=t,ev=[],bar=[],bind=[],t1=None); cbs.append(cur)
        elif idn==2 and cur: cur['t1']=t; cur=None
        elif cur is not None:
            if idn==0: cur['ev'].append(dict(t=t,api=(w[0]>>7)&0xffffff,cmd=w[2],dims=tuple(w[3:6]) if len(w)>3 else None))
            elif idn==3: cur['bar'].append(dict(s=t,e=None,reason=w[1]))
            elif idn==4:
                for b in reversed(cur['bar']):
                    if b['e'] is None: b['e']=t; b['flags']=w[1]; break
            elif idn==12: cur['bind'].append(dict(t=t,h=w[1]|(w[2]<<32),pt=(w[0]>>7)&1))
    return cbs
def occ_in(t,c,a,z):
    """retorna (ciclos com waves, integral waves*ciclos, total) em [a,z]"""
    return integrate(t,c,a,z)
