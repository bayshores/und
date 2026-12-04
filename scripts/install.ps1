# Installs the `und` program on Windows.
#
#   irm https://raw.githubusercontent.com/bayshores/und/main/scripts/install.ps1 | iex
#
# It downloads the newest release, checks the file against the release's
# list of checksums, and puts it at
# %LOCALAPPDATA%\Programs\und\und.exe. It adds that folder to the PATH of
# your user account, so a new terminal finds `und`. Nothing else is
# changed, and no administrator rights are needed.
#
# To choose something else, set these before the command:
#   $env:UND_VERSION      a version like 0.1.0 (default: the newest release)
#   $env:UND_INSTALL_DIR  the folder to put und.exe in

# Everything runs inside one block, so that the settings below do not
# stay behind in the terminal the command was pasted into.
& {
    $ErrorActionPreference = "Stop"
    # Without this, the download draws a progress bar that makes it many
    # times slower in Windows PowerShell 5.1.
    $ProgressPreference = "SilentlyContinue"
    # Older Windows versions do not use TLS 1.2 by themselves, and GitHub
    # accepts nothing older.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    $repo = "bayshores/und"
    $file = "und-cli-windows-x64.exe"
    $legacyFile = "und-x86_64-pc-windows-msvc.exe"

    if (-not [Environment]::Is64BitOperatingSystem) {
        throw "und: there is no ready-made program for 32-bit Windows. Build it from source instead: https://github.com/$repo#build-it"
    }

    $version = $env:UND_VERSION
    if ($version) {
        $version = $version -replace '^v', ''
    } else {
        # The newest release, early versions included.
        $releases = Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases?per_page=1"
        $version = @($releases)[0].tag_name -replace '^v', ''
        if (-not $version) {
            throw "und: could not find out the newest version. Try again, or set `$env:UND_VERSION, for example 0.1.0."
        }
    }

    $folder = $env:UND_INSTALL_DIR
    if (-not $folder) {
        $folder = Join-Path $env:LOCALAPPDATA "Programs\und"
    }
    $base = "https://github.com/$repo/releases/download/v$version"
    $work = Join-Path ([IO.Path]::GetTempPath()) ("und-install-" + [Guid]::NewGuid())
    New-Item -ItemType Directory -Path $work | Out-Null

    try {
        Write-Output "Downloading und $version for Windows..."
        $sums = Join-Path $work "SHA256SUMS"
        Invoke-WebRequest -Uri "$base/SHA256SUMS" -OutFile $sums -UseBasicParsing

        # Newer releases use plain `und-cli-*` names; older releases used target triples.
        $sumsByName = @{}
        foreach ($line in Get-Content $sums) {
            if ([string]::IsNullOrWhiteSpace($line)) { continue }
            $parts = $line.Trim() -split '\s+', 2
            if ($parts.Count -eq 2) {
                $sumsByName[$parts[1].TrimStart('*')] = $parts[0]
            }
        }
        if ($sumsByName.ContainsKey($file)) {
            $expected = $sumsByName[$file]
        } elseif ($sumsByName.ContainsKey($legacyFile)) {
            $file = $legacyFile
            $expected = $sumsByName[$legacyFile]
        } else {
            throw "und: release v$version has no checksum for $file. Nothing was installed."
        }

        $download = Join-Path $work $file
        Invoke-WebRequest -Uri "$base/$file" -OutFile $download -UseBasicParsing

        # The file is only installed if its checksum is the one in the
        # release's list. This stops a broken download from ever being run.
        $found = (Get-FileHash -Path $download -Algorithm SHA256).Hash
        if (-not $expected -or $found -ne $expected) {
            throw "und: the downloaded file does not match the release's checksum. Nothing was installed."
        }

        New-Item -ItemType Directory -Path $folder -Force | Out-Null
        $program = Join-Path $folder "und.exe"
        Move-Item -Path $download -Destination $program -Force
        Write-Output "Installed: $program"
    } finally {
        Remove-Item -Path $work -Recurse -Force -ErrorAction SilentlyContinue
    }

    # A new terminal finds `und` once its folder is in the PATH of the user.
    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $inPath = @($userPath -split ';') | Where-Object { $_.TrimEnd('\') -eq $folder.TrimEnd('\') }
    if (-not $inPath) {
        $newPath = if ($userPath) { "$userPath;$folder" } else { $folder }
        [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
        Write-Output "Added $folder to the PATH of your user account."
        Write-Output "Open a new terminal, then try it: und scan my-project"
    } else {
        Write-Output "Try it: und scan my-project"
    }
}
