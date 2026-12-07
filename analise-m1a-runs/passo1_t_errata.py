import re,numpy as np,datetime
def ts(t): return datetime.datetime.strptime(t[:26],'%Y-%m-%dT%H:%M:%S.%f').timestamp()
def load(k):
    fps=[];mesh=[];card=[]
    for l in open(k+'.j',encoding='utf-8',errors='replace'):
        t=l[:27]
        m=re.search(r'host: ([\d.]+) fps, ([\d.]+) ms/frame \(.*?\), (\d+) draws/frame, dropped (\d+) without a host pipeline \((\d+) being made\)',l)
        if m: fps.append(dict(t=ts(t),ts=t,ms=float(m[2]),draws=int(m[3]),making=int(m[5])));continue
        m=re.search(r"the card's clock per frame: nothing of ours queued ([\d.]+) ms \(the card about (\d+)% busy by this count\), ([\d.]+) ms of that while",l)
        if m: card.append(dict(t=ts(t),idle=float(m[1]),busy=float(m[2]),behind=float(m[3])));continue
        m=re.search(r'groups asked per frame; at most (\d+) groups.*?([\d.]+) passes a frame batched in ([\d.]+) batches.*?now (\d+) for groups',l)
        if m and float(m[2])>0: mesh.append(dict(t=ts(t),passes=float(m[2]),batches=float(m[3])))
    return fps,mesh,card
out={}
for k in ['ka','kb']:
    fps,mesh,card=load(k)
    rows=[]
    for i,f in enumerate(fps):
        if f['draws']<=1000 or f['making']!=0: continue
        lo=fps[i-1]['t'] if i else f['t']-5.5
        c=[x for x in card if lo<x['t']<=f['t']]; m=[x for x in mesh if lo<x['t']<=f['t']]
        if not c or not m: continue
        busy=np.mean([x['busy'] for x in c])/100
        rows.append(dict(ms=f['ms'],draws=f['draws'],busy=f['ms']*busy,idle=f['ms']*(1-busy),behind=np.mean([x['behind'] for x in c]),passes=np.mean([x['passes'] for x in m]),batches=np.mean([x['batches'] for x in m]),ts=f['ts']))
    out[k]=rows
    R=lambda key:np.array([r[key] for r in rows])
    allf=[f for f in fps if f['draws']>1000 and f['making']==0]
    print(k,'windows(draws>1000,making=0)',len(allf),'with card+mesh',len(rows),'>500ms:',sum(1 for f in allf if f['ms']>500),'(draws>=1500 only, any making:',sum(1 for f in fps if f['ms']>500 and f['draws']>=1500),')')
    print('  median ms %.0f ; busy med %.1f mean %.1f ; idle med %.1f mean %.1f ; behind med %.1f mean %.1f'%(np.median(R('ms')),np.median(R('busy')),R('busy').mean(),np.median(R('idle')),R('idle').mean(),np.median(R('behind')),R('behind').mean()))
    print('  passes/frame mean %.0f batches/frame mean %.0f'%(R('passes').mean(),R('batches').mean()))
# controlled: batches ~ a*passes+b+ g*B
X=[];Y=[];G=[]
for g,k in enumerate(['ka','kb']):
    for r in out[k]: X.append(r['passes']);Y.append(r['batches']);G.append(g)
X=np.array(X);Y=np.array(Y);G=np.array(G)
A=np.vstack([X,G,np.ones_like(X)]).T;c=np.linalg.lstsq(A,Y,rcond=None)[0];print('batches = %.3f*passes %+.0f*B %+.0f'%tuple(c))
# busy ms by draws band
for a,b in [(1000,5000),(5000,9000),(9000,13000)]:
    for k in ['ka','kb']:
        s=[r for r in out[k] if a<=r['draws']<b]
        if s: print(' band',a,b,k,len(s),'busy %.0f idle %.0f ms %.0f passes %.0f'%(np.mean([r['busy'] for r in s]),np.mean([r['idle'] for r in s]),np.mean([r['ms'] for r in s]),np.mean([r['passes'] for r in s])))
# gpu busy controlled for draws and passes
D=np.array([r['draws'] for k in ['ka','kb'] for r in out[k]]);Bz=np.array([r['busy'] for k in ['ka','kb'] for r in out[k]]);Idl=np.array([r['idle'] for k in ['ka','kb'] for r in out[k]])
for name,v in [('busy',Bz),('idle',Idl)]:
    A=np.vstack([D/1000,X/1000,G,np.ones_like(D)]).T;c=np.linalg.lstsq(A,v,rcond=None)[0];print(name,'B effect controlling draws+passes: %+.1f ms'%c[2])
    A=np.vstack([D/1000,G,np.ones_like(D)]).T;c=np.linalg.lstsq(A,v,rcond=None)[0];print(name,'B effect controlling draws: %+.1f ms'%c[1])
print('--- robust')
for a,b in [(5000,9000),(9000,13000)]:
    for k in ['ka','kb']:
        s=[r for r in out[k] if a<=r['draws']<b]
        print(' band',a,b,k,len(s),'busy median %.0f mean %.0f ; busy/kdraws %.1f'%(np.median([r['busy'] for r in s]),np.mean([r['busy'] for r in s]),np.mean([r['busy']/r['draws']*1000 for r in s])))
Bt=np.array([r['batches'] for k in ['ka','kb'] for r in out[k]])
A=np.vstack([D/1000,X/1000,Bt/1000,np.ones_like(D)]).T;c=np.linalg.lstsq(A,Bz,rcond=None)[0];print('busy ~ kdraws %.1f, kpasses %.1f, kbatches %.1f (ms per 1000)'%tuple(c[:3]))
