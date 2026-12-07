import sys;sys.path.insert(0,'/tmp/work/dec')
from load import *; from qev import *; from markers import parse
import numpy as np, struct, mmap, pickle, collections
CPT=15.3056   # ciclos de shader por tick de 10 ns
def rtmap(rt):
    return lambda c: np.interp(c, rt['shader'].astype(float), rt['rt'].astype(float))
def pso_names(path='/mnt/user-data/uploads/victory-data/capture-city-a1ce1f4.rgp'):
    f=open(path,'rb');m=mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ)
    T=pickle.load(open('/tmp/work/T.pkl','rb'))
    for nm,w in T:
        if nm=='PsoCorrelation':
            off,sz=w[4],w[5]; n=sz//96; out={}
            for i in range(n):
                r=m[off+i*96:off+(i+1)*96]
                api=struct.unpack_from('<Q',r,8)[0]; ph=struct.unpack_from('<2Q',r,16)
                name=r[32:96].split(b'\0')[0].decode('latin1')
                out[api]=(name,ph)
            return out
def union(iv):
    iv=sorted(iv); out=[]
    for s,e in iv:
        if out and s<=out[-1][1]: out[-1][1]=max(out[-1][1],e)
        else: out.append([s,e])
    return out
