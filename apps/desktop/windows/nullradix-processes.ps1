# Processes of the install folder in NULLRADIX_BIN_DIR; a running one locks its program file.
param([Parameter(Mandatory = $true)][ValidateSet('install', 'update', 'runs', 'servers', 'uninstall')][string]$Mode)

$ErrorActionPreference = 'SilentlyContinue'
$dir = $env:NULLRADIX_BIN_DIR
if (-not $dir) { exit 0 }
$dir = $dir.TrimEnd([char]92)
$prefix = $dir + [char]92
# marks renamed files; the next update deletes the ones no process holds
$aside = '.nullradix-old'

function Get-InstallProcesses {
    Get-CimInstance Win32_Process | Where-Object {
        $_.ProcessId -ne $PID -and $_.ExecutablePath -and
        $_.ExecutablePath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) -and
        # the installer starts the old uninstaller from the folder itself
        -not $_.ExecutablePath.EndsWith('uninstall.exe', [StringComparison]::OrdinalIgnoreCase)
    }
}

function Test-Run($process) {
    $process.CommandLine -match '\s(run-supervisor|run-reaper)(\s|$)'
}

function Test-Server($process) {
    if (Test-Run $process) { return $false }
    $process.Name -ieq 'nullradix-desktop.exe' -or $process.CommandLine -match '\sserve(\s|$)'
}

function Stop-Matching([scriptblock]$filter) {
    # several rounds: a hook or a terminal may start `nullradix` again meanwhile
    for ($round = 0; $round -lt 10; $round++) {
        $running = @(Get-InstallProcesses | Where-Object $filter)
        if ($running.Count -eq 0) { return }
        $running | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
        Start-Sleep -Milliseconds 300
    }
}

function Move-LockedFiles {
    Get-ChildItem -LiteralPath $dir -Recurse -Force -File -Include '*.exe', '*.dll' |
        Where-Object { $_.Name -notlike "*$aside*" -and $_.Name -ine 'uninstall.exe' } |
        ForEach-Object {
            $file = $_
            try {
                [IO.File]::Open($file.FullName, 'Open', 'ReadWrite', 'None').Close()
            } catch {
                $newName = $file.Name + $aside + '-' + [DateTime]::Now.Ticks
                Rename-Item -LiteralPath $file.FullName -NewName $newName -Force
            }
        }
}

function Remove-AsideFiles {
    Get-ChildItem -LiteralPath $dir -Recurse -Force -File -Filter "*$aside*" |
        ForEach-Object { Remove-Item -LiteralPath $_.FullName -Force }
}

switch ($Mode) {
    # the exit code is the number of running run supervisors
    'runs' {
        exit @(Get-InstallProcesses | Where-Object { Test-Run $_ }).Count
    }
    # the exit code is the number of processes an update ends
    'servers' {
        exit @(Get-InstallProcesses | Where-Object { Test-Server $_ }).Count
    }
    # runs go on from their renamed program files
    'update' {
        Stop-Matching { Test-Server $_ }
        Remove-AsideFiles
        Move-LockedFiles
        exit 0
    }
    # like an update, then the old web build goes
    'install' {
        Stop-Matching { Test-Server $_ }
        Remove-AsideFiles
        Move-LockedFiles
        # file names of the web build change with every build
        Remove-Item -LiteralPath (Join-Path $dir 'web') -Recurse -Force
        exit 0
    }
    # everything from the folder ends, runs included
    'uninstall' {
        Stop-Matching { $true }
        Move-LockedFiles
        Remove-AsideFiles
        exit 0
    }
}
