import pickle,collections,random,heapq,sys
import numpy as np
CPT=15.3056; MS=CPT*1e5   # ciclos por ms
NODES=pickle.load(open('nodes.pkl','rb'))
CW=720.0; CR=36*1024.0   # waves e VGPR-slots por SE (wave32)
# ---- intervalos ocupados
exec(open('own4.py').read().split('t=t.astype')[0])
R_=None
ivs=np.array(ivc)  # (a,z) ciclos
starts=ivs[:,0]
def iv_of(tm):
    k=np.searchsorted(starts,tm,side='right')-1
    return max(k,0)
# ---- pure CBs
cbd=collections.defaultdict(lambda:0)
for r in NODES:
    if r['api'] in (0,1,3,30,31,8,9): cbd[r['cb']]+=1
for r in NODES:
    r['pure']= cbd[r['cb']]==0
    r['iv']=iv_of(r['t'])
    a=r['act']; 
    r['w']= r['oi']/(a*MS) if a>1e-9 else 0.0
    v=r['vgpr'] or 64
    alloc=((v+7)//8)*8 if (r['wave'] or 32)==32 else ((v+3)//4)*4*2
    r['reg']=r['w']*alloc
    r['dead']=max(r['own']-r['act'],0.0)
    r['nat']= r['cat'].startswith('cs-nativo')
byiv=collections.defaultdict(list)
for r in NODES: byiv[r['iv']].append(r)
# ---- batches de malha por CB (Cv+ MC+ MD+)
def tag_batches(nodes):
    # k = indice do lote; marca r['b'] e r['bk'] (cv/mc/md)
    i=0;n=len(nodes);b=0
    for r in nodes: r['b']=None
    while i<n:
        if nodes[i]['cat']=='mesh:Convert' and nodes[i]['cb']:
            j=i
            while j<n and nodes[j]['cat']=='mesh:Convert' and nodes[j]['cb']==nodes[i]['cb']: j+=1
            k=j
            while k<n and nodes[k]['cat'].startswith('mesh:MeshCS') and nodes[k]['cb']==nodes[i]['cb']: k+=1
            m=k
            while m<n and nodes[m]['cat']=='mesh:MeshDraw' and nodes[m]['cb']==nodes[i]['cb']: m+=1
            if k>j and m>k:
                for q in range(i,m): nodes[q]['b']=b
                b+=1; i=m; continue
        i+=1
    return b
for k,nodes in byiv.items(): tag_batches(nodes)
# ---- atribuicao
def assign(scn,r):
    if scn=='S1': return 'C' if r['pure'] else 'G'
    if scn=='S2': return 'C' if r['nat'] else 'G'
    if scn=='S3': return 'C' if (r['nat'] or r['cat']=='mesh:Convert' or r['cat'].startswith('mesh:MeshCS')) else 'G'
    if scn=='S4': return 'C' if (r['cat']=='mesh:Convert' or r['cat'].startswith('mesh:MeshCS')) else 'G'
    if scn=='S0': return 'G'
def group(scn,r):
    # grupos para sorteio de dependencia entre blocos
    if scn in('S1',): return assign(scn,r)
    if scn in('S2',): return assign(scn,r)
    if r['b'] is not None: return 'M'      # cadeia de malha como bloco
    return assign(scn,r)
def build(nodes,scn,p,Rring,rng):
    n=len(nodes); q=[assign(scn,r) for r in nodes]
    deps=[[] for _ in range(n)]
    # blocos = (cb, fila) em ordem do primeiro no
    import bisect
    order=[];seen={}
    for i,r in enumerate(nodes):
        key=(r['cb'],q[i])
        if key not in seen: seen[key]=[i]; order.append(key)
        else: seen[key].append(i)
    hist={'C':[],'G':[]}
    for key in order:
        lst=seen[key]; f=lst[0]; Q=key[1]; O='G' if Q=='C' else 'C'
        for blk in reversed(hist[O][-3:]):
            if rng.random()<p:
                j=bisect.bisect_left(blk,f)-1
                if j>=0: deps[f].append(blk[j])
                break
        hist[Q].append(lst)
    if scn in('S3','S4'):
        lastMC={};lastMD={};firstCv={};firstMD={}
        for i,r in enumerate(nodes):
            b=r['b']
            if b is None: continue
            c=r['cat']
            if c.startswith('mesh:MeshCS'): lastMC[b]=i
            elif c=='mesh:MeshDraw':
                lastMD[b]=i; firstMD.setdefault(b,i)
            elif c=='mesh:Convert': firstCv.setdefault(b,i)
        for b,i in firstMD.items():
            if b in lastMC: deps[i].append(lastMC[b])
        for b,i in firstCv.items():
            if b-Rring in lastMD: deps[i].append(lastMD[b-Rring])
    return q,deps

def group_fine(scn,r):
    if scn in('S1','S2'): return assign(scn,r)
    if r['b'] is not None: return 'M'
    return assign(scn,r)
def build_fine(nodes,scn,p,Rring,rng):
    """granularidade fina: blocos = corridas consecutivas do mesmo grupo (cada troca de fila e uma aresta com prob p)"""
    n=len(nodes); q=[assign(scn,r) for r in nodes]
    g=[group_fine(scn,r) for r in nodes]
    deps=[[] for _ in range(n)]
    blocks=[];s0=0
    for i in range(1,n+1):
        if i==n or g[i]!=g[i-1]: blocks.append((s0,i-1)); s0=i
    for bi in range(1,len(blocks)):
        first=blocks[bi][0]; k=bi-1
        while k>=0:
            if rng.random()<p: deps[first].append(blocks[k][1]); break
            k-=1
    if scn in('S3','S4'):
        lastMC={};lastMD={};firstCv={};firstMD={}
        for i,r in enumerate(nodes):
            b=r['b']
            if b is None: continue
            c=r['cat']
            if c.startswith('mesh:MeshCS'): lastMC[b]=i
            elif c=='mesh:MeshDraw': lastMD[b]=i; firstMD.setdefault(b,i)
            elif c=='mesh:Convert': firstCv.setdefault(b,i)
        for b,i in firstMD.items():
            if b in lastMC: deps[i].append(lastMC[b])
        for b,i in firstCv.items():
            if b-Rring in lastMD: deps[i].append(lastMD[b-Rring])
    return q,deps

def simulate(nodes,q,deps,L,eta,H):
    n=len(nodes)
    # original serial prefix
    pre=np.concatenate([[0],np.cumsum([r['own'] for r in nodes])])
    rel=[max(0.0,pre[i]-H) for i in range(n)]
    qs={'C':[i for i in range(n) if q[i]=='C'],'G':[i for i in range(n) if q[i]=='G']}
    ptr={'C':0,'G':0}
    fin=[None]*n
    cur={'C':None,'G':None}  # (i,phase,rem)
    t=0.0
    def ready(i,now):
        lat=0.0
        for u in deps[i]:
            if fin[u] is None: return None
            lat=max(lat,fin[u]+(L if q[u]!=q[i] else 0.0))
        return max(lat,rel[i])
    def phases(r):
        d=r['dead']/2; a=min(r['act'],r['own'])
        return [['d',d],['a',a],['d',d]]
    done=0
    while done<n:
        # tenta iniciar nos em filas livres
        for Q in 'CG':
            if cur[Q] is None and ptr[Q]<len(qs[Q]):
                i=qs[Q][ptr[Q]]
                rd=ready(i,t)
                if rd is not None and rd<=t+1e-12:
                    ph=phases(nodes[i]); cur[Q]=[i,ph,0]
        act={Q:cur[Q] for Q in 'CG' if cur[Q] is not None}
        if not act:
            # salta ate o proximo pronto
            cand=[]
            for Q in 'CG':
                if ptr[Q]<len(qs[Q]):
                    rd=ready(qs[Q][ptr[Q]],t)
                    if rd is not None: cand.append(rd)
            if not cand: raise RuntimeError('deadlock')
            t=max(t,min(cand)); continue
        # taxas
        rates={}
        aq=[Q for Q in act if act[Q][1][act[Q][2]][0]=='a']
        if len(aq)==2:
            w=sum(nodes[act[Q][0]]['w'] for Q in aq); rg=sum(nodes[act[Q][0]]['reg'] for Q in aq)
            f=min(1.0,CW/max(w,1e-9),CR/max(rg,1e-9))/(1+eta)
            for Q in aq: rates[Q]=f
        for Q in act:
            if Q not in rates: rates[Q]=1.0
        # proximo evento
        dtm=1e18
        for Q in act:
            i,ph,k=act[Q]; rem=ph[k][1]; dtm=min(dtm,rem/rates[Q] if rates[Q]>0 else 1e18)
        # tambem proximo tempo em que fila ociosa pode comecar
        for Q in 'CG':
            if cur[Q] is None and ptr[Q]<len(qs[Q]):
                rd=ready(qs[Q][ptr[Q]],t)
                if rd is not None and rd>t: dtm=min(dtm,rd-t)
        dtm=max(dtm,0.0)
        t+=dtm
        for Q in list(act):
            i,ph,k=act[Q]; ph[k][1]-=dtm*rates[Q]
            if ph[k][1]<=1e-12:
                k+=1
                while k<3 and ph[k][1]<=1e-12: k+=1
                if k>=3:
                    fin[i]=t; cur[Q]=None; ptr[Q]+=1; done+=1
                else: act[Q][2]=k
    return t
def run(scn,p,eta,L,H,Rring=2,seeds=5,fine=False):
    res=[]
    for sd in range(seeds if p not in (0,1) else 1):
        rng=random.Random(sd); tot=0.0
        for k,nodes in sorted(byiv.items()):
            q,deps=(build_fine if fine else build)(nodes,scn,p,Rring,rng)
            tot+=simulate(nodes,q,deps,L,eta,H)
        res.append(tot)
    return np.mean(res),np.std(res)
if __name__=='__main__':
    base=sum(r['own'] for r in NODES); print('base',base)
    m,_=run('S0',0,0,0,1e9,seeds=1); print('S0 (1 fila) =',m)
    m,_=run('S3',1.0,0,0,1e9,seeds=1); print('S3 p=1 =',m)
