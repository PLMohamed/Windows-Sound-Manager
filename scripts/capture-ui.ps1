param(
    [Parameter(Mandatory = $true)]
    [string] $Exe,
    [Parameter(Mandatory = $true)]
    [string] $Output,
    [ValidateSet('devices', 'applications')]
    [string] $Section = 'devices'
)

$ErrorActionPreference = 'Stop'

$exePath = (Resolve-Path $Exe).Path
$outputPath = [System.IO.Path]::GetFullPath($Output)
$outputDirectory = Split-Path -Parent $outputPath
New-Item -ItemType Directory -Force -Path $outputDirectory | Out-Null

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms

Add-Type @'
using System;
using System.Runtime.InteropServices;

public static class WsmWindow {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);

    [DllImport("user32.dll")]
    public static extern bool SetWindowPos(
        IntPtr hWnd,
        IntPtr hWndInsertAfter,
        int x,
        int y,
        int cx,
        int cy,
        uint flags);
}
'@

# Revisions without preview support ignore the arguments and show the empty
# live state; newer revisions render deterministic preview fixtures.
$process = Start-Process -FilePath $exePath -ArgumentList @('--preview', $Section) -PassThru
try {
    $deadline = (Get-Date).AddSeconds(30)
    do {
        Start-Sleep -Milliseconds 250
        $process.Refresh()
        if ($process.HasExited) {
            throw "The application exited before opening a window (code $($process.ExitCode))."
        }
    } while ($process.MainWindowHandle -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline)

    if ($process.MainWindowHandle -eq [IntPtr]::Zero) {
        throw "The application did not open a window within 30 seconds."
    }

    # Keep the window inside the runner's screen. The app refuses to shrink
    # below its own minimum size, so this is only a best effort.
    [WsmWindow]::ShowWindow($process.MainWindowHandle, 9) | Out-Null
    [WsmWindow]::SetWindowPos(
        $process.MainWindowHandle,
        [IntPtr]::Zero,
        0,
        0,
        1000,
        700,
        0x0040) | Out-Null
    [WsmWindow]::SetForegroundWindow($process.MainWindowHandle) | Out-Null

    # Give GPUI time to lay out and paint the first real frame.
    Start-Sleep -Seconds 3

    $rect = New-Object WsmWindow+RECT
    if (-not [WsmWindow]::GetWindowRect($process.MainWindowHandle, [ref] $rect)) {
        throw "Could not read the application window bounds."
    }

    $width = [Math]::Max(1, $rect.Right - $rect.Left)
    $height = [Math]::Max(1, $rect.Bottom - $rect.Top)
    $bitmap = New-Object System.Drawing.Bitmap $width, $height
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
    } finally {
        $graphics.Dispose()
    }

    $bitmap.Save($outputPath, [System.Drawing.Imaging.ImageFormat]::Png)

    # A locked or headless desktop can produce a uniform (usually black) frame.
    # Refuse to publish that as if it were a real screenshot.
    $first = $bitmap.GetPixel(0, 0)
    $uniform = $true
    $stepX = [Math]::Max(1, [int]($width / 20))
    $stepY = [Math]::Max(1, [int]($height / 20))
    for ($x = 0; $x -lt $width -and $uniform; $x += $stepX) {
        for ($y = 0; $y -lt $height; $y += $stepY) {
            if ($bitmap.GetPixel($x, $y) -ne $first) {
                $uniform = $false
                break
            }
        }
    }
    $bitmap.Dispose()

    if ($uniform) {
        Remove-Item -Force $outputPath
        throw "The captured frame is a single color; the window did not paint on this runner."
    }

    if (-not (Test-Path $outputPath)) {
        throw "The screenshot was not written to $outputPath."
    }

    Write-Host "Captured $outputPath ($width x $height)."
} finally {
    if (-not $process.HasExited) {
        $process.CloseMainWindow() | Out-Null
        if (-not $process.WaitForExit(5000)) {
            $process.Kill()
        }
    }
}
