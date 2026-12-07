import numpy as np
W=np.dtype([('begin','<i8'),('end','<i8'),('cu','u1'),('simd','u1'),('slot','u1'),('pipe','u1'),('me','u1'),('queue','u1'),('disp','u1'),('count','u1'),('pad','<u4')])
R=np.dtype([('t','<i8'),('addr','<u4'),('data','<u4'),('cs','u1'),('me','u1'),('pipe','u1'),('ctx','u1'),('pad','<u4')])
RI=np.dtype([('t','<i8'),('data','<u4'),('sync','<u2'),('type','u1'),('me','u1'),('pipe','u1'),('vmid','u1'),('pad','<u2')])
E=np.dtype([('t','<i8'),('id','u1'),('bop','u1'),('evtype','u1'),('pipe','u1'),('me','u1'),('sync','u1'),('pad','<u2')])
S=np.dtype([('t','<i8'),('data','<u4'),('cu','u1'),('simd','u1'),('wave','u1'),('sh','u1'),('pad','<u4')])
M=np.dtype([('t','<i8'),('f','u1'),('pad','u1',7)])
RT=np.dtype([('shader','<i8'),('rt','<i8')])
def load(se,d='/tmp/work/dec'):
    g=lambda n,dt:np.fromfile(f'{d}/se{se}.{n}',dtype=dt)
    return dict(w=g('waves',W),r=g('regs',R),ri=g('reginit',RI),e=g('events',E),s=g('sdata',S),m=g('misc',M),rt=g('rt',RT))
