# Amostra a memoria do sistema e do victory.exe a cada 2 s em CSV (independe do idioma do Windows).
# Uso: .\mem-sampler.ps1 [-Out D:\victory-data\mem-run.csv] [-Seconds 2]   (Ctrl+C para parar)
# Numeros SEMPRE com ponto decimal (cultura invariante): com {0:N2} no pt-BR saia "7,41" e quebrava o CSV (2026-11-30).
# Colunas ausentes (victory.exe ainda nao abriu) saem 0, nao vazias.
param([string]$Out = "D:\victory-data\mem-run.csv", [int]$Seconds = 2)
$inv = [Globalization.CultureInfo]::InvariantCulture
$gb = 1GB
"utc,committed_gb,avail_mb,pages_in_s,pages_out_s,pagefile_pct,vic_private_gb,vic_ws_gb,vic_faults_s,gpu_shared_gb,gpu_dedicated_gb" | Set-Content $Out -Encoding utf8
while ($true) {
    $m = Get-CimInstance Win32_PerfFormattedData_PerfOS_Memory
    $pf = Get-CimInstance Win32_PerfFormattedData_PerfOS_PagingFile | Where-Object { $_.Name -ne '_Total' } | Select-Object -First 1
    $p = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $_.Name -like 'victory*' } | Sort-Object WorkingSetPrivate -Descending | Select-Object -First 1
    $g = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUAdapterMemory -ErrorAction SilentlyContinue | Where-Object { $_.SharedUsage -gt 0 -or $_.DedicatedUsage -gt 0 } | Sort-Object DedicatedUsage -Descending | Select-Object -First 1
    $line = [string]::Format($inv, '{0:o},{1:F2},{2},{3},{4},{5},{6:F2},{7:F2},{8},{9:F2},{10:F2}',
        (Get-Date).ToUniversalTime(),
        ([double]$m.CommittedBytes / $gb), [int64]$m.AvailableMBytes, [int64]$m.PagesInputPersec, [int64]$m.PagesOutputPersec, [int64]$pf.PercentUsage,
        ([double]$p.PrivateBytes / $gb), ([double]$p.WorkingSet / $gb), [int64]$p.PageFaultsPersec, ([double]$g.SharedUsage / $gb), ([double]$g.DedicatedUsage / $gb))
    $line | Add-Content $Out -Encoding utf8
    Start-Sleep -Seconds $Seconds
}
