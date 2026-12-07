exec(open('p.py').read().split("import numpy as np")[0])
import numpy as np,re
def maxd(k):
    v=[]
    for l in open(k+'.j',encoding='utf-8',errors='replace'):
        m=re.search(r'at most (\d+) groups in one dispatch',l)
        if m: v.append((l[:27],int(m[1])))
    return v
for k in ['ka','kb']:
    fps,mesh,new=load(k); T=[ts(f['t']) for f in fps]
    sc=[i for i,f in enumerate(fps) if f['draws']>=1500]; lo,hi=T[sc[0]-1],T[sc[-1]]
    ms=[m for m in mesh if lo<ts(m['t'])<=hi and m['asked']>0]
    nd={round(ts(n['t']),1):n for n in new}
    print('==',k, 'max dispatch median/p90/max', [int(np.percentile([x[1] for x in maxd(k) if lo<ts(x[0])<=hi and x[1]>0],p)) for p in (50,90,100)])
    for cap in [1,2,4,8]:
        s=[m for m in ms if m['cap']==cap]
        if not s: continue
        ind=[];single=[]
        for m in s:
            n=None
            for dt in (0.0,0.1,-0.1,0.2,-0.2):
                n=nd.get(round(ts(m['t'])+dt,1))
                if n: break
            ind.append(n['ind'] if n else 0); single.append(n['single'] if n else 0)
        print(' cap',cap,'secs',len(s),'passes/batch %.2f'%(sum(m['passes'] for m in s)/sum(m['batches'] for m in s)),'batches/frame %.0f'%np.mean([m['batches'] for m in s]),'induced g/frame %.1f'%np.mean(ind),'solo %.1f'%np.mean(single),'dropped(mesh) %.1f'%np.mean([m['dropped'] for m in s]))
