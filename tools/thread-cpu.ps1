# CPU por thread do victory.exe, por nome (SetThreadDescription do Rust), a cada N s em CSV.
# Uso: .\thread-cpu.ps1 -Out D:\victory-data\thr-<nome>.csv [-Seconds 5]   (Ctrl+C para parar)
# Colunas: utc,name,tid,cpu_ms_total (kernel+user acumulado da thread). O delta entre duas linhas / janela = CPU da thread.
# So le o proprio processo do usuario (OpenThread QUERY_LIMITED); nao escreve nada no jogo.
param([string]$Out = "D:\victory-data\thr-run.csv", [int]$Seconds = 5)
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class Thr {
  [DllImport("kernel32.dll")] public static extern IntPtr OpenThread(uint access, bool inherit, uint tid);
  [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll")] public static extern bool GetThreadTimes(IntPtr h, out long c, out long e, out long k, out long u);
  [DllImport("kernel32.dll")] public static extern int GetThreadDescription(IntPtr h, out IntPtr name);
  [DllImport("kernel32.dll")] public static extern IntPtr LocalFree(IntPtr p);
  public static string Name(IntPtr h) { IntPtr p; if (GetThreadDescription(h, out p) < 0 || p == IntPtr.Zero) return ""; string s = Marshal.PtrToStringUni(p); LocalFree(p); return s; }
}
'@
"utc,name,tid,cpu_ms_total" | Set-Content $Out -Encoding utf8
while ($true) {
    $p = Get-Process -Name victory -ErrorAction SilentlyContinue | Sort-Object WorkingSet64 -Descending | Select-Object -First 1
    if ($p) {
        $now = (Get-Date).ToUniversalTime().ToString('o')
        foreach ($t in $p.Threads) {
            $h = [Thr]::OpenThread(0x0800 -bor 0x0040, $false, [uint32]$t.Id)   # QUERY_LIMITED_INFORMATION | QUERY_INFORMATION is not needed for times
            if ($h -eq [IntPtr]::Zero) { continue }
            $c = 0L; $e = 0L; $k = 0L; $u = 0L
            if ([Thr]::GetThreadTimes($h, [ref]$c, [ref]$e, [ref]$k, [ref]$u)) {
                $name = [Thr]::Name($h)
                if ($name -match 'victory-wide|victory-submit|victory-pipeline|victory-') {
                    "$now,$name,$($t.Id),$([math]::Round(($k + $u) / 10000.0, 1).ToString([Globalization.CultureInfo]::InvariantCulture))" | Add-Content $Out -Encoding utf8
                }
            }
            [void][Thr]::CloseHandle($h)
        }
    }
    Start-Sleep -Seconds $Seconds
}
