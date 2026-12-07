import re
# Junta as linhas quebradas do log (UTF-16 -> converter antes, ver README) em registros.
TS=re.compile(r'^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+Z\s+(INFO|WARN|ERROR|DEBUG)\s+(\S+?):\s+(.*)$')
def records(path):
    cur=None
    for line in open(path,encoding='utf-8',errors='replace'):
        line=line.rstrip('\n')
        m=TS.match(line)
        if m:
            if cur: yield cur
            cur={'ts':line[:27],'lvl':m.group(1),'mod':m.group(2),'txt':m.group(3)}
        elif cur is not None:
            cur['txt']+=' '+line.strip()
    if cur: yield cur
