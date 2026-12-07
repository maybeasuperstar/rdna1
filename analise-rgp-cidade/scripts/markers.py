import sys;sys.path.insert(0,'/tmp/work/dec')
from load import *
import numpy as np, collections
SIZE={1:4,2:3,3:2,4:2,5:1,6:1,7:1,8:1,9:2,10:1,12:3}
def parse(se=0):
    d=load(se); r=d['r']
    u=r[(r['addr']==49986)|(r['addr']==49987)]
    t=u['t']; v=u['data']
    out=[]; i=0; n=len(v); bad=0
    # skip until first plausible CB start id==1? start at 0 but allow resync
    while i<n:
        w=int(v[i]); idn=w&15
        if idn==0: sz=6 if (w>>31)&1 else 3
        else: sz=SIZE.get(idn)
        if sz is None or i+sz>n: bad+=1; i+=1; continue
        out.append((int(t[i]),idn,[int(x) for x in v[i:i+sz]], int(t[i+sz-1])))
        i+=sz
    return out,bad
if __name__=='__main__':
    out,bad=parse(0)
    print(len(out),'markers; bad',bad)
    print(collections.Counter(o[1] for o in out))
    for o in out[:6]+out[100:106]: print(o[0],o[1],[hex(x) for x in o[2]])
