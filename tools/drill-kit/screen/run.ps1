# SPDX-License-Identifier: GPL-3.0-or-later
# Runs shell-screen in a test machine (docs/dev/drill-kit.md). Beside this script lie shell-screen.exe and machine.txt,
# whose first line is the name of the machine. For the runs with a shell the app roots `electron` and `tauri` lie there
# too, each if it is wanted, and the built pages `pages\lyric` and `pages\gates`. The results go to the folder `out`.
$ErrorActionPreference = 'Stop'
$codes = @()
$shells = @()
trap {
    # What a run before it found stays found.
    if ($codes -contains 1) {
        Write-Output "could not go on: $_"
        exit 1
    }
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

# Twenty good attempts of `compose` take less than a minute. A run that takes longer than its limit hangs in a call of
# Windows, or hardly any of its keys gets an answer. It must not cost the runs after it. But the application of a run that
# is ended here stays, and with it no other run with its app root begins. So the limit of such a run is longer than the
# one after which the program ends the application by itself.
function Invoke-Screen([string]$Name, [string[]]$Arguments, [int]$Minutes = 5) {
    # The program stays in the hidden console of this script, because a new console would come to the front.
    $start = New-Object Diagnostics.ProcessStartInfo $program, ($Arguments -join ' ')
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = $start.StandardErrorEncoding = [Text.Encoding]::UTF8
    $process = [Diagnostics.Process]::Start($start)
    $output = $process.StandardOutput.ReadToEndAsync()
    $errors = $process.StandardError.ReadToEndAsync()
    if ($process.WaitForExit($Minutes * 60000)) {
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
    # Whoever started this script can end it at any time, so the logs and results are kept after each run. A result lies in
    # a folder of its own, beside what the page driver read.
    foreach ($shell in $shells) {
        $to = Join-Path $out $shell
        $null = New-Item -ItemType Directory -Force -Path $to
        $root = Join-Path $PSScriptRoot $shell
        Get-Item -Path (Join-Path $root 'media.*'), (Join-Path $root 'logs*') |
            Copy-Item -Destination $to -Recurse -Force -Exclude '*.wav'
    }
}

Invoke-Screen 'facts' @('facts')
foreach ($language in 'ja', 'zh') {
    Invoke-Screen "compose-$language" @('compose', '--machine', "`"$machine`"", '--language', $language)
}

# A few attempts in each shell come first, so that a shell that gets no keys shows early. An app root holds one page.
$shells = @('electron', 'tauri' | Where-Object { Test-Path -LiteralPath (Join-Path $PSScriptRoot $_) })
Write-Output "app roots here: $($shells.Count) $shells"
foreach ($round in 'trial', 'control', 'full') {
    $page = if ($round -eq 'control') { 'gates' } else { 'lyric' }
    foreach ($shell in $shells) {
        $root = Join-Path $PSScriptRoot $shell
        $ui = Join-Path (Get-Item -Path (Join-Path $root 'app\*')).FullName 'ui'
        Remove-Item -LiteralPath $ui -Recurse -Force
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot "pages\$page") -Destination $ui -Recurse
        Write-Output "$shell has the page $page"
        $application = '--machine', "`"$machine`"", '--app-root', "`"$root`"", '--shell', $shell
        foreach ($language in 'ja', 'zh') {
            $arguments = @('ime') + $application + '--language', $language
            if ($round -ne 'full') { $arguments += "--$round" }
            # The program ends the application by itself after ten minutes.
            Invoke-Screen "ime-$shell-$language-$round" $arguments 12
        }
        # This needs no input method, but the page of its round. The program ends the application after three minutes.
        if ($round -eq 'trial') { Invoke-Screen "alt-$shell" (@('alt') + $application) }
    }
}

foreach ($code in 1, 3, 4) {
    if ($codes -contains $code) { exit $code }
}
# Any other code but 0 is that of a program that crashed.
if ($codes | Where-Object { $_ -ne 0 }) { exit 4 }
exit 0
