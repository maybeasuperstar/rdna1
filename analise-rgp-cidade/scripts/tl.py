from common import *
def build(se):
    d=load(se); f=rtmap(d['rt']); w=d['w']
    b=w['begin'].astype(np.int64); e=w['end'].astype(np.int64)
    return d,f,b,e
def occ_steps(b,e):
    t=np.concatenate([b,e]); dl=np.concatenate([np.ones(len(b),np.int32),-np.ones(len(e),np.int32)])
    o=np.argsort(t,kind='stable'); t=t[o]; c=np.cumsum(dl[o]); return t,c
def integrate(t,c,a,z):
    """tempo (ciclos) em [a,z] com c>=1 e integral de c, usando passo (t,c): c vale entre t[i] e t[i+1]"""
    # clip
    tt=np.concatenate([[a],t[(t>a)&(t<z)],[z]])
    idx=np.searchsorted(t,tt[:-1],side='right')-1
    cc=np.where(idx>=0,c[np.clip(idx,0,None)],0)
    dt=np.diff(tt)
    return dt[cc>0].sum(), (dt*cc).sum(), dt.sum()
