# SPDX-License-Identifier: GPL-3.0-or-later
# Runs shell-screen in a test machine (docs/dev/drill-kit.md). Beside this script lie shell-screen.exe and machine.txt,
# whose first line is the name of the machine. The results go to the folder `out` beside it.
$ErrorActionPreference = 'Stop'
trap {
    Write-Output "could not begin: $_"
    exit 3
}

# The script changes a setting of the user, so it asks the question of the program first. The operators of PowerShell skip
# some characters when they compare, so they cannot say that the name is the same.
$machine = "$(Get-Content -LiteralPath (Join-Path $PSScriptRoot 'machine.txt') -TotalCount 1)"
$key = 'HKLM:\SOFTWARE\Microsoft\Virtual Machine\Guest\Parameters'
$guest = Get-ItemProperty -LiteralPath $key -Name VirtualMachineName -ErrorAction SilentlyContinue
$same = [string]::Equals("$($guest.VirtualMachineName)", $machine, [StringComparison]::Ordinal)
if ($machine -eq '' -or -not $same) {
    Write-Output 'could not begin: this is not the named machine'
    exit 3
}
$program = Join-Path $PSScriptRoot 'shell-screen.exe'
if (-not (Test-Path -LiteralPath $program)) { throw 'shell-screen.exe is missing' }
$out = Join-Path $PSScriptRoot 'out'
$null = New-Item -ItemType Directory -Force -Path $out

$tips = @{
    ja = '0411:{03B5835F-F03C-411B-9CE2-AA23E1171E36}{A76C93D9-5523-4E90-AAFA-4DB112F9AC76}'
    zh = '0804:{81D4E9C9-1D3B-41BC-9E6C-4B40BF79E35E}{FA550B04-5AD7-411F-A5AC-CA038EC515D7}'
}
$codes = @()
# In milliseconds. The limits inside the program add up to less than two and a half minutes, so a run that takes longer
# hangs in a call of Windows. It must not cost the runs after it.
$limit = 180000

function Invoke-Screen([string]$Name, [string[]]$Arguments) {
    # The program stays in the hidden console of this script, because a new console would come to the front.
    $start = New-Object Diagnostics.ProcessStartInfo $program, ($Arguments -join ' ')
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = $start.StandardErrorEncoding = [Text.Encoding]::UTF8
    $process = [Diagnostics.Process]::Start($start)
    $output = $process.StandardOutput.ReadToEndAsync()
    $errors = $process.StandardError.ReadToEndAsync()
    if ($process.WaitForExit($limit)) {
        $code = $process.ExitCode
        $end = "ended with $code"
    } else {
        $process.Kill()
        $process.WaitForExit()
        $code = 4
        $end = 'did not end in time and was ended'
    }
    [IO.File]::WriteAllText((Join-Path $out "$Name.txt"), $output.Result)
    [IO.File]::WriteAllText((Join-Path $out "$Name.err.txt"), $errors.Result)
    $script:codes += $code
    Write-Output "$Name $end"
}

# What the windows of the user start with before this script sets it.
Write-Output "languages: $((Get-WinUserLanguageList).LanguageTag -join ', ')"
Write-Output "default input method: $(Get-WinDefaultInputMethodOverride | Out-String)"
Invoke-Screen 'facts' @('facts')
# A run can leave its input method active in the session. So in this order no run finds the one that it wants there, unless
# the default gives it, or the windows of the user start with Japanese.
foreach ($pair in @(@('ja', 'ja'), @('zh', 'zh'), @('zh', 'ja'), @('ja', 'zh'))) {
    $default, $language = $pair
    Set-WinDefaultInputMethodOverride -InputTip $tips[$default]
    Invoke-Screen "compose-$language-default-$default" @('compose', '--machine', "`"$machine`"", '--language', $language)
}

foreach ($code in 1, 3, 4) {
    if ($codes -contains $code) { exit $code }
}
# Any other code but 0 is that of a program that crashed.
if ($codes | Where-Object { $_ -ne 0 }) { exit 4 }
exit 0
