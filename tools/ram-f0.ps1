# F0 (DESIGN-JANELAS-RAM.md): dose-resposta de RAM em UM run. Segura e solta lastro de RAM sob comando do proprio
# script, em fases de tempo fixo, e grava o horario UTC de cada troca (casa com o log do victory, que e UTC).
# Tambem inicia o mem-sampler.ps1 (Memory\Pages Input/sec = hard faults de verdade; PageFaultCount mistura soft).
#
# Uso (numa SEGUNDA janela do PowerShell, ao lado do jogo; o jogo comeca na CIDADE e o usuario dirige o tempo todo):
#   .\ram-f0.ps1                      # espera Enter, depois: 3 min sem lastro, 1 GB, 2 GB, solto (3 min cada)
#   .\ram-f0.ps1 -Seconds 180 -Steps 0,1024,2048,0 -Tag f0
# Enter = "entrei no mundo" (cidade, dirigindo). Ctrl+C a qualquer momento solta o lastro e para o sampler.
# Saidas: D:\victory-data\<Tag>-phases.csv (utc,event,ballast_mb,script_ws_mb) e D:\victory-data\mem-<Tag>.csv (sampler).
# Funciona no Windows PowerShell 5.1 e no PowerShell 7 (sem codigo unsafe).
param(
    [int]$Seconds = 180,
    [int[]]$Steps = @(0, 1024, 2048, 0),
    [string]$Tag = "f0",
    [string]$Dir = "D:\victory-data",
    [switch]$NoWait,   # testes: nao espera o Enter
    [switch]$NoLock    # nao tenta VirtualLock (so toca as paginas de novo a cada 2 s)
)
$ErrorActionPreference = "Stop"
Add-Type -TypeDefinition @"
using System; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class F0Ballast {
  [DllImport("kernel32.dll")] static extern IntPtr VirtualAlloc(IntPtr a, UIntPtr s, uint t, uint p);
  [DllImport("kernel32.dll")] static extern bool VirtualFree(IntPtr a, UIntPtr s, uint t);
  [DllImport("kernel32.dll")] static extern bool VirtualLock(IntPtr a, UIntPtr s);
  [DllImport("kernel32.dll")] static extern bool SetProcessWorkingSetSize(IntPtr h, IntPtr min, IntPtr max);
  const long Chunk = 256L << 20;
  static List<IntPtr> chunks = new List<IntPtr>();
  public static long Mb { get { return chunks.Count * (Chunk >> 20); } }
  public static string Set(long mb, bool lockPages) {
    long want = (mb + 255) / 256;
    string note = "";
    while (chunks.Count > want) {
      IntPtr p = chunks[chunks.Count - 1]; chunks.RemoveAt(chunks.Count - 1);
      VirtualFree(p, UIntPtr.Zero, 0x8000);
    }
    while (chunks.Count < want) {
      IntPtr p = VirtualAlloc(IntPtr.Zero, (UIntPtr)(ulong)Chunk, 0x3000, 0x04);
      if (p == IntPtr.Zero) throw new Exception("VirtualAlloc failed at " + (chunks.Count * 256) + " MB");
      for (long i = 0; i < Chunk; i += 4096) Marshal.WriteByte(p, (int)i, 1);
      chunks.Add(p);
      if (lockPages) {
        long total = chunks.Count * Chunk;
        IntPtr h = System.Diagnostics.Process.GetCurrentProcess().Handle;
        SetProcessWorkingSetSize(h, (IntPtr)(total + (128L << 20)), (IntPtr)(total + (256L << 20)));
        if (!VirtualLock(p, (UIntPtr)(ulong)Chunk)) note = "VirtualLock failed (only touched)";
      }
    }
    return note;
  }
  public static void Touch() {
    foreach (IntPtr p in chunks) for (long i = 0; i < Chunk; i += 4096) Marshal.WriteByte(p, (int)i, 1);
  }
}
"@
New-Item -ItemType Directory -Force $Dir | Out-Null
$phases = Join-Path $Dir "$Tag-phases.csv"
$memcsv = Join-Path $Dir "mem-$Tag.csv"
$inv = [Globalization.CultureInfo]::InvariantCulture
function Mark([string]$event) {
    $ws = [math]::Round([System.Diagnostics.Process]::GetCurrentProcess().WorkingSet64 / 1MB)
    $line = [string]::Format($inv, '{0:o},{1},{2},{3}', (Get-Date).ToUniversalTime(), $event, [F0Ballast]::Mb, $ws)
    Add-Content $phases $line -Encoding utf8
    Write-Host $line
}
"utc,event,ballast_mb,script_ws_mb" | Set-Content $phases -Encoding utf8
$sampler = Start-Process -PassThru -WindowStyle Minimized powershell -ArgumentList @(
    "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", (Join-Path $PSScriptRoot "mem-sampler.ps1"), "-Out", $memcsv, "-Seconds", "2")
Mark "sampler_started"
try {
    if (-not $NoWait) {
        Write-Host ""
        Write-Host "Entre no mundo (cidade, dirigindo) e aperte ENTER aqui: a fase 1 ($($Steps[0]) MB) comeca agora." -ForegroundColor Yellow
        [void](Read-Host)
    }
    $n = 0
    foreach ($mb in $Steps) {
        $n++
        $note = [F0Ballast]::Set($mb, -not $NoLock)
        Mark "phase$n`_ready_${mb}MB $note".Trim()
        $until = (Get-Date).AddSeconds($Seconds)
        while ((Get-Date) -lt $until) {
            [F0Ballast]::Touch()
            $left = [int]($until - (Get-Date)).TotalSeconds
            Write-Host -NoNewline "`rfase $n/$($Steps.Count): lastro $mb MB, faltam $left s   "
            Start-Sleep -Seconds 2
        }
        Write-Host ""
        Mark "phase$n`_end"
    }
    Mark "end"
}
finally {
    [void][F0Ballast]::Set(0, $false)
    Mark "released_and_stopped"
    if ($sampler -and -not $sampler.HasExited) { Stop-Process -Id $sampler.Id -Force }
}
