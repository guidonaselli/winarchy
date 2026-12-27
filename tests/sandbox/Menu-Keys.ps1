# Dot-sourced in the sandbox by the menu probes, which set $log first.
$script:failed = 0
function Write-Line($Text) { Add-Content $log $Text }
function Assert-That($What, $Ok, $Got = '') {
    if (-not $Ok) { $script:failed++ }
    Write-Line "$(if ($Ok) { 'ok  ' } else { 'FAIL' }) $What $(if (-not $Ok) { "-> $Got" })"
}
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing @'
using System; using System.Diagnostics; using System.Runtime.InteropServices; using System.Text; using System.Threading;
public static class K {
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint type);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindow(string c, string t);
    public static IntPtr Find(string c, string t) { return FindWindow(c == "" ? null : c, t == "" ? null : t); }   // PowerShell pasa $null como ""
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern int GetGuiResources(IntPtr p, int kind);
    [DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr p);
    [DllImport("ntdll.dll")] public static extern int NtResumeProcess(IntPtr p);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    static void Send(byte vk, bool up) {
        uint ext = vk == 0x5B || (vk >= 0x21 && vk <= 0x28) ? 1u : 0u;
        keybd_event(vk, (byte)MapVirtualKey(vk, 0), ext | (up ? 2u : 0u), UIntPtr.Zero);
    }
    public static int Gap = 0;   // milisegundos entre una tecla y la siguiente
    public static void Press(params byte[] keys) {
        foreach (var k in keys) { Send(k, false); Thread.Sleep(Gap); }
        Thread.Sleep(Gap * 4);   // un dedo no suelta en 0 ms: esa tecla le anula a la shell el permiso de tomar el foco
        for (int i = keys.Length - 1; i >= 0; i--) Send(keys[i], true);
    }
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
    public static void Click(double x, double y, bool right) {
        SetCursorPos((int)x, (int)y); Thread.Sleep(250);
        mouse_event(right ? 8u : 2u, 0, 0, 0, UIntPtr.Zero); Thread.Sleep(60); mouse_event(right ? 16u : 4u, 0, 0, 0, UIntPtr.Zero);
    }
    public static string Class(IntPtr h) { var s = new StringBuilder(200); GetClassName(h, s, 200); return s.ToString(); }
    public static string Title(IntPtr h) { var s = new StringBuilder(200); GetWindowText(h, s, 200); return s.ToString(); }
    public static string Front() { return Class(GetForegroundWindow()); }
    // milisegundos hasta que la ventana de esa clase está (o deja de estar) al frente; -1 si no pasa
    public static double Wait(string cls, bool front, int ms) {
        var w = Stopwatch.StartNew();
        while (w.ElapsedMilliseconds < ms) { if ((Front() == cls) == front) return w.Elapsed.TotalMilliseconds; Thread.Sleep(1); }
        return -1;
    }
}
'@
[void][K]::SetProcessDPIAware()
$win, $alt, $space, $esc, $enter, $down, $left = 0x5B, 0x12, 0x20, 0x1B, 0x0D, 0x28, 0x25
$menu = 'WinarchyShellMenu'
function Send-Key([byte[]]$Keys) { [K]::Press($Keys); Start-Sleep -Milliseconds 60 }
function Send-Text($Text) { [Windows.Forms.SendKeys]::SendWait($Text); Start-Sleep -Milliseconds 250 }
function Open-Menu([byte[]]$Keys) { [K]::Press($Keys); $ms = [K]::Wait($menu, $true, 2000); Start-Sleep -Milliseconds 250; $ms }
function Save-Screen($Name) {
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object Drawing.Bitmap $b.Width, $b.Height
    $g = [Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen(0, 0, 0, 0, $b.Size); $g.Dispose()
    $bmp.Save("C:\sandbox\$Name.png"); $bmp.Dispose()
}
function Click-Name($Class, $Pattern, [switch]$Right) {
    $element = [Windows.Automation.AutomationElement]::FromHandle([K]::Find($Class, $null))
    $all = @($element.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition))
    $hit = $all | Where-Object { $_.Current.Name -match $Pattern } | Select-Object -First 1
    if (-not $hit) { throw "no '$Pattern' in ${Class}: $(($all | ForEach-Object { $_.Current.Name }) -join ' | ')" }
    $r = $hit.Current.BoundingRectangle
    [K]::Click($r.X + $r.Width / 2, $r.Y + $r.Height / 2, $Right)
}
function Get-Names {
    $element = [Windows.Automation.AutomationElement]::FromHandle([K]::Find($menu, $null))
    @($element.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | ForEach-Object { "$($_.Current.ControlType.ProgrammaticName -replace '^ControlType\.'):$($_.Current.Name)" })
}
