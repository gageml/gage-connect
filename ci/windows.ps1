# Installs gage-connect and the icon on Windows, as a user does, and goes
# through what the user can do with them. The programs are those in BuildDir.
#
#   ci/windows.ps1 BUILD_DIR
#
# It changes the programs and tasks of the user it runs as, so it is for a
# computer of the CI alone.
param([Parameter(Mandatory)][string]$BuildDir)

$ErrorActionPreference = 'Stop'
if ($env:CI -ne 'true') { throw 'this is for the CI alone' }
$build = (Resolve-Path $BuildDir).Path
$repo = Split-Path $PSScriptRoot
$work = Join-Path $env:RUNNER_TEMP "gage $([Guid]::NewGuid())"
$port = 3917
$url = "http://127.0.0.1:$port"

# A name with a space shows what is not quoted.
$env:GAGE_HOME = "$work\gage home"
$env:CLAUDE_CONFIG_DIR = "$work\claude"
$env:CODEX_HOME = "$work\codex"
$env:PI_CODING_AGENT_DIR = "$work\pi"
$env:XDG_DATA_HOME = "$work\data"
$env:GAGE_INSTALL_DIR = "$work\bin"
$env:GAGE_RELEASES = "$url/releases"
$connect = "$work\bin\gage-connect.exe"
$shortcut = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Gage Connect.lnk"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

function Step($text) { Write-Host "`n== $text" }
function Assert($what, $is) { if (-not $is) { throw "not so: $what" } }

# Wait until a condition holds, for 40 seconds.
function Wait-For($what, [scriptblock]$condition) {
    foreach ($n in 1..80) {
        try { if (& $condition) { return } } catch { }
        Start-Sleep -Milliseconds 500
    }
    throw "this did not come true: $what"
}

# Run the program, whose failure PowerShell would pass over.
function Gage {
    & $connect @args
    if ($LASTEXITCODE -ne 0) { throw "gage-connect $args ended with $LASTEXITCODE" }
}

function Task { Get-ScheduledTask -TaskName 'Gage Connect*' -ErrorAction SilentlyContinue }
function Copiers {
    Get-CimInstance Win32_Process -Filter "Name = 'gage-connect.exe'" |
        Where-Object { $_.CommandLine -like '*run --service*' }
}
function Icons {
    Get-CimInstance Win32_Process -Filter "Name = 'gage-tray.exe'" |
        Where-Object { $_.CommandLine -notlike '*--service*' }
}
function Has-Sessions($count) {
    $now = Invoke-RestMethod "$url/test/sessions"
    $now.sessions -eq $count -and $now.whole -eq $count
}
function Is-Phase($name) {
    (Get-Content -Raw "$env:GAGE_HOME\connect\activity.json" | ConvertFrom-Json).phase.name -eq $name
}
function New-Session($text, $age = 0) {
    $id = [Guid]::NewGuid()
    $line = "{`"type`":`"user`",`"message`":{`"content`":`"session $text`"}}`n"
    $path = "$env:CLAUDE_CONFIG_DIR\projects\C--app\$id.jsonl"
    [IO.File]::WriteAllText($path, $line)
    [IO.File]::SetLastWriteTime($path, (Get-Date).AddMinutes(-$age))
}
function Install {
    '' | powershell -NoProfile -ExecutionPolicy Bypass -File "$repo\scripts\connect.ps1"
    if ($LASTEXITCODE -ne 0) { throw "the installer ended with $LASTEXITCODE" }
}
function User-Path {
    (Get-Item HKCU:\Environment).GetValue('Path', '', 'DoNotExpandEnvironmentNames') -split ';'
}

$server = $null
try {
    Step 'A release and a server'
    $version = (& "$build\gage-connect.exe" --version).Split(' ')[1]
    $name = "gage-connect-$version-x86_64-pc-windows-msvc"
    foreach ($dir in 'release', $name, 'claude\projects\C--app', 'gage home\connect', 'agents') {
        New-Item -ItemType Directory -Force "$work\$dir" | Out-Null
    }
    Copy-Item "$build\gage-connect.exe", "$build\gage-tray.exe" "$work\$name"
    & "$env:SystemRoot\System32\tar.exe" -C $work -czf "$work\release\$name.tar.gz" $name
    $hash = (Get-FileHash "$work\release\$name.tar.gz").Hash.ToLower()
    [IO.File]::WriteAllText("$work\release\SHA256SUMS", "$hash *$name.tar.gz`n")
    $arguments = "`"$repo\ci\server.py`"", $port, "`"$work\release`"", $version
    $server = Start-Process python $arguments -PassThru -WindowStyle Hidden
    Wait-For 'the server answers' { Has-Sessions 0 }
    # An hour apart, since the history starts at a time and not at a number
    foreach ($n in 1..120) { New-Session $n (60 * $n) }
    $login = @{ server = $url; secret = 'test-secret' } | ConvertTo-Json
    [IO.File]::WriteAllText("$env:GAGE_HOME\connect\credential.json", $login)
    # An agent that is a script, as npm installs it. It writes down what it is
    # given, as a program that Node runs gets it.
    $script = 'require("fs").appendFileSync(process.env.GAGE_TEST_ARGS, ' +
        'JSON.stringify(process.argv.slice(2)) + "\n")'
    [IO.File]::WriteAllText("$work\agents\agent.js", $script)
    [IO.File]::WriteAllText("$work\agents\claude.cmd", "@node `"%~dp0\agent.js`" %*`r`n")
    $env:GAGE_TEST_ARGS = "$work\agents\args"
    $env:Path = "$work\agents;$env:Path"

    Step 'Install without a terminal'
    Install
    Assert 'both programs are there' ((Test-Path $connect) -and (Test-Path "$work\bin\gage-tray.exe"))
    Assert 'the directory is in the Path' ((User-Path) -contains "$work\bin")

    Step 'Set up'
    Gage init --yes
    Assert 'the latest 100 are copied' (Has-Sessions 100)
    Wait-For 'the copying runs' { @(Copiers).Count -eq 1 }
    Wait-For 'it is up to date' { Is-Phase up_to_date }
    Gage status
    Task | Format-List TaskName, State
    Export-ScheduledTask -TaskName (Task).TaskName
    $line = Get-Content "$work\agents\args" | Select-Object -Last 1
    Write-Host "Claude Code was given: $line"
    $given = $line | ConvertFrom-Json
    $config = $given[5] | ConvertFrom-Json
    Assert 'the URL is whole' ($config.url -eq "$url/mcp")

    Step 'The command for the headers runs in both shells'
    [IO.File]::WriteAllText("$work\headers.cmd", "@$($config.headersHelper)`r`n")
    $headers = & "$work\headers.cmd" | ConvertFrom-Json
    Assert 'cmd gives the headers' ($headers.Authorization -eq 'Bearer test-secret')
    [IO.File]::WriteAllText("$work\headers.sh", $config.headersHelper)
    $headers = & "$env:ProgramFiles\Git\bin\bash.exe" "$work\headers.sh" | ConvertFrom-Json
    Assert 'bash gives the headers' ($headers.Authorization -eq 'Bearer test-secret')

    Step 'The icon'
    $tray = Start-Process "$work\bin\gage-tray.exe" '--check' -Wait -PassThru
    $hasTray = $tray.ExitCode -eq 0
    Write-Host "The runner has a system tray: $hasTray"
    if ($hasTray) {
        Wait-For 'the icon is shown' { @(Icons).Count -eq 1 }
        Assert 'it starts at logon' ((Get-ItemProperty $run).'Gage Connect' -like '*gage-tray.exe*')
        Assert 'it is in the Start menu' (Test-Path $shortcut)
        Start-Sleep 5
        Assert 'it stays' (@(Icons).Count -eq 1)
    }

    Step 'A new session is copied'
    New-Session new
    Wait-For 'it is copied' { Has-Sessions 101 }

    Step 'Pause and resume'
    Gage pause
    Wait-For 'it is paused' { Is-Phase paused }
    New-Session paused
    Start-Sleep 7
    Assert 'nothing is copied' (Has-Sessions 101)
    Gage resume
    Wait-For 'it goes on' { Has-Sessions 102 }

    Step 'All of the history'
    Gage history all
    Wait-For 'the rest is copied' { Has-Sessions 122 }

    Step "A failure starts it again, and the user's stop does not"
    $old = @(Copiers)[0].ProcessId
    Stop-Process -Force $old
    Wait-For 'it runs again' { @(Copiers).Count -eq 1 -and @(Copiers)[0].ProcessId -ne $old }
    Wait-For 'it is up to date' { Is-Phase up_to_date }
    Gage stop
    Assert 'it ended by itself' (Is-Phase stopped)
    Assert 'nothing runs' (@(Copiers).Count -eq 0 -and @(Icons).Count -eq 0)
    Start-Sleep 12
    Assert 'it stays so' (@(Copiers).Count -eq 0)
    Gage start
    Wait-For 'it runs' { @(Copiers).Count -eq 1 }
    Wait-For 'it is up to date' { Is-Phase up_to_date }

    Step 'Ending the task ends the copying'
    Stop-ScheduledTask -TaskName (Task).TaskName
    Wait-For 'nothing runs' { @(Copiers).Count -eq 0 }
    Gage start
    Wait-For 'it runs' { @(Copiers).Count -eq 1 }

    Step 'Upgrade while it runs'
    $old = @(Copiers)[0].ProcessId
    Install
    Assert 'the old programs have other names' (@(Get-ChildItem "$work\bin\*.old").Count -eq 2)
    Gage installed
    Wait-For 'the new one runs' { @(Copiers).Count -eq 1 -and @(Copiers)[0].ProcessId -ne $old }
    if ($hasTray) { Wait-For 'one icon is shown' { @(Icons).Count -eq 1 } }
    Gage installed
    Assert 'the old programs are gone' (-not (Test-Path "$work\bin\*.old"))

    Step 'Deleted data is not sent again'
    Invoke-RestMethod -Method Post "$url/test/delete" | Out-Null
    New-Session after
    Wait-For 'it knows' { Is-Phase deleted }
    Assert 'nothing is sent' (Has-Sessions 0)
    Gage resume
    Wait-For 'all is sent again' { Has-Sessions 123 }

    Step 'Uninstall'
    Gage uninstall --yes
    Assert 'the task is gone' (-not (Task))
    Wait-For 'nothing runs' { @(Copiers).Count -eq 0 -and @(Icons).Count -eq 0 }
    Assert 'it does not start at logon' (-not (Get-ItemProperty $run).'Gage Connect')
    Assert 'it is not in the Start menu' (-not (Test-Path $shortcut))
    Wait-For 'the programs are gone' { -not (Test-Path "$work\bin") }
    Assert 'the Path is as before' ((User-Path) -notcontains "$work\bin")
    Assert 'the login is gone' (-not (Test-Path "$env:GAGE_HOME\connect\credential.json"))
    Write-Host "`nAll of it worked"
} catch {
    Write-Host "-- FAILED: $_`n$($_.ScriptStackTrace)"
    Task | Get-ScheduledTaskInfo | Format-List
    Get-CimInstance Win32_Process -Filter "Name like 'gage%'" | Format-List ProcessId, CommandLine
    Get-ChildItem "$work\bin", "$env:GAGE_HOME\connect" -ErrorAction SilentlyContinue
    Get-Content "$env:GAGE_HOME\connect\connect.log", "$env:GAGE_HOME\connect\activity.json" -ErrorAction SilentlyContinue
    exit 1
} finally {
    if ($server) { Stop-Process $server -ErrorAction SilentlyContinue }
}
