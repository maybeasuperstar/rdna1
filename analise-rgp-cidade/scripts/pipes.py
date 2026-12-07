from common import *
import io, msgpack
from elftools.elf.elffile import ELFFile
def code_objects(path='/mnt/user-data/uploads/victory-data/capture-city-a1ce1f4.rgp'):
    f=open(path,'rb');m=mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ)
    T=pickle.load(open('/tmp/work/T.pkl','rb'))
    res={}
    for nm,w in T:
        if nm!='CodeObject': continue
        h=struct.unpack_from('<2Q',m,w[2]+8)
        elf=bytes(m[w[4]:w[4]+w[5]])
        res[h]=elf
    return res
def meta(elf):
    ef=ELFFile(io.BytesIO(elf)); out={}
    for sec in ef.iter_sections():
        if sec.header.sh_type=='SHT_NOTE' or sec.name.startswith('.note'):
            for n in sec.iter_notes():
                if n['n_type'] in (32,13,'NT_AMDGPU_METADATA') or 'AMDGPU' in str(n['n_name']) or 'AMD' in str(n['n_name']):
                    d=n['n_desc']
                    if isinstance(d,str): d=d.encode('latin1')
                    try:
                        return msgpack.unpackb(d,raw=False,strict_map_key=False), ef
                    except Exception as e: out['err']=str(e)
    return None,ef
if __name__=='__main__':
    cos=code_objects(); print(len(cos))
    h,elf=next(iter(cos.items()))
    md,ef=meta(elf)
    print(md if md is None else str(md)[:1500])
    print([s.name for s in ef.iter_sections()])
