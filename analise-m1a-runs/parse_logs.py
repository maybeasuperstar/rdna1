import re,statistics as st,sys,json
def norm(l): return re.sub(r'\s+',' ',l)
def load(k):
    blocks=[];fps=[]
    cur={}
    for l in open(k+'.j',encoding='utf-8'):
        l=norm(l)
        t=l[:27]
        m=re.search(r'host: ([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) preparing: copies ([\d.]+) ms ([\d.]+) MB, textures ([\d.]+) ms',l)
        if m:
            d=re.search(r', (\d+) draws/frame',l)
            fps.append(dict(t=t,fps=float(m[1]),ms=float(m[2]),prep=float(m[3]),copies=float(m[4]),tex=float(m[6]),draws=int(d[1])))
            continue
        m=re.search(r"the card's clock per frame: nothing of ours queued ([\d.]+) ms \(the card about (\d+)% busy by this count\), ([\d.]+) ms of that while.*stood waiting for the card ([\d.]+) ms",l)
        if m:
            cur.update(t=t,idle=float(m[1]),busy=float(m[2]),behind=float(m[3]),stood=float(m[4]))
            blocks.append(cur); cur={}; continue
        m=re.search(r'indirect mesh dispatches: the largest group count asked for (\d+).*?, ([\d.]+) groups asked per frame; at most (\d+) groups in one dispatch, ([\d.]+) groups per frame past the output buffer.*?([\d.]+) passes a frame batched in ([\d.]+) batches.*?now (\d+) for groups',l)
        if m:
            cur=dict(asked=float(m[2]),dropped=float(m[4]),passes=float(m[5]),batches=float(m[6]),cap=int(m[7])); continue
        m=re.search(r"6b\): total ([\d.]+) \(the frame line's [\d.]+\);(.*?);? ?and parked at the ceiling.*?idled: ([\d.]+) ms",l)
        if m:
            cur['bystage']={a:float(b) for a,b in re.findall(r'(\w+) ([\d.]+)',m[2])}; cur['parked']=float(m[3]); continue
        m=re.search(r"work by stage, ms per frame \(idle card or not\): (.*)$",l)
        if m:
            cur['work']={a:float(b) for a,b in re.findall(r'(\w+) ([\d.]+)',m[1])}; continue
        m=re.search(r"landings \(ANALISE-PLACA-SECA 6c\): ([\d.]+) a frame, ([\d.]+) ms a frame, mean ([\d.]+) ms, the largest of the second ([\d.]+) ms",l)
        if m: cur['land']=(float(m[1]),float(m[2]),float(m[3]),float(m[4])); continue
        m=re.search(r'ended per frame.*?: ([\d.]+) batches of ([\d.]+) passes on average; (.*?); of the set_targets ones ([\d.]+) a frame',l)
        if m:
            cur['fl']=float(m[1]); cur['fl_avg']=float(m[2]); cur['causes']={a:(float(b),float(c)) for a,b,c in re.findall(r'(\w+) ([\d.]+) \(([\d.]+) passes each\)',m[3])}; cur['tgt_same']=float(m[4]); continue
        m=re.search(r'atomic indirect mesh batches per frame.*?: ([\d.]+) batches, ([\d.]+) passes, ([\d.]+) UAV barriers.*?; ([\d.]+) batches could not',l)
        if m: cur['atomic']=(float(m[1]),float(m[2]),float(m[3]),float(m[4]))
    return blocks,fps

def attach(blocks,fps):
    """per fps line: the blocks in the preceding window (by timestamp)"""
    out=[]
    prev=''
    for f in fps:
        bs=[b for b in blocks if prev< b['t'] <= f['t']]
        prev=f['t']
        out.append((f,bs))
    return out
