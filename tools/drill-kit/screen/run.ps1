# SPDX-License-Identifier: GPL-3.0-or-later
# Runs shell-screen in a test machine (docs/dev/drill-kit.md). Beside this script lie shell-screen.exe and machine.txt,
# whose first line is the name of the machine. The results go to the folder `out` beside it.
$ErrorActionPreference = 'Stop'
trap {
    Write-Output "could not begin: $_"
    exit 3
}

# The script asks the question of the program before it starts anything. The operators of PowerShell skip some characters
# when they compare, so they cannot say that two texts are the same.
function Assert-Value([string]$Key, [string]$Name, [string]$Wanted) {
    $value = (Get-ItemProperty -LiteralPath $Key -Name $Name -ErrorAction SilentlyContinue).$Name
    if ($Wanted -eq '' -or -not [string]::Equals("$value", $Wanted, [StringComparison]::Ordinal)) {
        Write-Output "could not begin: this is not the named machine ($Name)"
        exit 3
    }
}
$machine = "$(Get-Content -LiteralPath (Join-Path $PSScriptRoot 'machine.txt') -TotalCount 1)"
Assert-Value 'HKLM:\SOFTWARE\Microsoft\Virtual Machine\Guest\Parameters' 'VirtualMachineName' $machine
Assert-Value 'HKLM:\HARDWARE\DESCRIPTION\System\BIOS' 'SystemProductName' 'Virtual Machine'
$program = Join-Path $PSScriptRoot 'shell-screen.exe'
if (-not (Test-Path -LiteralPath $program)) { throw 'shell-screen.exe is missing' }
$out = Join-Path $PSScriptRoot 'out'
$null = New-Item -ItemType Directory -Force -Path $out

$codes = @()
# In milliseconds. Twenty good attempts take less than a minute. A run that takes longer than this hangs in a call of
# Windows, or hardly any of its keys gets an answer. It must not cost the runs after it.
$limit = 300000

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
    # The last line of the program says why it ended so.
    Write-Output "$Name $end`: $(($output.Result.TrimEnd() -split "`n")[-1])"
}

Invoke-Screen 'facts' @('facts')
foreach ($language in 'ja', 'zh') {
    Invoke-Screen "compose-$language" @('compose', '--machine', "`"$machine`"", '--language', $language)
}

foreach ($code in 1, 3, 4) {
    if ($codes -contains $code) { exit $code }
}
# Any other code but 0 is that of a program that crashed.
if ($codes | Where-Object { $_ -ne 0 }) { exit 4 }
exit 0
