from owned import *
import json
def pipe_table(cos):
    P={}
    for h,elf in cos.items():
        md,ef=meta(elf)
        if not md: continue
        pl=md['amdpal.pipelines'][0]
        st={}
        for k,v in pl.get('.hardware_stages',{}).items():
            st[k]=dict(vgpr=v.get('.vgpr_count'),sgpr=v.get('.sgpr_count'),wave=v.get('.wavefront_size'),lds=v.get('.lds_size',0),scratch=v.get('.scratch_memory_size',0),scr=v.get('.scratch_en',False))
        P[h]=dict(type=pl.get('.type'),stages=st,size=len(elf))
    return P
def waves_per_simd(vgpr,wave):
    if not vgpr: return 20
    gran=8 if wave==32 else 4
    alloc=((vgpr+gran-1)//gran)*gran
    return min(20, 1024//alloc) if wave==32 else min(10,512//alloc)
