from sim import *
H=0x<hash>
ids=[i for i,r in enumerate(NODES) if r['h']==H]
r=NODES[ids[0]]; k=r['iv']; nodes=byiv[k]
print('cb',r['cb'],'intervalo',k,'own interval %.2f'%sum(x['own'] for x in nodes))
cat=collections.Counter(); 
for x in nodes: cat[x['cat'].split('(')[0]]+=x['own']
print({a:round(b,2) for a,b in cat.items()})
# intervalos vizinhos
for kk in range(k-2,k+3):
    if kk in byiv: print(kk,'own %.2f'%sum(x['own'] for x in byiv[kk]), 'gfx+MD %.2f'%sum(x['own'] for x in byiv[kk] if x['cat'].startswith('gfx') or x['cat']=='mesh:MeshDraw'))
print('gaps entre intervalos (ms) em torno:',[(kk,round((ivc[kk][0]-ivc[kk-1][1])/MS,2)) for kk in range(max(1,k-2),min(len(ivc),k+3))])
ivs_len=[(z-a)/MS for a,z in ivc]; print('n iv',len(ivc),'soma %.1f'%sum(ivs_len))
