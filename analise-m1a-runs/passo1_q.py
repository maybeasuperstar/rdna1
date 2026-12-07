exec(open('p.py').read().split("import numpy as np")[0])
import numpy as np,re
def run(k):
    fps,mesh,new=load(k)
    T=[ts(f['t']) for f in fps]
    sc=[i for i,f in enumerate(fps) if f['draws']>=1500]
    lo,hi=T[sc[0]-1],T[sc[-1]]
    ms=[m for m in mesh if lo<ts(m['t'])<=hi and m['asked']>0]
    nw=[n for n in new if lo<ts(n['t'])<=hi]
    secs=len(ms)
    S=lambda key,L: sum(x[key] for x in L)
    # per second averages per frame, mean across seconds (zeros for missing)
    print(k,'scene secs',secs,'new-lines',len(nw))
    print(' asked/frame %.0f dropped/frame %.1f (%.2f%%)'%(S('asked',ms)/secs,S('dropped',ms)/secs,100*S('dropped',ms)/S('asked',ms)))
    for c in ['all','ind','single','multi']: print(' ',c,'%.1f groups/frame'%(S(c,nw)/secs))
    print(' bad notes',S('bad',nw),'halved',S('halved',nw),'doubled',S('doubled',nw))
    caps=np.array([m['cap'] for m in ms]);print(' cap dist',{c:round(100*(caps==c).mean()) for c in sorted(set(caps))})
    print(' passes/batch %.2f batches/frame(mean) %.0f'%(S('passes',ms)/S('batches',ms),S('batches',ms)/secs))
    # seconds with drops>0 share
    print(' secs with any drop %.0f%%, with induced %.0f%%'%(100*len([n for n in nw if n['all']>0])/secs,100*len([n for n in nw if n['ind']>0])/secs))
    # ms/frame vs draws
    R=[(fps[i]['ms'],fps[i]['draws']) for i in sc]
    x=np.array([r[1] for r in R],float);y=np.array([r[0] for r in R])
    A=np.vstack([x,np.ones_like(x)]).T;c=np.linalg.lstsq(A,y,rcond=None)[0]
    print(' ms=%.1f*kdraws+%.0f ; mean ms %.0f mean draws %.0f ; median ms %.0f'%(c[0]*1000,c[1],y.mean(),x.mean(),np.median(y)))
    for a,b in [(1500,5000),(5000,9000),(9000,13000),(13000,99999)]:
        s=(x>=a)&(x<b)
        if s.sum(): print('  draws %d-%d: n=%d mean ms %.0f mean draws %.0f'%(a,b,s.sum(),y[s].mean(),x[s].mean()))
    return fps,sc
for k in ['ka','kb']: run(k)
