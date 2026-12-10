param(
    [Parameter(Mandatory = $true)][string]$Setup
)

$ErrorActionPreference = 'Stop'
$Setup = (Resolve-Path -LiteralPath $Setup).Path
$report = Join-Path (Split-Path -Parent $Setup) 'smoke'
$install = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) "Block Flow Smoke $PID"
$exe = Join-Path $install 'block-balance-desktop.exe'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Block Flow and Sankey'
$shortcut = Join-Path $menu 'Block Flow and Sankey.lnk'
$association = 'HKCU:\Software\Classes\PropertyEstimation.BlockFlow\shell\open\command'
$firewallRule = "BlockFlowSmoke-$PID"
$previousPath = $env:Path
$previousConsoleEncoding = [Console]::OutputEncoding
$passed = $false

function Invoke-Checked([string]$File, [string[]]$Arguments) {
    $process = Start-Process -FilePath $File -ArgumentList $Arguments -WindowStyle Hidden -PassThru
    if (-not $process.WaitForExit(120000)) {
        $process.Kill()
        throw "$File timed out"
    }
    if ($process.ExitCode -ne 0) { throw "$File exited with $($process.ExitCode)" }
}

New-Item -ItemType Directory -Force $report | Out-Null
try {
    Invoke-Checked $Setup @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART',
        "/DIR=`"$install`"", "/LOG=`"$report\install.log`"")
    if (-not (Test-Path -LiteralPath $shortcut)) { throw 'Start menu shortcut is missing' }
    if (-not (Test-Path -LiteralPath "$install\quick-start.md")) { throw 'Quick start is missing' }
    foreach ($file in 'Inter-Regular.ttf', 'Inter-SemiBold.ttf', 'Inter-OFL.txt',
        'JetBrainsMono-Regular.ttf', 'JetBrainsMono-SemiBold.ttf', 'JetBrainsMono-Italic.ttf', 'JetBrainsMono-OFL.txt') {
        if (-not (Test-Path -LiteralPath "$install\notices\$file")) { throw "Missing $file" }
    }
    $shell = New-Object -ComObject WScript.Shell
    $target = $shell.CreateShortcut($shortcut).TargetPath
    if ($target -ne $exe) {
        throw "Start menu shortcut points to '$target', expected '$exe'"
    }
    if ((Get-Item -LiteralPath $association).GetValue('') -ne "`"$exe`" `"%1`"") {
        throw 'The .blockflow association does not launch the standalone app'
    }

    $python = (Get-Command python.exe).Source
    $env:Path = "$env:SystemRoot\System32;$env:SystemRoot;$(Split-Path -Parent $python)"
    if (Get-Command cargo, thermo-desktop -ErrorAction SilentlyContinue) {
        throw 'Cargo or the simulator is on the smoke test PATH'
    }
    New-NetFirewallRule -Name $firewallRule -DisplayName $firewallRule -Direction Outbound -Action Block -Program $exe -Profile Any | Out-Null

    Invoke-Checked $exe @('--self-test', "`"$report`"")
    Invoke-Checked $exe @('--performance-check', "`"$report\performance.txt`"")
    Get-Content -LiteralPath "$report\performance.txt" -Encoding utf8
    # Match Python's stdout and stderr encoding when PowerShell captures the UI log.
    [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
    & $python -X utf8 (Join-Path $PSScriptRoot '..\smoke-ui.py') $exe $report
    if ($LASTEXITCODE -ne 0) { throw 'The installed app failed the desktop smoke test' }
    $passed = $true
} finally {
    $env:Path = $previousPath
    [Console]::OutputEncoding = $previousConsoleEncoding
    Remove-NetFirewallRule -Name $firewallRule -ErrorAction SilentlyContinue
    try {
        $uninstaller = Get-ChildItem -LiteralPath $install -Filter 'unins*.exe' -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if (-not $uninstaller) { throw 'Uninstaller is missing' }
        Invoke-Checked $uninstaller.FullName @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
        for ($i = 0; $i -lt 60 -and (Test-Path -LiteralPath $exe); $i++) {
            Start-Sleep -Milliseconds 500
        }
        foreach ($path in $exe, $association, $shortcut) {
            if (Test-Path -LiteralPath $path) { throw "Uninstall left $path behind" }
        }
    } catch {
        if ($passed) { throw }
        Write-Warning $_
    }
}
'Installer, offline desktop workflow, performance and uninstall passed.'
