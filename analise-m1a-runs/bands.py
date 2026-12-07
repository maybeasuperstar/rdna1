import sys; sys.path.insert(0,'/tmp/runs')
from an2 import *
import statistics as st
bands=[(1000,4000),(4000,6000),(6000,8000),(8000,100000)]
def mean(x): return sum(x)/len(x) if x else float('nan')
res={}
for k in 'AB':
    blocks,fps=load(k)
    w=attach(blocks,fps)
    w=[(f,bs) for f,bs in w if f['draws']>1000 and bs]
    print(f'== {k}: {len(w)} windows in scene; total scene seconds approx {len(w)*5.4:.0f}')
    for lo,hi in bands+[(1000,100000)]:
        s=[(f,bs) for f,bs in w if lo<=f['draws']<hi]
        if len(s)<3: print(f' {lo}-{hi}: n={len(s)}'); continue
        ms=[f['ms'] for f,_ in s]
        def bm(key): return mean([mean([b[key] for b in bs if key in b]) for f,bs in s if any(key in b for b in bs)])
        busyms=[f['ms']*mean([b['busy'] for b in bs])/100 for f,bs in s]
        print(f' {lo}-{hi}: n={len(s)} draws {st.median([f["draws"] for f,_ in s]):.0f} ms med {st.median(ms):.0f} mean {mean(ms):.0f} | card busy ms med {st.median(busyms):.0f} | idle {bm("idle"):.0f} behind {bm("behind"):.0f} stood {bm("stood"):.0f} | copies {st.median([f["copies"] for f,_ in s]):.0f} prep {st.median([f["prep"] for f,_ in s]):.0f}')
        print(f'     passes/frame {bm("passes"):.0f} batches/frame {bm("batches"):.0f} dropped groups/frame {bm("dropped"):.0f} cap(mean) {bm("cap"):.1f} parked {bm("parked"):.2f} landing max(mean) {mean([mean([b["land"][3] for b in bs if "land" in b]) for f,bs in s if any("land" in b for b in bs)]):.1f}')
