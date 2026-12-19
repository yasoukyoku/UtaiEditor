$ErrorActionPreference = 'Stop'
$encoding = [System.Text.UTF8Encoding]::new($false, $true)
$reader = [System.IO.StreamReader]::new([Console]::OpenStandardInput(), $encoding, $false)
$writer = [System.IO.StreamWriter]::new([Console]::OpenStandardOutput(), $encoding)
$writer.AutoFlush = $true
$script:loaded = $false

function Fail-Driver([string] $code, [string] $step, [long] $number = 0) {
    $error = [System.Exception]::new($code)
    $error.Data['driverCode'] = $code
    $error.Data['driverStep'] = $step
    $error.Data['driverNumber'] = $number
    throw $error
}
function Required($request, [string] $name) {
    $property = $request.PSObject.Properties[$name]
    if ($null -eq $property -or $null -eq $property.Value) { Fail-Driver 'badArgument' $name }
    return ,$property.Value
}
function Load-Automation {
    if (-not $script:loaded) {
        Add-Type -AssemblyName UIAutomationClient
        Add-Type -AssemblyName UIAutomationTypes
        $script:loaded = $true
    }
}
function Window-Element($request) {
    $processId = Required $request 'pid'
    if (($processId -isnot [int] -and $processId -isnot [long]) -or $processId -lt 1 -or $processId -gt [int]::MaxValue) { Fail-Driver 'badArgument' 'pid' }
    $text = [string](Required $request 'window')
    $number = 0L
    if (-not [long]::TryParse($text, [ref]$number) -or $number -eq 0) { Fail-Driver 'badArgument' 'window' }
    try { $element = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]::new($number)) }
    catch { Fail-Driver 'notFound' 'AutomationElement.FromHandle' $_.Exception.HResult }
    if ($null -eq $element) { Fail-Driver 'notFound' 'AutomationElement.FromHandle' }
    try { $owner = $element.Current.ProcessId }
    catch { Fail-Driver 'notFound' 'AutomationElement.ProcessId' $_.Exception.HResult }
    if ($owner -ne [int]$processId) { Fail-Driver 'notFound' 'AutomationElement.ProcessId' }
    return $element
}
function Control-Element($window, [string] $id) {
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $id)
    return $window.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}
function In-Limit($clock, [long] $limit) {
    if ($clock.ElapsedMilliseconds -ge $limit) { Fail-Driver 'timeout' $script:step }
    Start-Sleep -Milliseconds 20
}

while ($null -ne ($line = $reader.ReadLine())) {
    $id = $null
    $script:step = 'json'
    $quit = $false
    try {
        try { $request = ConvertFrom-Json -InputObject $line -ErrorAction Stop }
        catch { Fail-Driver 'badJson' 'ConvertFrom-Json' $_.Exception.HResult }
        if ($null -eq $request -or $request -is [array] -or $request -is [string] -or $request -is [ValueType]) {
            Fail-Driver 'badJson' 'object'
        }
        $id = Required $request 'id'
        $command = Required $request 'command'
        if ($command -isnot [string]) { Fail-Driver 'badArgument' 'command' }
        $limit = Required $request 'limitMs'
        if (($limit -isnot [int] -and $limit -isnot [long]) -or $limit -lt 1 -or $limit -gt 240000) {
            Fail-Driver 'badArgument' 'limitMs'
        }
        $clock = [System.Diagnostics.Stopwatch]::StartNew()
        $script:step = $command
        $data = @{}
        switch ($command) {
            'ping' {
                $text = Required $request 'text'
                if ($text -isnot [string]) { Fail-Driver 'badArgument' 'text' }
                $data = @{ text = $text }
            }
            'quit' { $quit = $true }
            'windows' {
                $processId = Required $request 'pid'
                $title = Required $request 'title'
                $count = Required $request 'count'
                $without = Required $request 'without'
                if (($processId -isnot [int] -and $processId -isnot [long]) -or $processId -le 0 -or
                    $title -isnot [string] -or $count -isnot [int] -or $count -lt 0 -or $without -isnot [array]) {
                    Fail-Driver 'badArgument' 'windows'
                }
                Load-Automation
                $script:step = 'AutomationElement.FindAll windows'
                $condition = [System.Windows.Automation.AndCondition]::new(
                    [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ProcessIdProperty, [int]$processId),
                    [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty, $title))
                while ($true) {
                    $found = [System.Windows.Automation.AutomationElement]::RootElement.FindAll(
                        [System.Windows.Automation.TreeScope]::Children, $condition)
                    $handles = @()
                    foreach ($window in $found) {
                        $handle = [string]$window.Current.NativeWindowHandle
                        if (-not $window.Current.IsOffscreen -and $without -notcontains $handle) { $handles += $handle }
                    }
                    if ($handles.Count -eq $count) { $data = @{ windows = $handles }; break }
                    In-Limit $clock $limit
                }
            }
            { $_ -in 'read', 'press', 'set', 'close' } {
                Load-Automation
                $script:step = 'AutomationElement.FromHandle'
                $window = Window-Element $request
                if ($command -eq 'close') {
                    $script:step = 'WindowPattern.Close'
                    $pattern = $window.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern)
                    $pattern.Close()
                    break
                }
                $controlId = Required $request 'idOfControl'
                if ($controlId -isnot [string] -or $controlId.Length -eq 0) { Fail-Driver 'badArgument' 'idOfControl' }
                $script:step = 'AutomationElement.FindFirst control'
                while ($true) {
                    $control = Control-Element $window $controlId
                    if ($null -ne $control -and ($command -ne 'press' -or $control.Current.IsEnabled)) { break }
                    In-Limit $clock $limit
                }
                switch ($command) {
                    'read' {
                        $script:step = 'AutomationElement.FindAll Text descendants'
                        $condition = [System.Windows.Automation.PropertyCondition]::new(
                            [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
                            [System.Windows.Automation.ControlType]::Text)
                        while ($true) {
                            $texts = $control.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition)
                            if ($texts.Count -gt 0) {
                                $names = @()
                                foreach ($text in $texts) { $names += $text.Current.Name }
                                $data = @{ text = ($names -join '') }
                                break
                            }
                            In-Limit $clock $limit
                        }
                    }
                    'press' {
                        $script:step = 'InvokePattern.Invoke'
                        $pattern = $control.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
                        $pattern.Invoke()
                    }
                    'set' {
                        $text = Required $request 'text'
                        if ($text -isnot [string]) { Fail-Driver 'badArgument' 'text' }
                        $script:step = 'ValuePattern.SetValue and read-back'
                        $pattern = $control.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
                        $pattern.SetValue($text)
                        while ($pattern.Current.Value -cne $text) { In-Limit $clock $limit }
                        $data = @{ text = $pattern.Current.Value }
                    }
                }
            }
            default { Fail-Driver 'unknownCommand' 'command' }
        }
        $answer = @{ id = $id; ok = $true; data = $data }
    } catch {
        $exception = $_.Exception
        while ($null -ne $exception.InnerException) { $exception = $exception.InnerException }
        $code = 'failed'
        $step = $script:step
        $number = [long]$exception.HResult
        if ($exception.Data.Contains('driverCode')) {
            $code = $exception.Data['driverCode']
            $step = $exception.Data['driverStep']
            $number = [long]$exception.Data['driverNumber']
        }
        $answer = @{ id = $id; ok = $false; code = $code; step = $step; hresult = $number }
    }
    $writer.WriteLine((ConvertTo-Json -InputObject $answer -Depth 16 -Compress))
    if ($quit) { break }
}
$writer.Flush()
exit 0
