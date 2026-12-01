param([Parameter(Mandatory)][string]$Executable)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Collections.Generic;

public static class ProbeWindows
{
    private delegate bool EnumCallback(IntPtr hwnd, IntPtr param);

    [DllImport("user32.dll")]
    private static extern bool EnumWindows(EnumCallback callback, IntPtr param);

    [DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int limit);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetClassName(IntPtr hwnd, StringBuilder text, int limit);

    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr hwnd);

    [DllImport("user32.dll")]
    public static extern bool ShowWindowAsync(IntPtr hwnd, int command);

    public static IntPtr Find(int processId, string title)
    {
        IntPtr found = IntPtr.Zero;
        EnumWindows((hwnd, unused) => {
            uint pid;
            GetWindowThreadProcessId(hwnd, out pid);
            if (pid != processId) return true;
            StringBuilder buffer = new StringBuilder(512);
            GetWindowText(hwnd, buffer, buffer.Capacity);
            if (!buffer.ToString().EndsWith(title, StringComparison.Ordinal)) return true;
            found = hwnd;
            return false;
        }, IntPtr.Zero);
        return found;
    }

    public static string[] Describe(int processId)
    {
        List<string> found = new List<string>();
        EnumWindows((hwnd, unused) => {
            uint pid;
            GetWindowThreadProcessId(hwnd, out pid);
            if (pid != processId) return true;
            StringBuilder title = new StringBuilder(512);
            StringBuilder kind = new StringBuilder(512);
            GetWindowText(hwnd, title, title.Capacity);
            GetClassName(hwnd, kind, kind.Capacity);
            found.Add(String.Format("{0} visible={1} class={2} title='{3}'", hwnd, IsWindowVisible(hwnd), kind, title));
            return true;
        }, IntPtr.Zero);
        return found.ToArray();
    }
}
'@
$S = [System.Windows.Automation.TreeScope]
$AE = [System.Windows.Automation.AutomationElement]
$types = [System.Windows.Automation.ControlType]
function Wait-For([scriptblock]$Probe, [string]$Expectation) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        $result = & $Probe
        if ($result) { return $result }
        Start-Sleep -Milliseconds 125
    } while ($clock.Elapsed.TotalSeconds -lt 20)
    throw "Timeout waiting for $Expectation"
}

$stdout = Join-Path $env:RUNNER_TEMP 'thermo-demo-stdout.txt'
$stderr = Join-Path $env:RUNNER_TEMP 'thermo-demo-stderr.txt'
$process = Start-Process -FilePath $Executable -ArgumentList '--demo' -PassThru -NoNewWindow -RedirectStandardOutput $stdout -RedirectStandardError $stderr
try {
    $hwnd = Wait-For {
        if ($process.HasExited) { throw "Desktop executable exited with $($process.ExitCode)" }
        $candidate = [ProbeWindows]::Find($process.Id, 'Property Estimation Flowsheet')
        if ($candidate -ne [IntPtr]::Zero) { return $candidate }
    } 'native demonstration HWND titled Property Estimation Flowsheet'
    Write-Host ([ProbeWindows]::Describe($process.Id) -join "`n")
    if (![ProbeWindows]::IsWindowVisible($hwnd)) {
        Write-Host 'The HWND is hidden. Asking Windows to show the demonstration window.'
        [void][ProbeWindows]::ShowWindowAsync($hwnd, 5)
    }
    Start-Sleep -Seconds 3
    python -u ./.github/verify-ui-300-uia.py $hwnd.ToInt64()
    if ($LASTEXITCODE -ne 0) { throw "Native UI Automation probe failed with exit $LASTEXITCODE" }
}
finally {
    if (!$process.HasExited) {
        Write-Host ([ProbeWindows]::Describe($process.Id) -join "`n")
        Stop-Process -Id $process.Id
    }
    if (Test-Path $stdout) { Get-Content $stdout }
    if (Test-Path $stderr) { Get-Content $stderr }
}
