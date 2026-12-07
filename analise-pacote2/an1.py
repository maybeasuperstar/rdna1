import sys; sys.path.insert(0,'/mnt/project-files/analise-pacote2')
import parse2 as p, statistics as st
D={}
for k in ('2a','2b'):
    b,f=p.load(k); rows=[]
    for fl,bs in p.attach(b,f):
        for x in bs:
            x=dict(x); x['draws']=fl['draws']; x['fps']=fl['fps']; x['ms']=fl['ms']; x['prep']=fl['prep']; x['copies']=fl['copies']; rows.append(x)
    D[k]=rows
def sel(k,bd):
    return [r for r in D[k] if r['draws']>1000 and r['fps']<12 and (bd is None or p.band(r['draws'])==bd)]
def get(r,path):
    v=r
    for q in path.split('.'):
        if not isinstance(v,dict) or q not in v: return None
        v=v[q]
    return v
def stat(rows,path):
    v=[get(r,path) for r in rows]; v=[x for x in v if x is not None]
    return (round(st.mean(v),2),round(st.median(v),2),len(v)) if v else None
if __name__=='__main__':
    keys=sys.argv[1:]
    for bd in (None,'4-6k','6-8k','8k+'):
        print('== band',bd or 'all')
        for k in ('2a','2b'):
            rows=sel(k,bd)
            print(' ',k,'n',len(rows),'draws med',p.med([r['draws'] for r in rows]))
            for key in keys: print('    ',key,stat(rows,key))
