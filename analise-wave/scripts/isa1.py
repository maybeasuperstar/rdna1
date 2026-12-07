import pickle, subprocess, re, collections, os
rows=pickle.load(open('/tmp/work/cs_rows2.pkl','rb'))
pats={
 'readlane':r'v_readlane|v_writelane','readfirst':r'v_readfirstlane','mbcnt':r'v_mbcnt','bperm':r'ds_bpermute|ds_permute','swz':r'ds_swizzle',
 'dpp':r'_dpp|dpp8|row_|quad_perm','permlane':r'v_permlane','lds':r'\bds_(read|write|add|load|store|cmpst|max|min|and|or|xor|append|consume)','barrier':r's_barrier',
 'wave64mask':r's\[\d+:\d+\], (exec|vcc)|exec, |vcc, ','packed':r'v_pk_|_f16|v_fma_mix|v_mad_mix','scratch':r'scratch_|buffer_store.*offen.*lds',
 'sad':r'v_cmp.*s\[\d+:\d+\]',
}
def dis(r):
    f='/tmp/work/elf/%x_%x.elf'%r['chash']
    return subprocess.run(['llvm-objdump','-d','--mcpu=gfx1010',f],capture_output=True,text=True).stdout
out=[]
for r in rows:
    if r['wave']!=64 and r['ms']<0.03: continue
    t=dis(r); lines=[l for l in t.splitlines() if '\t' in l and ':' in l]
    c={k:len(re.findall(p,t)) for k,p in pats.items()}
    c['ninst']=len(lines); r.update(c); out.append(r)
pickle.dump(out,open('/tmp/work/isa_rows.pkl','wb'))
w64=[r for r in out if r['wave']==64]
print(len(w64))
tot=collections.Counter()
for r in w64:
    tags=[k for k in ('readlane','mbcnt','bperm','swz','dpp','permlane') if r[k]]
    if r['lds'] and not r['barrier']: tags.append('LDS-sem-barrier')
    elif r['lds']: tags.append('LDS+barrier')
    if not tags: tags=['nenhum']
    key=','.join(tags); tot[key]+=1
    r['tags']=key
for k,v in tot.most_common(): print(v,k, '%.2f ms'%sum(r['ms'] for r in w64 if r['tags']==k))
