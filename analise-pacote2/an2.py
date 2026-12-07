import sys,re,statistics as st
sys.path[:0]=['/mnt/project-files/analise-pacote2','/home/user/runs']
import parse2 as p
import an1
def kinds(k):
    out={}
    for l in open(k+'.j',encoding='utf-8'):
        if 'title memory by kind' not in l: continue
        t=l[:27]
        d={}
        m=re.search(r'pool \(guards\): ([\d.]+) refreshes \(([\d.]+) ms of all threads.*?([\d.]+) kernel askings \(([\d.]+) ms.*?([\d.]+) guard passes \(([\d.]+) ms.*?([\d.]+) write faults \(([\d.]+) ms waiting',l)
        if m: d.update(pool_ref=float(m[1]),pool_ms=float(m[2]),pool_ask_ms=float(m[4]),pass_ms=float(m[6]),faults=float(m[7]),fault_wait=float(m[8]))
        m=re.search(r"private watched: ([\d.]+) refreshes \(([\d.]+) ms",l); 
        if m: d['priv_ms']=float(m[2])
        m=re.search(r"write-combined: ([\d.]+) refreshes \(([\d.]+) ms",l)
        if m: d['wc_ms']=float(m[2])
        m=re.search(r"The guards' lock held alone ([\d.]+) ms",l)
        if m: d['lock_held']=float(m[1])
        d['lock_waited']=sum(float(x) for x in re.findall(r'waited ([\d.]+) ms',l))
        m=re.search(r"Kernel askings refused ([\d.]+) \(([\d.]+) ms",l)
        if m: d['refused_ms']=float(m[2])
        out[t]=d
    return out
if __name__=='__main__':
    for k in ('2a','2b'):
        kd=kinds(k)
        rows=an1.sel(k,None)
        ds=[kd[r['t']] for r in rows if r['t'] in kd]
        print(k,len(ds))
        for key in ('pool_ref','pool_ms','pool_ask_ms','pass_ms','faults','fault_wait','priv_ms','wc_ms','lock_held','lock_waited','refused_ms'):
            v=[d[key] for d in ds if key in d]
            print('  ',key,round(st.mean(v),2),round(st.median(v),2),'max',round(max(v),1))
