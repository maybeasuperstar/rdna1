from attr import *
def phases(se=0):
    out,bad=parse(se); cbs=cbs_and_barriers(out)
    batches=[]
    for cb in cbs:
        if cb['t1'] is None: continue
        evs=sorted(cb['ev'],key=lambda e:e['t'])
        def typ(e):
            if e['api']==2 and e['dims']==(1,1,1): return 'C'
            if e['api']==32: return 'M'
            if e['api']==31: return 'D'
            return 'o'
        T=[(e['t'],typ(e),e) for e in evs]
        i=0;n=len(T)
        while i<n:
            if T[i][1]=='C':
                j=i
                while j<n and T[j][1]=='C': j+=1
                k=j
                while k<n and T[k][1]=='M': k+=1
                m=k
                while m<n and T[m][1]=='D': m+=1
                if k>j and m>k:
                    nxt=T[m][0] if m<n else cb['t1']
                    batches.append(dict(cb=cb['id'],tC=T[i][0],tM=T[j][0],tD=T[k][0],tN=nxt,nC=j-i,nM=k-j,nD=m-k,bars=cb['bar']))
                    i=m;continue
            i+=1
    return batches,cbs
