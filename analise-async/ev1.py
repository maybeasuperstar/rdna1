from owned2 import *
import pickle
q,d0,t,c,ivc,evs,bars,lastbind,cbs=run()
print('queue events types/queues/frame8734:')
import collections
cnt=collections.Counter((r['q'],r['type'],r['frame']) for r in q)
for k,v in sorted(cnt.items()): print(k,v)
print('cbs',len(cbs),'evs',len(evs),'bars',len(bars),'busy ivc',len(ivc))
print(collections.Counter(b['fl'] for b in bars).most_common(12))
print(collections.Counter(e['api'] for e in evs))
# events per cb
import numpy as np
print('cb with events', sum(1 for cb in cbs if cb['ev']))
for r in q[:5]: print(r)
