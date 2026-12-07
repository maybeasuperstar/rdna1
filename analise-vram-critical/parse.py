import re,sys
ansi=re.compile(r'\x1b\[[0-9;]*m')
ts=re.compile(r'^(\d{4}-\d\d-\d\dT[\d:.]+)Z\s+(\w+)\s+([\w:]+):\s*(.*)$')
def records(path):
    raw=open(path,'rb').read()
    enc='utf-16-le' if raw[:2]==b'\xff\xfe' else 'utf-8'
    txt=ansi.sub('',raw.decode(enc,errors='replace')).replace('\r','')
    cur=None
    for line in txt.split('\n'):
        m=ts.match(line)
        if m:
            if cur: yield cur
            cur=[m.group(1),m.group(3),m.group(4)]
        elif cur is not None:
            cur[2]+=' '+line
    if cur: yield cur
def kv(s):
    return {k:v.strip('"') for k,v in re.findall(r'(\w+)=("[^"]*"|\([^)]*\)|\[[^\]]*\]|[^\s,]+)',s)}
