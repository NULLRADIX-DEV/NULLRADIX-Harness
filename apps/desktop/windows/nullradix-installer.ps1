# The installer's work on NULLRADIX_BIN_DIR: its own programs, their processes and the user PATH.
# The hooks pass only the mode; tests point PathKey at a registry key of their own.
param(
    [Parameter(Mandatory = $true)][ValidateSet('install', 'update', 'runs', 'servers', 'uninstall', 'path-add', 'path-remove')][string]$Mode,
    [string]$PathKey = 'Environment'
)

$ErrorActionPreference = 'Stop'
$dir = $env:NULLRADIX_BIN_DIR
if (-not $dir) {
    [Console]::Error.WriteLine('NULLRADIX_BIN_DIR is not set')
    # below zero like any failed step: a count of 1 would read as one running session
    exit -1
}
$dir = $dir.TrimEnd([char]92)
# marks renamed program files; the next update deletes the ones no process holds
$aside = '.nullradix-old'
# only our two programs at the top of the folder, also when moved aside for a run
$own = '^nullradix(-desktop)?\.exe(\.nullradix-old-\d+)?$'

function Get-OwnProcesses {
    Get-CimInstance Win32_Process | Where-Object {
        $_.ProcessId -ne $PID -and $_.ExecutablePath -and
        (Split-Path -Parent $_.ExecutablePath) -ieq $dir -and
        (Split-Path -Leaf $_.ExecutablePath) -match $own
    }
}

function Test-Run($process) {
    $process.CommandLine -match '\s(run-supervisor|run-reaper)(\s|$)'
}

function Test-Server($process) {
    if (Test-Run $process) { return $false }
    $process.Name -ieq 'nullradix-desktop.exe' -or $process.CommandLine -match '\sserve(\s|$)'
}

function Stop-Daemon {
    # only a daemon of this folder, named by its process; one of another install stays
    foreach ($daemon in @(Get-OwnProcesses | Where-Object { $_.CommandLine -match '\sserve(\s|$)' })) {
        # the daemon ends its requests and keeps its runs; a force-stop comes only after
        & $daemon.ExecutablePath stop --pid $daemon.ProcessId | Out-Null
        if ($LASTEXITCODE -ne 0) {
            [Console]::Error.WriteLine("nullradix stop --pid $($daemon.ProcessId) failed with $LASTEXITCODE; the daemon is ended instead")
        }
    }
}

function Stop-Matching([scriptblock]$filter) {
    # several rounds: a hook or a terminal may start `nullradix` again meanwhile
    for ($round = 0; $round -lt 10; $round++) {
        $running = @(Get-OwnProcesses | Where-Object $filter)
        if ($running.Count -eq 0) { return }
        foreach ($process in $running) {
            # one ended meanwhile is no failure
            $live = Get-Process -Id $process.ProcessId -ErrorAction Ignore
            if ($live) { Stop-Process -InputObject $live -Force }
        }
        Start-Sleep -Milliseconds 300
    }
    throw 'processes of NULLRADIX kept starting again'
}

function Get-OwnFiles {
    Get-ChildItem -LiteralPath $dir -Force -File | Where-Object { $_.Name -match $own }
}

function Move-LockedFiles {
    Get-OwnFiles | Where-Object { $_.Name -notlike "*$aside*" } | ForEach-Object {
        $file = $_
        try {
            [IO.File]::Open($file.FullName, 'Open', 'ReadWrite', 'None').Close()
        } catch [IO.IOException] {
            $newName = $file.Name + $aside + '-' + [DateTime]::Now.Ticks
            Rename-Item -LiteralPath $file.FullName -NewName $newName
        }
    }
}

function Remove-AsideFiles {
    Get-OwnFiles | Where-Object { $_.Name -like "*$aside*" } | ForEach-Object {
        $file = $_
        try {
            Remove-Item -LiteralPath $file.FullName -Force
        } catch [IO.IOException] {
            # a run still uses it; the next update tries again
        } catch [UnauthorizedAccessException] {
            # the same, reported as a refused delete
        }
    }
}

function Remove-OldWeb {
    $web = Join-Path $dir 'web'
    # only the web build of an earlier install, next to its app
    if ((Test-Path -LiteralPath (Join-Path $dir 'nullradix-desktop.exe')) -and
        (Test-Path -LiteralPath (Join-Path $web 'index.html'))) {
        Remove-Item -LiteralPath $web -Recurse -Force
    }
}

function Set-UserPath([bool]$add) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($PathKey, $true)
    try {
        $path = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $items = @($path -split ';' | Where-Object { $_ -ne '' })
        $rest = @($items | Where-Object { $_.TrimEnd([char]92) -ine $dir })
        $present = $rest.Count -ne $items.Count
        if ($add -eq $present) { return }
        $value = if ($add) { ($items + $dir) -join ';' } else { $rest -join ';' }
        # ExpandString keeps entries such as %USERPROFILE%\bin working
        $key.SetValue('Path', $value, [Microsoft.Win32.RegistryValueKind]::ExpandString)
    } finally {
        $key.Close()
    }
    if ($PathKey -eq 'Environment') {
        # clearing a missing variable tells new terminals the environment changed
        [Environment]::SetEnvironmentVariable('NULLRADIX_PATH_REFRESH', $null, 'User')
    }
}

try {
    switch ($Mode) {
        # the exit code is the number of running run supervisors
        'runs' {
            exit @(Get-OwnProcesses | Where-Object { Test-Run $_ }).Count
        }
        # the exit code is the number of processes an update ends
        'servers' {
            exit @(Get-OwnProcesses | Where-Object { Test-Server $_ }).Count
        }
        # runs go on from their renamed program files
        'update' {
            Stop-Daemon
            Stop-Matching { Test-Server $_ }
            Remove-AsideFiles
            Move-LockedFiles
        }
        # like an update, then the old web build goes
        'install' {
            Stop-Daemon
            Stop-Matching { Test-Server $_ }
            Remove-AsideFiles
            Move-LockedFiles
            Remove-OldWeb
        }
        # everything of ours ends, runs included
        'uninstall' {
            Stop-Daemon
            Stop-Matching { $true }
            Move-LockedFiles
            Remove-AsideFiles
        }
        'path-add' { Set-UserPath $true }
        'path-remove' { Set-UserPath $false }
    }
    exit 0
} catch {
    [Console]::Error.WriteLine("NULLRADIX installer step $Mode failed: $_")
    # counts use their exit code; a failure there reads as below zero
    if ($Mode -eq 'runs' -or $Mode -eq 'servers') { exit -1 }
    exit 1
}
