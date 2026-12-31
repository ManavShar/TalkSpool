# Installs TalkSpool, launches it, and checks that clicking the floating bar works without taking
# focus from the app in use. Expects the installer and the speech model from earlier steps.
$ErrorActionPreference = "Stop"

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class Win {
    public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int x, int y, uint data, UIntPtr extra);
}
"@

function Save-Screen($name) {
    $area = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $image = New-Object System.Drawing.Bitmap $area.Width, $area.Height
    [System.Drawing.Graphics]::FromImage($image).CopyFromScreen(0, 0, 0, 0, $image.Size)
    $image.Save("$PWD/$name.png")
}

function Get-BarRect {
    $rect = New-Object Win+Rect
    [void][Win]::GetWindowRect($script:bar, [ref]$rect)
    $rect
}

$setup = Get-Item target/release/bundle/nsis/*-setup.exe
Start-Process $setup /S -Wait
$data = New-Item -ItemType Directory -Force "$env:LOCALAPPDATA/app.talkspool.desktop"
Copy-Item -Recurse models "$data/models"

$app = Start-Process "$env:LOCALAPPDATA/TalkSpool/talkspool.exe" -PassThru
Start-Sleep 20
$app.Refresh()
if ($app.HasExited) { throw "The app closed with code $($app.ExitCode)" }
if ([Win]::FindWindow([NullString]::Value, "TalkSpool") -eq 0) { throw "The window did not open" }

$bar = [Win]::FindWindow([NullString]::Value, "TalkSpool bar")
if ($bar -eq 0 -or -not [Win]::IsWindowVisible($bar)) { Save-Screen "no-bar"; throw "The floating bar is not showing" }

$notepad = Start-Process notepad -PassThru
Start-Sleep 4
$notepad.Refresh()
[void][Win]::SetForegroundWindow($notepad.MainWindowHandle)
Start-Sleep 1
$before = [Win]::GetForegroundWindow()
$rest = Get-BarRect
$screen = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
"Bar at rest: $($rest.Left),$($rest.Top) to $($rest.Right),$($rest.Bottom); screen: $screen; in use: $before (Notepad: $($notepad.MainWindowHandle))"
Save-Screen "bar-at-rest"
if ($rest.Bottom -gt $screen.Bottom -or $rest.Bottom -lt $screen.Bottom - 40) { throw "The bar is not at the bottom of the screen" }
if ([Math]::Abs(($rest.Left + $rest.Right) / 2 - $screen.Width / 2) -gt 3) { throw "The bar is not centred" }

[void][Win]::SetCursorPos(($rest.Left + $rest.Right) / 2, ($rest.Top + $rest.Bottom) / 2)
Start-Sleep 1
Save-Screen "bar-hover"
[Win]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
[Win]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 1500
$after = [Win]::GetForegroundWindow()
$active = Get-BarRect
"After the click: $($active.Left),$($active.Top) to $($active.Right),$($active.Bottom); in use: $after"
Save-Screen "bar-clicked"
if ($after -ne $before) { throw "Clicking the bar took focus away from Notepad" }
# These machines have no microphone, so the bar grows to say so rather than to record.
if (($active.Right - $active.Left) -le ($rest.Right - $rest.Left)) { throw "Clicking the bar did nothing" }

Stop-Process $app, $notepad
