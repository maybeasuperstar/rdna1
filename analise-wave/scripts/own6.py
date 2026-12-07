from pipes import *
from owned2 import pso_names
import pickle, collections, json
agg,pagg=pickle.load(open('/tmp/work/dec/owned2.pkl','rb'))
psos=pso_names()
rows=pickle.load(open('/tmp/work/cs_rows.pkl','rb')); byc={r['chash']:r for r in rows}
own=collections.defaultdict(float)
for (cat,h),v in pagg.items():
    if '|bar' in cat: continue
    if not (cat.startswith('cs-nativo') or cat.startswith('mesh:')): continue
    ph=psos[h][1] if h in psos else None
    if ph in byc: own[(ph,cat)]+=v[0]/CPT/1e5
pickle.dump(dict(own),open('/tmp/work/own_cs.pkl','wb'))
sel={}
for r in rows:
    ms=sum(v for (ph,cat),v in own.items() if ph==r['chash'])
    r['ms']=ms
    if r['wave']==64 or ms>=0.03: sel[r['api']]=r
print(len(sel),sum(1 for r in sel.values() if r['wave']==64))
pickle.dump(rows,open('/tmp/work/cs_rows2.pkl','wb'))
json.dump([[a[0],a[1]] for a in sel],open('/tmp/work/sel.json','w'))
tot32=sum(r['ms'] for r in rows if r['wave']==32); tot64=sum(r['ms'] for r in rows if r['wave']==64)
print('ms w32 %.2f w64 %.2f'%(tot32,tot64))
