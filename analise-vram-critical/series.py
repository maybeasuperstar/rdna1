# uso: PYTHONPATH=. python3 series.py <log> state,used_mb,budget_mb,targets_mb,...  (colunas do ledger; prefixos P_ pools, Z_ zombies, K_ kept)
import sys,re
from parse import records,kv
def snaps(p):
    cur=None
    for r in records(p):
        if r[1]!='victory_gpu::vram': continue
        s=r[2]
        if s.startswith('card memory ledger'):
            if cur: yield cur
            cur=kv(s); cur['ts']=r[0]
        elif cur is not None:
            if s.startswith('texture pools'): cur.update({'P_'+k:v for k,v in kv(s).items()})
            elif s.startswith('texture zombies'): cur.update({'Z_'+k:v for k,v in kv(s).items()})
            elif s.startswith('texture kept cleanup'):
                cur.update({'K_'+k:v for k,v in kv(s).items()})
                m=re.search(r'never: p (\d+) \((\d+) MB\) c (\d+) \((\d+) MB\)',s)
                if m: cur['never_p_mb']=m.group(2); cur['never_c_mb']=m.group(4)
    if cur: yield cur
if __name__=='__main__':
    cols=sys.argv[2].split(',')
    print('\t'.join(['ts']+cols))
    for d in snaps(sys.argv[1]): print('\t'.join([d['ts'][11:19]]+[str(d.get(c,'-')) for c in cols]))
