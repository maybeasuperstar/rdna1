from pipes import *
import json, subprocess, os, re
cos=code_objects()
rows=[]
os.makedirs('/tmp/work/elf',exist_ok=True)
for ch,elf in cos.items():
    md,ef=meta(elf)
    if not md: continue
    for p in md['amdpal.pipelines']:
        if p['.type']!='Cs': continue
        st=p['.hardware_stages']['.cs']
        sh=p['.shaders']['.compute']
        r=dict(chash=ch, api=tuple(sh['.api_shader_hash']), wave=st['.wavefront_size'], vgpr=st['.vgpr_count'], sgpr=st['.sgpr_count'],
               lds=st.get('.lds_size',0), scratch=st.get('.scratch_memory_size',0), threads=p.get('.threads_per_group') or st.get('.threadgroup_dimensions'),
               text=ef.get_section_by_name('.text').header.sh_size, fp16=st.get('.fp16_overflow'))
        r['_elf']=elf
        rows.append(r)
print(len(rows))
import collections
c=collections.Counter(r['wave'] for r in rows); print(c)
pickle.dump([{k:v for k,v in r.items() if k!='_elf'} for r in rows],open('/tmp/work/cs_rows.pkl','wb'))
for r in rows:
    open('/tmp/work/elf/%x_%x.elf'%r['chash'],'wb').write(r['_elf'])
k=rows[0]; print({a:b for a,b in k.items() if a!='_elf'})
md,ef=meta(rows[0]['_elf']); print(json.dumps(md['amdpal.pipelines'][0]['.hardware_stages'],default=str)[:1500])
