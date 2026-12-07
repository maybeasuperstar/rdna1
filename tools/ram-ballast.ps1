# Lastro de RAM para medir dose-resposta (DESIGN-JANELAS-RAM.md, F0). Aloca -Mb megabytes, TOCA todas as paginas
# (senao o Windows nao as torna residentes) e fica segurando ate Ctrl+C. Com -Lock tenta VirtualLock (residencia forcada;
# pode falhar se o working set maximo do processo for pequeno).
# Uso:  .\ram-ballast.ps1 -Mb 512      (inicie ANTES de entrar no mundo; pare com Ctrl+C ao fim do run)
param([Parameter(Mandatory)][int]$Mb, [switch]$Lock)
Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices;
public static class Ballast {
  [DllImport("kernel32.dll")] public static extern IntPtr VirtualAlloc(IntPtr a, UIntPtr s, uint t, uint p);
  [DllImport("kernel32.dll")] public static extern bool VirtualLock(IntPtr a, UIntPtr s);
  [DllImport("kernel32.dll")] public static extern bool SetProcessWorkingSetSize(IntPtr h, IntPtr min, IntPtr max);
  public static unsafe void Touch(IntPtr p, long bytes) { byte* b = (byte*)p; for (long i = 0; i < bytes; i += 4096) b[i] = 1; }
}
"@ -CompilerParameters (New-Object System.CodeDom.Compiler.CompilerParameters -Property @{ CompilerOptions = '/unsafe' })
$bytes = [int64]$Mb * 1MB
$p = [Ballast]::VirtualAlloc([IntPtr]::Zero, [UIntPtr]::new([uint64]$bytes), 0x3000, 0x04)   # COMMIT|RESERVE, READWRITE
if ($p -eq [IntPtr]::Zero) { throw "VirtualAlloc falhou para $Mb MB" }
if ($Lock) {
    $proc = [System.Diagnostics.Process]::GetCurrentProcess().Handle
    [void][Ballast]::SetProcessWorkingSetSize($proc, [IntPtr]($bytes + 64MB), [IntPtr]($bytes + 128MB))
    if (-not [Ballast]::VirtualLock($p, [UIntPtr]::new([uint64]$bytes))) { Write-Warning "VirtualLock falhou; so tocando as paginas." }
}
[Ballast]::Touch($p, $bytes)
Write-Host "Lastro de $Mb MB residente (PID $PID). Ctrl+C para soltar."
while ($true) { Start-Sleep -Seconds 5 }
