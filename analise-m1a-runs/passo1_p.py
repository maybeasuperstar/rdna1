import re,statistics as st,sys
def load(k):
    new=[];fps=[];mesh=[];fl=[]
    for l in open(k+'.j',encoding='utf-8',errors='replace'):
        t=l[:27]
        m=re.search(r'host: ([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) preparing: copies ([\d.]+) ms ([\d.]+) MB, textures ([\d.]+) ms',l)
        if m:
            d=re.search(r', (\d+) draws/frame',l)
            fps.append(dict(t=t,fps=float(m[1]),ms=float(m[2]),draws=int(d[1]) if d else 0));continue
        m=re.search(r'left out per frame.*?: (\d+) in all; (\d+) caused by the batch.*?, (\d+) of a record too big.*?, (\d+) of a record that fits.*?; (\d+) lists told.*?halved (\d+) and doubled (\d+) times, now (\d+)',l)
        if m: new.append(dict(t=t,**dict(zip('all ind single multi bad halved doubled cap'.split(),map(int,m.groups()))))); continue
        m=re.search(r'indirect mesh dispatches: the largest group count asked for (\d+).*?, ([\d.]+) groups asked per frame; at most (\d+) groups in one dispatch, ([\d.]+) groups per frame past the output buffer.*?([\d.]+) passes a frame batched in ([\d.]+) batches.*?now (\d+) for groups',l)
        if m: mesh.append(dict(t=t,asked=float(m[2]),dropped=float(m[4]),passes=float(m[5]),batches=float(m[6]),cap=int(m[7])));continue
    return fps,mesh,new
for k in ['ka','kb']:
    fps,mesh,new=load(k)
    print(k,len(fps),len(mesh),len(new))

def ts(t): 
    import datetime
    return datetime.datetime.strptime(t[:26],'%Y-%m-%dT%H:%M:%S.%f').timestamp()
import numpy as np
res={}
for k in ['ka','kb']:
    fps,mesh,new=load(k)
    T=[ts(f['t']) for f in fps]
    print('\n==',k,'fps lines',len(fps),'interval',np.median(np.diff(T)))
    sc=[i for i,f in enumerate(fps) if f['draws']>=1500]
    print('scene fps-lines',len(sc),'first',fps[sc[0]]['t'][11:19],'last',fps[sc[-1]]['t'][11:19], 'duration s',T[sc[-1]]-T[sc[0]])
    # per-window rows
    rows=[]
    for i in sc:
        lo=T[i-1] if i>0 else T[i]-5; hi=T[i]
        ms=[m for m in mesh if lo<ts(m['t'])<=hi and m['asked']>0]
        nw=[m for m in new if lo<ts(m['t'])<=hi]
        if not ms: continue
        f=fps[i]
        rows.append(dict(ms=f['ms'],draws=f['draws'],fps=f['fps'],passes=np.mean([m['passes'] for m in ms]),batches=np.mean([m['batches'] for m in ms]),
          cap=np.mean([m['cap'] for m in ms]),dropped=np.mean([m['dropped'] for m in ms]),asked=np.mean([m['asked'] for m in ms]),
          ind=np.mean([n['ind'] for n in nw]) if nw else 0, single=np.mean([n['single'] for n in nw]) if nw else 0, multi=np.mean([n['multi'] for n in nw]) if nw else 0,
          halved=sum(n['halved'] for n in nw), doubled=sum(n['doubled'] for n in nw), n=len(ms)))
    res[k]=rows
    R=lambda key: np.array([r[key] for r in rows])
    print('windows',len(rows),'mean ms',R('ms').mean(),'mean draws',R('draws').mean(),'median ms',np.median(R('ms')),'fps mean',R('fps').mean())
    print('passes/batch',(R('passes').sum()/max(R('batches').sum(),1e-9)),'batches/frame',R('batches').mean(),'passes/frame',R('passes').mean())
    # per-second cap distribution in scene
    secs=[m for m in mesh if m['asked']>0 and any(T[i-1]<ts(m['t'])<=T[i] for i in sc if i>0)]
    caps=np.array([m['cap'] for m in secs]);print('secs',len(secs),'cap>=4 %',100*(caps>=4).mean(),'cap<=2 %',100*(caps<=2).mean(),'cap==1 %',100*(caps==1).mean(),'cap==8 %',100*(caps==8).mean())
    print('dropped/frame',R('dropped').mean(),'asked/frame',R('asked').mean(),'drop %',100*R('dropped').sum()/R('asked').sum())
    print('ind',R('ind').mean(),'single',R('single').mean(),'multi',R('multi').mean(),'halved',R('halved').sum(),'doubled',R('doubled').sum())
