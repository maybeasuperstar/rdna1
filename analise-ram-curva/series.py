import sys,re
from rec import records
def kv(t):
    d={}
    for m in re.finditer(r'(\w+)=("[^"]*"|\S+)',t): d[m.group(1)]=m.group(2).strip('"')
    return d
def run(path):
    """Uma linha por 'vram: process memory' (10 s): privado, WS, non_local + ledger + pools + zombies + kept cleanup."""
    rows=[];cur={}
    for r in records(path):
        t=r['txt']
        if t.startswith('process memory'):
            if cur: rows.append(cur)
            cur=kv(t); cur['ts']=r['ts'][11:19]
        elif t.startswith('card memory ledger'):
            d=kv(t)
            for k in ('state','used_mb','budget_mb','committed_textures_mb','texture_pool_mb','targets_mb','frame_buffers_mb','scratch_mb','driver_slack_mb','texture_quota_mb'): cur['L_'+k]=d.get(k)
        elif t.startswith('texture pools'):
            d=kv(t)
            for k in ('texture_blocks_mb','texture_held_mb','texture_free_mb','staging_blocks_mb','textures_let_go_mb'): cur['P_'+k]=d.get(k)
        elif t.startswith('texture zombies'):
            d=kv(t)
            for k in ('committed_mb','pooled_mb','target_mb','idle_held_by_lists_mb','idle_held_by_slots_mb'): cur['Z_'+k]=d.get(k)
        elif t.startswith('texture kept cleanup'):
            d=kv(t)
            for k in ('idle_held_visible_mb','idle_held_blind_mb'): cur['K_'+k]=d.get(k)
    if cur: rows.append(cur)
    return rows
if __name__=='__main__':
    rows=run(sys.argv[1]); step=int(sys.argv[2]) if len(sys.argv)>2 else 1
    cols=['uptime_s','process_private_mb','working_set_mb','page_faults_per_s','non_local_used_mb','L_state','L_used_mb','L_committed_textures_mb','L_texture_pool_mb','P_staging_blocks_mb','Z_idle_held_by_slots_mb']
    print('\t'.join(cols))
    for i,r in enumerate(rows):
        if i%step==0 or i==len(rows)-1: print('\t'.join(str(r.get(c,'')) for c in cols))
