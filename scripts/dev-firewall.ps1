# Windows 开发机的防火墙设置（需要管理员权限）。
#
# 开发期间，每个新编译出的、会监听网络的测试程序第一次运行时，Windows 防火墙都会弹窗询问。
# 测试程序的路径里带哈希、每次编译都不同，所以会不停地弹。
#
#   powershell -ExecutionPolicy Bypass -File scripts\dev-firewall.ps1 -Apply    # 开发期设置
#   powershell -ExecutionPolicy Bypass -File scripts\dev-firewall.ps1 -Revert   # 恢复
#
# -Apply 做三件事：
#   1. 关掉"有新程序被阻止时通知我"。没有放行规则的程序会被静默阻止局域网的入站连接，不再弹窗。
#      同一台电脑上的测试走回环地址，不受影响。
#   2. 为需要和手机走局域网直连的 FerryBeam 程序（各工作树的 Windows 图形端、命令行端）按固定路径放行，
#      只放行来自本地子网的入站。路径在重新编译后不变，所以规则一直有效。
#   3. 删除之前弹窗时点"允许"留下的、指向测试程序的放行规则（路径在 target 目录下的那些）。
# -Revert 恢复弹窗，并删除第 2 步加的规则。

param([switch]$Apply, [switch]$Revert)

$ErrorActionPreference = 'Stop'
$Group = 'FerryBeam dev'

$principal = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Error '需要以管理员身份运行。'
}

if ($Apply -eq $Revert) { Write-Error '请指定 -Apply 或 -Revert 之一。' }

if ($Revert) {
    Set-NetFirewallProfile -All -NotifyOnListen True
    Get-NetFirewallRule -Group $Group -ErrorAction SilentlyContinue | Remove-NetFirewallRule
    Write-Output '已恢复：新程序被阻止时会再次弹窗；开发期放行规则已删除。'
    return
}

Set-NetFirewallProfile -All -NotifyOnListen False

$roots = @('D:\pro\FerryBeam', 'D:\pro\anysend','D:\pro\fb-win', 'D:\pro\fb-android')
$relative = @(
    'app\build\windows\x64\runner\Debug\ferrybeam.exe',
    'app\build\windows\x64\runner\Release\ferrybeam.exe',
    'app\build\hooks\windows\ferrybeam.exe',
    'app\build\hooks\windows-release\ferrybeam.exe',
    'target\release\ferrybeam.exe',
    'target\debug\ferrybeam.exe'
)
Get-NetFirewallRule -Group $Group -ErrorAction SilentlyContinue | Remove-NetFirewallRule
$n = 0
foreach ($r in $roots) {
    foreach ($p in $relative) {
        $exe = Join-Path $r $p
        # 弹窗时点"取消"会给该程序留下阻止规则，阻止优先于放行，所以先删掉这些路径上的旧规则。
        Get-NetFirewallApplicationFilter | Where-Object { $_.Program -eq $exe } | Get-NetFirewallRule |
            Where-Object { $_.Group -ne $Group } | Remove-NetFirewallRule
        New-NetFirewallRule -DisplayName "FerryBeam dev: $exe" -Group $Group -Direction Inbound -Action Allow `
            -Program $exe -RemoteAddress LocalSubnet -Profile Any | Out-Null
        $n++
    }
}

# 第 3 步：之前弹窗留下的、指向 target 目录下测试程序的规则（不含上面按固定路径加的）。
$stale = Get-NetFirewallApplicationFilter | Where-Object {
    $_.Program -match '\\(anysend|fb-win|fb-android)\\(target[^\\]*|app\\rust\\target)\\'
} | Get-NetFirewallRule | Where-Object { $_.Group -ne $Group }
$staleCount = @($stale).Count
$stale | Remove-NetFirewallRule

Write-Output "已设置：不再弹窗；加了 $n 条按固定路径放行的规则；删除了 $staleCount 条测试程序留下的旧规则。"
