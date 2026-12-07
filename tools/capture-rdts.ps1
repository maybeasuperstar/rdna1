# Inicia captura AMD RMV (memoria/VRAM) ou RGP (perfil de GPU) junto com o bloco oficial release do victory.exe.
# Uso:
#   .\capture-rdts.ps1                 # captura RMV -> D:\victory-data\capture-boat-v8.rmv
#   .\capture-rdts.ps1 -Mode rgp       # captura RGP -> D:\victory-data\capture-boat-v8.rgp
# Requer: executar no PowerShell interativo do usuario (regras de firewall nos exes em D:\victory-refs\rdts\... antes de rodar).
param(
    [ValidateSet("rmv", "rgp")]
    [string]$Mode = "rmv",
    [string]$Out = "",
    [string]$Log = ""
)

$rdts = "D:\victory-refs\rdts\RadeonDeveloperToolSuite-2026-10-02-1872"
$cli = Join-Path $rdts "RadeonDeveloperPanelCLI.exe"
$vicExe = "D:\victory-belobug\target\release\victory.exe"
$gameExe = "<game dir>\the retail executable"

if (-not (Test-Path $cli)) {
    throw "RadeonDeveloperPanelCLI.exe nao encontrado em $cli"
}
if (-not (Test-Path $vicExe)) {
    throw "victory.exe nao encontrado em $vicExe"
}
if (Get-Process -Name "victory" -ErrorAction SilentlyContinue) {
    throw "Feche o victory.exe antes: o RDP precisa iniciar ANTES do processo alvo."
}

if ([string]::IsNullOrWhiteSpace($Out)) {
    $ext = if ($Mode -eq "rmv") { "rmv" } else { "rgp" }
    $Out = "D:\victory-data\capture-boat-v8.$ext"
}
if ([string]::IsNullOrWhiteSpace($Log)) {
    $Log = "D:\victory-data\run-belobug-$Mode-release.log"
}

$cliMode = if ($Mode -eq "rmv") { "memory" } else { "profiling" }
$hint = if ($Mode -eq "rmv") {
    "No barco (quando sumir compiling do titulo), digite aqui:  s boat [Enter]  ->  c [Enter]  ->  q [Enter]"
} else {
    "No barco (quando sumir compiling do titulo), digite aqui:  c [Enter]  ->  q [Enter]"
}

$sideCmd = @"
Write-Host '=== AMD RadeonDeveloperPanelCLI ($cliMode) ===' -ForegroundColor Cyan
Write-Host 'Alvo: victory.exe | Saida: $Out'
Write-Host '$hint' -ForegroundColor Yellow
Write-Host ''
& '$cli' --verbose -m $cliMode -p victory.exe -o '$Out'
Write-Host ''
Write-Host 'Capture CLI finalizado. Pressione Enter para fechar esta janela.'
Read-Host | Out-Null
"@

$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($sideCmd))
Start-Process powershell.exe -ArgumentList @("-NoProfile", "-ExecutionPolicy", "Bypass", "-EncodedCommand", $encoded) | Out-Null

Write-Host "Aguardando RadeonDeveloperPanelCLI ($cliMode) inicializar (3 s)..."
Start-Sleep -Seconds 3

Set-Location D:\victory-belobug
if (-not $env:VICTORY_DATA_DIR) {
    $env:VICTORY_DATA_DIR = "D:\victory-data\data"
}
$env:VICTORY_CACHE_DIR = "D:\victory-data\cache-belobug"
$env:VICTORY_PLANES = "1"
$env:VICTORY_DISPLAY_MODE = "1280x720"
$env:VICTORY_AMBIENT = "1"
$env:VICTORY_TEXTURE_POOL = "0"
$env:VICTORY_TEXTURE_BLOCKS = "1"
$env:VICTORY_STAGING_POOL = "1"
$env:VICTORY_MESH_FREE_MB = "64"
$env:VICTORY_PIPELINE_WAIT_MS = "1500"
$env:VICTORY_PIPELINE_WORKERS = "3"
$env:VICTORY_RELAY = "2"
$env:VICTORY_LATE_WAIT_LISTS = "48"
$env:VICTORY_CARD_STEPS = "1"
$env:VICTORY_WIDE_SPIN = "100"
$env:VICTORY_CARD_BUFFERS_MB = "640"
$env:VICTORY_CARD_BUFFERS_MIN_MB = "1"
$env:VICTORY_WC_NO_BACK = "1"
$env:VICTORY_WC_NO_BACK_MIN_KB = "1024"
$env:VICTORY_WC_NO_BACK_HOST = "1"
$env:VICTORY_PORT_CONSTANTS = "1"
$env:VICTORY_INDIRECT_BATCH = "2"
$env:VICTORY_PORT_CBV = "1"
Remove-Item env:VICTORY_AB -ErrorAction SilentlyContinue

& $vicExe run $gameExe --execute --console series-s *>&1 | Tee-Object $Log
