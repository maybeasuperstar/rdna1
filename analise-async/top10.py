import pickle,collections
from owned2 import *
agg,pagg=pickle.load(open('owned2.pkl','rb'))
P=pickle.load(open('P.pkl','rb')); psos=pso_names()
def info(h):
    if h is None or h not in psos: return None
    return P.get(psos[h][1])
rows=[]
for (cat,h),v in pagg.items():
    if not cat.startswith('cs-nativo'): continue
    p=info(h); st=(p or {}).get('stages',{})
    cs=st.get('.cs',{}) or next(iter(st.values()),{})
    rows.append((v[0]/CPT/1e5,v[1]/CPT/1e5,v[2],v[3]/CPT/1e5,cat,hex(h) if h else None,cs.get('vgpr'),cs.get('lds'),cs.get('scratch'),cs.get('wave')))
rows.sort(reverse=True)
tot=sum(r[0] for r in rows); print('total cs-nativo',tot)
for r in rows[:15]: print('%.2f ms (ativo %.2f, inbar %.2f) %s %s vgpr=%s lds=%s scr=%s w=%s  occ/ativo=%.0f'%(r[0],r[1],r[3],r[4],r[5],r[6],r[7],r[8],r[9],r[2]/max(r[1]*CPT*1e5,1)))
