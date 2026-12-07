#!/bin/bash
# Uso: rga-shader.sh <hash16> [saida=/d/victory-refs/rga-out]
# Compila um compute traduzido (shader-save-belobug) para gfx1010 no driver real via RGA (D:\victory-refs\rga).
# Gera <hash>.dis (dxc -dumpbin), <hash>.rs.bin (root signature derivada dos bindings) e gfx1010_<hash>_comp.{isa,csv}.
h=$1; out=${2:-/d/victory-refs/rga-out}; mkdir -p "$out"; cd "$out" || exit 1
DXC="/c/Program Files (x86)/Windows Kits/10/bin/10.0.26100.0/x64/dxc.exe"
"$DXC" -dumpbin /d/victory-data/shader-save-belobug/$h.compute.dxil > $h.dis 2>&1
perl "$(dirname "$0")/rga-mkrs.pl" $h.dis $h.rs.hlsl
"$DXC" -T rootsig_1_1 -E RS -rootsig-define RS -Fo $h.rs.bin $h.rs.hlsl
/d/victory-refs/rga/rga.exe -s dx12 -c gfx1010 --cs-blob /d/victory-data/shader-save-belobug/$h.compute.dxil \
  --cs-model cs_6_6 --cs-entry main --rs-bin $h.rs.bin --isa $h.isa -a $h.csv   # sem --offline: usa o driver instalado
