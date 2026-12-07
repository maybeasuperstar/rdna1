from pipes import *
from owned2 import pso_names
import pickle, collections
agg,pagg=pickle.load(open('/tmp/work/dec/owned2.pkl','rb'))
P=pickle.load(open('/tmp/work/dec/P.pkl','rb')); psos=pso_names()
rows=pickle.load(open('/tmp/work/cs_rows.pkl','rb')); byc={r['chash']:r for r in rows}
tot=collections.defaultdict(float); cnt=collections.Counter()
res=[]
for (cat,h),v in pagg.items():
    if not cat.startswith('cs-nativo') and not cat.startswith('mesh:'): continue
    if '|bar' in cat: continue
    ph=psos[h][1] if h in psos else None
    r=byc.get(ph)
    ms=v[0]/CPT/1e5
    w=r['wave'] if r else None
    tot[(cat,w)]+=ms
    res.append((ms,cat,w,r))
for k,v in sorted(tot.items(),key=lambda kv:-kv[1]): print(k,'%.2f ms'%v)
print('--- top CS wave64')
for ms,cat,w,r in sorted(res,key=lambda x:-x[0]):
    if w==64: print('%.3f ms %s vgpr=%d lds=%d scr=%d thr=%s text=%d hash=%x_%x'%(ms,cat,r['vgpr'],r['lds'],r['scratch'],r['threads'],r['text'],*r['chash']))
