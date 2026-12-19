# Installs Gage Connect on Windows for the current user and sets it up:
#
#   powershell -ExecutionPolicy Bypass -c "irm https://gage.io/connect.ps1 | iex"
#
# Run it again to upgrade. Set GAGE_INSTALL_DIR to install in a directory
# other than %LOCALAPPDATA%\Programs\gage.

# gage-server serves its own copy of this file. This one is for testing.

# In a function, so that a download of this script that is cut off runs nothing.
function Install-GageConnect {
    # Which build to install: `release` is the latest release, and `dev` is
    # the development build. gage-server serves this file with `dev` here at
    # https://gage.io/connect-dev.ps1.
    $channel = 'release'
    $ErrorActionPreference = 'Stop'
    # The progress bar of Windows PowerShell makes a download many times slower.
    $ProgressPreference = 'SilentlyContinue'
    # Windows PowerShell may not offer this version, and GitHub needs it.
    [Net.ServicePointManager]::SecurityProtocol =
        [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $releases = 'https://github.com/gageml/gage-connect/releases'
    if ($env:GAGE_RELEASES) { $releases = $env:GAGE_RELEASES }
    $dir = Join-Path $env:LOCALAPPDATA 'Programs\gage'
    if ($env:GAGE_INSTALL_DIR) { $dir = $env:GAGE_INSTALL_DIR }

    if (-not [Environment]::Is64BitOperatingSystem) {
        throw 'Gage Connect needs a 64-bit Windows'
    }
    $tar = Join-Path $env:SystemRoot 'System32\tar.exe'
    if (-not (Test-Path $tar)) {
        throw 'Gage Connect needs Windows 10 version 1803 or later'
    }

    if ($channel -eq 'dev') {
        # One release holds the development build, and each build replaces
        # the one before it.
        $tag = 'dev'
    } else {
        # The tag of the latest release, from where its page redirects to. The
        # GitHub API would limit how many people on one network can install in
        # an hour.
        $request = [Net.WebRequest]::Create("$releases/latest")
        $request.Method = 'HEAD'
        $request.AllowAutoRedirect = $false
        $response = $request.GetResponse()
        $location = $response.Headers['Location']
        $response.Close()
        if ($location -notmatch '/tag/(v[^/]+)$') { throw 'the latest release was not found' }
        $tag = $Matches[1]
    }
    # Windows on ARM runs this one too.
    $name = "gage-connect-$($tag -replace '^v')-x86_64-pc-windows-msvc"

    $tmp = Join-Path ([IO.Path]::GetTempPath()) "gage-$([Guid]::NewGuid())"
    New-Item -ItemType Directory $tmp | Out-Null
    try {
        Write-Host "Installing Gage Connect $tag to $dir"
        $archive = Join-Path $tmp "$name.tar.gz"
        $sums = Join-Path $tmp 'SHA256SUMS'
        Invoke-WebRequest -UseBasicParsing "$releases/download/$tag/$name.tar.gz" -OutFile $archive
        Invoke-WebRequest -UseBasicParsing "$releases/download/$tag/SHA256SUMS" -OutFile $sums
        $expected = $null
        foreach ($line in Get-Content $sums) {
            $hash, $file = $line -split '\s+\*?', 2
            if ($file -eq "$name.tar.gz") { $expected = $hash }
        }
        $actual = (Get-FileHash -Algorithm SHA256 $archive).Hash
        if (-not $expected -or $actual -ne $expected) { throw 'the download is damaged' }

        & $tar -xzf $archive -C $tmp
        if ($LASTEXITCODE -ne 0) { throw 'the download cannot be unpacked' }
        New-Item -ItemType Directory -Force $dir | Out-Null
        # The applet first, since the program starts it. Windows does not
        # replace a program that runs, but lets it have another name. The new
        # program deletes the old ones.
        foreach ($program in 'gage-tray.exe', 'gage-connect.exe') {
            $path = Join-Path $dir $program
            if (Test-Path $path) {
                Move-Item $path "$path.$([Guid]::NewGuid()).old"
            }
            Copy-Item (Join-Path $tmp "$name\$program") $path
        }
    } finally {
        Remove-Item -Recurse -Force $tmp
    }

    Add-ToPath $dir

    $connect = Join-Path $dir 'gage-connect.exe'
    if ([Console]::IsInputRedirected) {
        Write-Host "Installed. To set it up, run:`n`n  & '$connect' init"
        return
    }
    & $connect installed
}

# Have the user's shells find programs in $dir, from the next one on and in
# this one.
function Add-ToPath($dir) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    try {
        # Names such as %USERPROFILE% stay as the user has them.
        $path = $key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        $dirs = @($path -split ';' | Where-Object { $_ })
        if ($dirs -notcontains $dir) {
            $key.SetValue('Path', ((@($dir) + $dirs) -join ';'), 'ExpandString')
            # This tells running programs, such as the desktop, to read it again.
            [Environment]::SetEnvironmentVariable('GAGE_INSTALLED', $null, 'User')
        }
    } finally {
        $key.Close()
    }
    if (($env:Path -split ';') -notcontains $dir) { $env:Path = "$dir;$env:Path" }
}

Install-GageConnect
