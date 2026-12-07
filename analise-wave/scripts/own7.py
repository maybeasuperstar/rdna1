from owned2 import *
import pickle, collections
q,d0,t,c,ivc,evs,bars,lastbind,cbs=run()
psos=pso_names()
cnt=collections.Counter(); dims={}
for e in evs:
    a=e['api']
    if a in (2,4,5,34,15) and e['dims'] and not (a==2 and e['dims']==(1,1,1)):
        h=lastbind(e['cb'],1,e['t']); ph=psos[h][1] if h in psos else None
        cnt[ph]+=1; dims.setdefault(ph,[]).append(e['dims'])
pickle.dump((dict(cnt),dims),open('/tmp/work/cnt.pkl','wb'))
print(len(cnt),sum(cnt.values()))
