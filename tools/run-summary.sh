#!/usr/bin/env bash
# Resumo de um run (barco = os ultimos SECS segundos com o victory.exe vivo): fps do log x memoria do CSV.
# Uso: run-summary.sh <log UTF-16 do run> <csv do mem-sampler> [SECS=180]
# CSV bruto com virgula decimal (sampler antigo) ou ponto (sampler novo): os dois sao aceitos.
set -euo pipefail
log=$1; csv=$2; secs=${3:-180}
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
tr -d '\r' < "$csv" | tail -n +2 | awk -F, '
  NF==16 { printf "%s,%s.%s,%s,%s,%s,%s,%s.%s,%s.%s,%s,%s.%s,%s.%s\n",$1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16; next }
  NF==11 { print; next }' > "$tmp/csv"
iconv -f UTF-16LE -t UTF-8 "$log" | sed 's/\x1b\[[0-9;?]*[A-Za-z]//g' \
 | awk '/^20[0-9][0-9]-[0-9][0-9]-[0-9][0-9]T/{if(r!="")print r; r=$0; next}{r=r" "$0}END{print r}' > "$tmp/joined"
grep "victory_gpu::host: [0-9.]* fps" "$tmp/joined" \
 | sed -E 's/^(20..-..-..T[0-9:]{8})[0-9.]*Z .*host: ([0-9.]+) fps, ([0-9.]+) ms\/frame \(([0-9.]+).*copies ([0-9.]+) ms.*; ([0-9.]+) on the GPU; ([0-9.]+) copying back.*/\1 \2 \3 \4 \6 \7/' > "$tmp/fps"
# janela: ultimos SECS s com vic_private > 1 GB
awk -F, -v secs="$secs" '
  function t(s){ split(substr(s,12,8),a,":"); return a[1]*3600+a[2]*60+a[3] }
  $7>1 { n++; T[n]=t($1); L[n]=$0 }
  END { last=T[n]; for(i=1;i<=n;i++) if(T[i]>=last-secs) print L[i] }' "$tmp/csv" > "$tmp/boat"
from=$(head -1 "$tmp/boat" | cut -d, -f1 | cut -c1-19); to=$(tail -1 "$tmp/boat" | cut -d, -f1 | cut -c1-19)
echo "janela do barco: $from .. $to  ($(wc -l < "$tmp/boat") amostras)"
awk -F, '{n++;c+=$2;a+=$3;pi+=$4;po+=$5;pf+=$6;pv+=$7;ws+=$8;f+=$9;sh+=$10;d+=$11; if(mn==""||$3<mn)mn=$3; if($4>mx)mx=$4}
 END{printf "memoria: commit %.2f GB | livre %.0f MB (min %d) | pag.lidas %.0f/s (max %d) | pag.escritas %.0f/s | pagefile %.1f%% | privado %.2f | ws %.2f | faults %.0f/s | compart. %.2f | dedic. %.2f\n",c/n,a/n,mn,pi/n,mx,po/n,pf/n,pv/n,ws/n,f/n,sh/n,d/n}' "$tmp/boat"
awk -v from="${from:11:8}" -v to="${to:11:8}" '
 { split($1,x,"T"); if (x[2]>=from && x[2]<=to) { n++; s+=$2; ms+=$3; pr+=$4; g+=$5; cb+=$6; v[n]=$2; if(mn==""||$2<mn)mn=$2; if($2>mx)mx=$2 } }
 END { if(!n){print "sem linhas de fps na janela"; exit}
       for(i=1;i<=n;i++)for(j=i+1;j<=n;j++)if(v[j]<v[i]){t=v[i];v[i]=v[j];v[j]=t}
       med=(n%2)?v[(n+1)/2]:(v[n/2]+v[n/2+1])/2
       printf "fps: media %.2f | mediana %.2f | min %.1f | max %.1f | %.0f ms/frame | preparo %.0f | GPU %.0f | copia de volta %.0f  (n=%d)\n",s/n,med,mn,mx,ms/n,pr/n,g/n,cb/n,n }' "$tmp/fps"
grep -c " ERROR " "$tmp/joined" | sed 's/^/linhas ERROR no log: /' || true
grep -E "0x887A|0xc0000005|device removed" "$tmp/joined" | head -2 | cut -c1-160 || true
