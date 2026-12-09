param(
    [Parameter(Mandatory)] [string]$Exe,
    [Parameter(Mandatory)] [string]$OutDir,
    [string]$Tag = "",
    [int]$Pages = 6,
    # Page left selected at the end (the user window remembers its last page). -1 = the page it opened on (from the
    # user's settings.toml), so a run doesn't change where App Hub opens next.
    [int]$RestorePage = -1,
    # Debug builds read APPHUB_TEST_LOOK=light|dark|hc, APPHUB_TEST_ACCENT=RRGGBB, APPHUB_TEST_MOTION=off,
    # APPHUB_TEST_DPI=144, APPHUB_FRAME_STATS=<file>.
    [hashtable]$EnvVars = @{},
    # Nav rail geometry in dp (first item centre, item pitch): expanded rail, 6 items at 920 x 600. With
    # APPHUB_TEST_DPI the window draws scaled but GetDpiForWindow still reports the real DPI: scale these by hand
    # (APPHUB_TEST_DPI=144 on a 96-DPI screen: -NavTop 60 -NavStep 78).
    [int]$NavTop = 40,
    [int]$NavStep = 52,
    # Wait after each page click before the capture (900 shows Performance's usage; ~2500 also its CPU temperature,
    # which comes from the elevated helper).
    [int]$WaitMs = 900
)
# Captures every nav page of the user window with PrintWindow (PW_RENDERFULLCONTENT), never CopyFromScreen (that would
# capture whatever window is in front). Clicks are posted messages, so the real mouse is not moved.
# Example (from PowerShell; -File can't pass a hashtable): & .\tools\ui-shots.ps1 -Exe target\debug\AppHub.exe
#   -OutDir $env:TEMP\shots -EnvVars @{APPHUB_TEST_LOOK='light'}
$ErrorActionPreference = 'Stop'
if ($RestorePage -lt 0) {
    # Same order as NAV in app/src/main_ui.rs.
    $nav = @('Claude Code', 'Performance', 'Maintenance', 'Updates', 'Apps', 'Settings')
    $settings = Join-Path $env:LOCALAPPDATA 'AppHub\settings.toml'
    $last = if (Test-Path $settings) { Select-String -Path $settings -Pattern '^last_page = "(.*)"' | Select-Object -First 1 } else { $null }
    $RestorePage = if ($last) { [Math]::Max(0, [array]::IndexOf($nav, $last.Matches[0].Groups[1].Value)) } else { 0 }
}
Add-Type -AssemblyName System.Drawing
Add-Type -Namespace Shot -Name W -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
[StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
'@
New-Item -ItemType Directory -Force $OutDir | Out-Null
foreach ($k in $EnvVars.Keys) { Set-Item "env:$k" $EnvVars[$k] }
$p = Start-Process $Exe -PassThru
try {
    $h = [IntPtr]::Zero
    for ($i = 0; $i -lt 50 -and $h -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 100; $p.Refresh(); $h = $p.MainWindowHandle }
    if ($h -eq [IntPtr]::Zero) { throw "window not found (another instance running?)" }
    Start-Sleep -Milliseconds 700
    $dpi = [Shot.W]::GetDpiForWindow($h); if ($dpi -eq 0) { $dpi = 96 }
    function Save-Shot([string]$name) {
        $r = New-Object Shot.W+RECT; [void][Shot.W]::GetWindowRect($h, [ref]$r)
        $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
        $g = [System.Drawing.Graphics]::FromImage($bmp); $hdc = $g.GetHdc()
        [void][Shot.W]::PrintWindow($h, $hdc, 2); $g.ReleaseHdc($hdc); $g.Dispose()
        $bmp.Save((Join-Path $OutDir "$name.png"), [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
    }
    function Click-Nav([int]$i) {
        $x = [int](60 * $dpi / 96)
        $y = [int](($NavTop + $i * $NavStep) * $dpi / 96)
        $l = [IntPtr](($y -shl 16) -bor $x)
        [void][Shot.W]::PostMessageW($h, 0x0200, [IntPtr]0, $l)
        [void][Shot.W]::PostMessageW($h, 0x0201, [IntPtr]1, $l)
        [void][Shot.W]::PostMessageW($h, 0x0202, [IntPtr]0, $l)
    }
    for ($i = 0; $i -lt $Pages; $i++) {
        Click-Nav $i; Start-Sleep -Milliseconds $WaitMs
        Save-Shot ("p{0}{1}" -f $i, $Tag)
    }
    Click-Nav $RestorePage; Start-Sleep -Milliseconds 400
}
finally {
    if (-not $p.HasExited) { [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(3000)) { $p.Kill() } }
    foreach ($k in $EnvVars.Keys) { Remove-Item "env:$k" -ErrorAction SilentlyContinue }
}
