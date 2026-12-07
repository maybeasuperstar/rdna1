# Residual = privado - L_used (ledger da placa) - non_local_used. Constante ~6,6 GB em todos os runs.
import sys,os,statistics as st
from series import run
def f(r,k):
    try: return float(r.get(k,'nan'))
    except: return float('nan')
d=sys.argv[1]
for nme in sys.argv[2:]:
    rows=[r for r in run(os.path.join(d,nme+'.txt')) if 'process_private_mb' in r]
    res=[(f(r,'uptime_s'),f(r,'process_private_mb')-f(r,'L_used_mb')-f(r,'non_local_used_mb'),f(r,'working_set_mb')) for r in rows]
    res=[x for x in res if x[1]==x[1]]
    late=[x for x in res if x[0]>=150] or res[-5:]
    print(f"{nme:20s} resid t<60 {st.mean([x[1] for x in res if x[0]<60]):6.0f} | patamar média {st.mean([x[1] for x in late]):6.0f} min {min(x[1] for x in late):6.0f} max {max(x[1] for x in late):6.0f} | WS patamar {st.mean([x[2] for x in late]):6.0f}")
