param([int]$Seconds = 3, [int]$IntervalMs = 100, [double]$MaxBlankMs = 500)

# 任务栏浮层可见性回归：用真实点击/按键触发 z 序变化，检查浮层在这之后是否仍然有内容。
# 只做界面操作，不改设置、不联网、不重启 Explorer、不结束正在运行的程序。
# 退出码：0 = 通过；1 = 发现超时空白或浮层不可用。
$ErrorActionPreference = 'Stop'

Add-Type @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public static class OverlayCheck {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string name);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr p);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, EnumProc cb, IntPtr p);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr h);
    [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr h, IntPtr dc);
    [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleDC(IntPtr dc);
    [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleBitmap(IntPtr dc, int w, int h);
    [DllImport("gdi32.dll")] public static extern IntPtr SelectObject(IntPtr dc, IntPtr obj);
    [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr obj);
    [DllImport("gdi32.dll")] public static extern bool DeleteDC(IntPtr dc);
    [DllImport("gdi32.dll")] public static extern bool BitBlt(IntPtr dst, int x, int y, int w, int h, IntPtr src, int sx, int sy, uint rop);
    [DllImport("gdi32.dll")] public static extern int GetDIBits(IntPtr dc, IntPtr bmp, uint start, uint lines, byte[] bits, ref BITMAPINFO bi, uint usage);

    public delegate bool EnumProc(IntPtr h, IntPtr p);

    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int left, top, right, bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct BITMAPINFOHEADER {
        public uint biSize; public int biWidth; public int biHeight; public ushort biPlanes; public ushort biBitCount;
        public uint biCompression; public uint biSizeImage; public int biXPelsPerMeter; public int biYPelsPerMeter;
        public uint biClrUsed; public uint biClrImportant;
    }
    [StructLayout(LayoutKind.Sequential)] public struct BITMAPINFO { public BITMAPINFOHEADER bmiHeader; public uint bmiColors; }

    public static string Cls(IntPtr h) {
        if (h == IntPtr.Zero) return "";
        var sb = new StringBuilder(256);
        GetClassNameW(h, sb, 256);
        return sb.ToString();
    }

    /// 屏幕矩形内的不同颜色数；<=2 视为空白（分层表面丢失后只剩任务栏底色）。
    public static int Colors(IntPtr hwnd) {
        RECT r;
        if (!GetWindowRect(hwnd, out r)) return -1;
        int w = r.right - r.left, h = r.bottom - r.top;
        if (w <= 0 || h <= 0) return -1;
        IntPtr screen = GetDC(IntPtr.Zero);
        IntPtr mem = CreateCompatibleDC(screen);
        IntPtr bmp = CreateCompatibleBitmap(screen, w, h);
        IntPtr old = SelectObject(mem, bmp);
        var seen = new HashSet<uint>();
        if (BitBlt(mem, 0, 0, w, h, screen, r.left, r.top, 0x00CC0020)) {
            var bi = new BITMAPINFO();
            bi.bmiHeader.biSize = (uint)Marshal.SizeOf(typeof(BITMAPINFOHEADER));
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            var buf = new byte[w * h * 4];
            if (GetDIBits(mem, bmp, 0, (uint)h, buf, ref bi, 0) != 0) {
                for (int i = 0; i < w * h; i++)
                    seen.Add((uint)(buf[i * 4] | (buf[i * 4 + 1] << 8) | (buf[i * 4 + 2] << 16)));
            }
        }
        SelectObject(mem, old);
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(IntPtr.Zero, screen);
        return seen.Count;
    }

    /// 任务栏全部后代窗口。Win11 的任务栏是分层嵌套的 XAML 结构，`GetWindow` 逐层遍历在不同
    /// 版本上会落空，`EnumChildWindows` 直接给出整棵子树，更稳。
    public static List<IntPtr> Descendants() {
        var found = new List<IntPtr>();
        IntPtr tray = FindWindowW("Shell_TrayWnd", null);
        if (tray == IntPtr.Zero) return found;
        EnumChildWindows(tray, (h, p) => { found.Add(h); return true; }, IntPtr.Zero);
        return found;
    }

    /// 任务栏空白带：按钮区右缘到托盘左缘之间。
    public static bool Band(out int left, out int right, out int y) {
        left = 0; right = 0; y = 0;
        IntPtr tray = FindWindowW("Shell_TrayWnd", null);
        if (tray == IntPtr.Zero) return false;
        RECT bar;
        if (!GetWindowRect(tray, out bar)) return false;
        y = (bar.top + bar.bottom) / 2;
        left = bar.left;
        right = bar.right;
        foreach (var h in Descendants()) {
            RECT r;
            if (!IsWindowVisible(h) || !GetWindowRect(h, out r) || r.right <= r.left) continue;
            string cls = Cls(h);
            if (cls == "ReBarWindow32" || cls == "Start" || cls == "TrayDummySearchControl" || cls == "MSTaskSwWClass") {
                left = Math.Max(left, r.right);
            }
            if (cls == "TrayNotifyWnd") right = Math.Min(right, r.left);
        }
        return right - left > 120;
    }

    /// 任务按钮区（`MSTaskSwWClass`）：Win11 的任务按钮由它承载，点到它才等于点应用图标。
    public static bool Buttons(out int left, out int right, out int y) {
        left = 0; right = 0; y = 0;
        foreach (var h in Descendants()) {
            if (Cls(h) != "MSTaskSwWClass") continue;
            RECT r;
            if (!GetWindowRect(h, out r)) continue;
            left = r.left; right = r.right; y = (r.top + r.bottom) / 2;
            return right - left > 60;
        }
        return false;
    }

    public static void Click(int x, int y) {
        SetCursorPos(x, y);
        System.Threading.Thread.Sleep(60);
        mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(40);
        mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
    }

    public static void Key(byte vk) {
        keybd_event(vk, 0, 0, UIntPtr.Zero);
        keybd_event(vk, 0, 2, UIntPtr.Zero);
    }


}
'@

$overlayClass = 'CodexTaskbar.QuotaOverlay'

function Get-Overlay {
    return [OverlayCheck]::FindWindowW($overlayClass, [NullString]::Value)
}

$overlay = Get-Overlay
if ($overlay -eq [IntPtr]::Zero) { throw '浮层窗口不存在：确认程序正在运行且「任务栏显示」未关闭' }
if (-not [OverlayCheck]::IsWindowVisible($overlay)) { throw '浮层当前不可见（全屏/自动隐藏或已切到仅托盘模式），无法验证' }

# 采样一段时间的空白时长：返回最长连续空白毫秒数与最后一次采样颜色数。
function Measure-Blank([int]$Milliseconds, [IntPtr]$Handle) {
    $deadline = (Get-Date).AddMilliseconds($Milliseconds)
    $longest = 0.0
    $run = 0.0
    $last = (Get-Date)
    $worst = 999
    while ((Get-Date) -lt $deadline) {
        $colors = [OverlayCheck]::Colors($Handle)
        if ($colors -ge 0 -and $colors -lt $worst) { $worst = $colors }
        $now = (Get-Date)
        $delta = ($now - $last).TotalMilliseconds
        $last = $now
        if ($colors -le 2) {
            $run += $delta
            if ($run -gt $longest) { $longest = $run }
        } else {
            $run = 0
        }
        Start-Sleep -Milliseconds $IntervalMs
    }
    return [pscustomobject]@{ LongestBlankMs = [math]::Round($longest); MinColors = $worst }
}

$results = New-Object System.Collections.Generic.List[object]
$bandLeft = 0; $bandRight = 0; $bandY = 0
$hasBand = [OverlayCheck]::Band([ref]$bandLeft, [ref]$bandRight, [ref]$bandY)

$buttonLeft = 0; $buttonRight = 0; $buttonY = 0
$hasButtons = [OverlayCheck]::Buttons([ref]$buttonLeft, [ref]$buttonRight, [ref]$buttonY)

# 任务栏应用按钮：坐标法只能点到按钮区，UIA 才能定位到"正在运行的应用"图标本身。
$appButton = $null
try {
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes -ErrorAction Stop
    $root = [System.Windows.Automation.AutomationElement]::RootElement
    $trayCondition = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ClassNameProperty, 'Shell_TrayWnd')
    $trayElement = $root.FindFirst([System.Windows.Automation.TreeScope]::Children, $trayCondition)
    if ($trayElement) {
        $descendants = $trayElement.FindAll(
            [System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.Condition]::TrueCondition)
        foreach ($element in $descendants) {
            if ($element.Current.Name -match '运行窗口') { $appButton = $element; break }
        }
    }
} catch {
    $appButton = $null
}

$cases = @(
    @{
        Name = '开始菜单开合'
        Act  = {
            [OverlayCheck]::Key(0x5B)
            Start-Sleep -Milliseconds 1200
            [OverlayCheck]::Key(0x1B)
        }
    },
    @{
        Name = '任务栏应用图标点击（UIA）'
        Act  = {
            if (-not $appButton) { throw '未找到任务栏上正在运行的应用按钮' }
            $box = $appButton.Current.BoundingRectangle
            $cx = [int]($box.X + $box.Width / 2)
            $cy = [int]($box.Y + $box.Height / 2)
            foreach ($n in 1..4) {
                [OverlayCheck]::Click($cx, $cy)
                Start-Sleep -Milliseconds 300
            }
        }
    },
    @{
        Name = '任务栏应用图标点击（坐标）'
        Act  = {
            if (-not $hasButtons) { throw '任务栏按钮区识别失败' }
            $span = $buttonRight - $buttonLeft
            foreach ($step in @(0.2, 0.4, 0.6, 0.8)) {
                [OverlayCheck]::Click([int]($buttonLeft + $span * $step), $buttonY)
                Start-Sleep -Milliseconds 350
            }
        }
    },
    @{
        Name = '任务栏空白处点击'
        Act  = {
            if ($hasBand) { [OverlayCheck]::Click($bandLeft + 8, $bandY) } else { throw '任务栏空白带识别失败' }
        }
    },
    @{
        Name = '任务栏时钟（日历面板）'
        Act  = {
            $tray = [OverlayCheck]::FindWindowW('Shell_TrayWnd', [NullString]::Value)
            $rect = New-Object OverlayCheck+RECT
            [void][OverlayCheck]::GetWindowRect($tray, [ref]$rect)
            [OverlayCheck]::Click($rect.right - 40, ($rect.top + $rect.bottom) / 2)
            Start-Sleep -Milliseconds 900
            [OverlayCheck]::Key(0x1B)
        }
    }
)

$failed = $false
foreach ($case in $cases) {
    try {
        & $case.Act
        $measure = Measure-Blank ($Seconds * 1000) $overlay
        $pass = $measure.LongestBlankMs -le $MaxBlankMs
        $results.Add([pscustomobject]@{
            Case           = $case.Name
            LongestBlankMs = $measure.LongestBlankMs
            MinColors      = $measure.MinColors
            Result         = if ($pass) { 'Pass' } else { 'Fail' }
        })
        if (-not $pass) { $failed = $true }
    } catch {
        $results.Add([pscustomobject]@{
            Case           = $case.Name
            LongestBlankMs = 'n/a'
            MinColors      = 'n/a'
            Result         = "Fail: $($_.Exception.Message)"
        })
        $failed = $true
    }
}

$results | Format-Table -AutoSize | Out-String | Write-Output
Write-Output ("浮层 {0}，空白带 {1}-{2}，判定阈值 {3} ms/次" -f $overlay, $bandLeft, $bandRight, $MaxBlankMs)
if ($failed) { Write-Output 'RESULT: Fail'; exit 1 }
Write-Output 'RESULT: Pass'
exit 0