<#
  Launch Claude Desktop under a separate profile (separate sign-in).
  Usage:
    Start-ClaudeProfile.ps1            -> your normal/default Claude Desktop
    Start-ClaudeProfile.ps1 personal   -> profile "personal" (own login, own settings)
  Each profile is its own folder under %LOCALAPPDATA%\Claude-Profiles\<name>,
  so several accounts can run side by side. The default profile is never touched.
#>
param([string]$Profile)

if (-not $Profile) {
    Start-Process "shell:AppsFolder\Claude_pzs8sxrjxfjjc!Claude"
    return
}

$dir = Join-Path $env:LOCALAPPDATA "Claude-Profiles\$Profile"
New-Item -ItemType Directory -Force $dir | Out-Null

# Resolve current install each time (the versioned folder changes on update)
$app = Get-ChildItem "C:\Program Files\WindowsApps" -Directory -Filter "Claude_*_x64__pzs8sxrjxfjjc" -ErrorAction SilentlyContinue |
       Sort-Object { [version]($_.Name -split '_')[1] } -Descending | Select-Object -First 1
if (-not $app) { Write-Error "Claude Desktop install not found"; exit 1 }

Start-Process (Join-Path $app.FullName "app\claude.exe") -ArgumentList "--user-data-dir=`"$dir`""
