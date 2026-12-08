#requires -version 5
# One-off smoke check for the daemon accept loop: starts an isolated daemon the
# way the GUI does (detached, no console), drives several sequential and
# concurrent sessions over the real named pipe, then shuts it down and asserts a
# clean exit code.
param(
    [string]$DaemonPath = (Join-Path (Split-Path -Parent $PSScriptRoot) 'target\release\project-console-daemon.exe')
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $DaemonPath -PathType Leaf)) {
    throw "Daemon executable not found: $DaemonPath"
}
$root = Join-Path $env:TEMP ('pc-accept-smoke-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root | Out-Null

$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = (Get-Item -LiteralPath $DaemonPath).FullName
$psi.UseShellExecute = $false
$psi.CreateNoWindow = $true
$psi.RedirectStandardOutput = $true
$psi.RedirectStandardError = $true
$psi.EnvironmentVariables['PROJECT_CONSOLE_DATA_DIR'] = $root
$psi.EnvironmentVariables['RUST_LOG'] = 'info'
$proc = [System.Diagnostics.Process]::Start($psi)
Write-Host "daemon started, pid=$($proc.Id), data=$root"

$runtimeFile = Join-Path $root 'runtime\runtime.json'
$deadline = (Get-Date).AddSeconds(30)
while (-not (Test-Path $runtimeFile) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100 }
if (-not (Test-Path $runtimeFile)) { throw 'runtime.json never appeared' }
$runtime = Get-Content -LiteralPath $runtimeFile -Raw | ConvertFrom-Json
$pipeName = $runtime.endpoint -replace '^\\\\\.\\pipe\\', ''
Write-Host "endpoint=$($runtime.endpoint)"

$sessions = @()

function New-Session([string]$name) {
    $client = New-Object System.IO.Pipes.NamedPipeClientStream('.', $pipeName, [System.IO.Pipes.PipeDirection]::InOut)
    $client.Connect(5000)
    $encoding = New-Object System.Text.UTF8Encoding $false
    $writer = New-Object System.IO.StreamWriter($client, $encoding)
    $writer.NewLine = "`n"
    $writer.AutoFlush = $true
    $reader = New-Object System.IO.StreamReader($client, $encoding)
    [pscustomobject]@{ Name = $name; Client = $client; Writer = $writer; Reader = $reader }
}

function Invoke-Rpc($session, [string]$id, [string]$method, $parameters) {
    $payload = @{ jsonrpc = '2.0'; id = $id; method = $method; params = $parameters } |
        ConvertTo-Json -Compress -Depth 6
    $session.Writer.WriteLine($payload)
    $line = $session.Reader.ReadLine()
    if ($null -eq $line) { throw "$method on $($session.Name) returned no frame" }
    $line | ConvertFrom-Json
}

function Connect-Session([string]$name) {
    $session = New-Session $name
    $hello = Invoke-Rpc $session "hello-$name" 'system.hello' @{
        protocolVersion = $runtime.protocolVersion
        clientVersion   = 'accept-smoke'
        token           = $runtime.token
    }
    if ($hello.error) { throw "hello failed on ${name}: $($hello.error | ConvertTo-Json -Compress)" }
    $ping = Invoke-Rpc $session "ping-$name" 'system.ping' @{}
    if (-not $ping.result.serverTime) { throw "ping failed on ${name}" }
    Write-Host "  session ${name}: hello ok, ping $($ping.result.serverTime)"
    $session
}

# Sequential accepts: each one exercises the pre-created pipe instance.
foreach ($index in 1..3) {
    $session = Connect-Session "seq$index"
    $session.Client.Dispose()
}

# Concurrent accepts: four live sessions at once.
foreach ($index in 1..4) { $sessions += Connect-Session "live$index" }
foreach ($session in $sessions) {
    $ping = Invoke-Rpc $session "recheck-$($session.Name)" 'system.ping' @{}
    if (-not $ping.result.serverTime) { throw "recheck ping failed on $($session.Name)" }
}
Write-Host "  4 concurrent sessions still responding"
foreach ($session in $sessions) { $session.Client.Dispose() }

$closer = Connect-Session 'closer'
$shutdown = Invoke-Rpc $closer 'shutdown' 'system.shutdown' @{ force = $false }
if ($shutdown.result.accepted -ne $true) { throw 'shutdown was not accepted' }
$closer.Client.Dispose()

if (-not $proc.WaitForExit(20000)) { throw 'daemon did not exit after shutdown' }
# tracing_subscriber::fmt writes to stdout, so the daemon log arrives there.
$log = ($proc.StandardOutput.ReadToEnd() + $proc.StandardError.ReadToEnd()).Trim()
Write-Host "daemon exit code: $($proc.ExitCode)"
Write-Host '--- daemon log ---'
Write-Host $log
Write-Host '------------------'
Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue

if ($proc.ExitCode -ne 0) { throw "daemon exited with $($proc.ExitCode)" }
Write-Host 'ACCEPT SMOKE PASSED'
