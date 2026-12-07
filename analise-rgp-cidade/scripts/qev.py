import mmap,struct,numpy as np,pickle
def load_q(path='/mnt/user-data/uploads/victory-data/capture-city-a1ce1f4.rgp'):
    f=open(path,'rb');m=mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ)
    T=pickle.load(open('/tmp/work/T.pkl','rb'))
    recs=[]
    for nm,w in T:
        if nm=='QueueEvent':
            w18=struct.unpack_from('<18I',m,w[2])
            recs.append(dict(q=w18[2]+(w18[3]<<32),type=w18[4],frame=w18[6]+(w18[7]<<32),cpu=w18[12]+(w18[13]<<32),g0=w18[14]+(w18[15]<<32),g1=w18[16]+(w18[17]<<32),raw=w18))
    return recs
