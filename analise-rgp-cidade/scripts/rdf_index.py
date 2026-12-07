import mmap,struct,sys
f=open(sys.argv[1],'rb');m=mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ)
o=240887691
while True:
    nm=m[o-64:o-48]
    if all(32<=c<127 or c==0 for c in nm) and nm[0]!=0: o-=64
    else: break
T=[]
while True:
    nm=m[o:o+16].rstrip(b'\0')
    if not nm or not all(32<=c<127 for c in nm): break
    w=struct.unpack_from('<2I5Q',m,o+16); T.append((nm.decode(),w)); o+=64
import pickle;pickle.dump(T,open('/tmp/work/T.pkl','wb'))
for nm,w in T:
    if nm in('SqttData','TraceConfig','AsicInfo','SystemInfo','QueueInfo','PsoCorrelation','COLoadEvent','DriverOverrides','TraceProcessInfo','ApiInfo'):
        off,sz=w[2],w[5]
        print(nm,w,)
        if nm not in('SqttData','PsoCorrelation','COLoadEvent'): print(m[off:off+min(sz,700)])
