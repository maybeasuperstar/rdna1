import sys; sys.path.insert(0,'/mnt/project-files/analise-pacote2')
import parse2 as p, statistics as st, re
def rows(k):
    b,f=p.load(k); out=[]
    for fl,bs in p.attach(b,f):
        for x in bs:
            x=dict(x); x['draws']=fl['draws']; x['fps']=fl['fps']; x['ms']=fl['ms']; out.append(x)
    return [r for r in out if r['draws']>1000 and r['fps']<12]
def get(r,path):
    v=r
    for q in path.split('.'):
        if not isinstance(v,dict) or q not in v: return None
        v=v[q]
    return v
def S(rs,path):
    v=sorted(x for x in (get(r,path) for r in rs) if x is not None)
    if not v: return None
    q=lambda f: v[min(len(v)-1,int(f*len(v)))]
    return dict(n=len(v),mean=round(st.mean(v),2),med=round(st.median(v),2),p90=round(q(.9),2),max=round(v[-1],2))
if __name__=='__main__':
    for key in sys.argv[1:]:
        print('###',key)
        for k in ('2a','2b','2c'):
            print(' ',k,S(rows(k),key))
