# A real install of the latest release, an update to this build through its pages and an uninstall.
param([Parameter(Mandatory = $true)][string]$Setup)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$dir = Join-Path $env:LOCALAPPDATA 'NULLRADIX'
$data = Join-Path $dir 'data'
$app = Join-Path $dir 'nullradix-desktop.exe'
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\NULLRADIX'
$lines = [Collections.Generic.List[string]]::new()

function Write-Report([string]$text) {
    $lines.Add($text)
    Write-Host $text
}

function Publish-Report {
    if ($env:GITHUB_STEP_SUMMARY) { ($lines -join "`n") + "`n" | Add-Content -LiteralPath $env:GITHUB_STEP_SUMMARY }
}

function Assert-True([bool]$holds, [string]$what) {
    if (-not $holds) {
        Write-Report "- FAILED: $what"
        Publish-Report
        exit 1
    }
    Write-Report "- ok: $what"
}

function Get-OwnProcesses {
    @(Get-CimInstance Win32_Process | Where-Object {
        $_.ExecutablePath -and (Split-Path -Parent $_.ExecutablePath) -ieq $dir
    })
}

function Test-PathEntry {
    $path = [string](Get-Item 'HKCU:\Environment').GetValue('Path', '', 'DoNotExpandEnvironmentNames')
    @($path -split ';' | Where-Object { $_.TrimEnd('\') -ieq $dir }).Count -eq 1
}

function Wait-Until([scriptblock]$condition, [int]$seconds, [string]$what) {
    $deadline = (Get-Date).AddSeconds($seconds)
    while (-not (& $condition)) {
        if ((Get-Date) -gt $deadline) { Assert-True $false "$what within $seconds s" }
        Start-Sleep -Milliseconds 500
    }
}

function Get-Daemon {
    @(Get-OwnProcesses | Where-Object { $_.CommandLine -match '\sserve(\s|$)' })
}

# the daemon's pid once the app runs and `nullradix status` answers
function Start-App {
    Start-Process -FilePath $app -ArgumentList '--hidden'
    Wait-Until {
        (Get-Daemon).Count -eq 1 -and $(& (Join-Path $dir 'nullradix.exe') status *> $null; $LASTEXITCODE -eq 0)
    } 120 'the app starts its daemon'
    Write-Report '- ok: the app runs and its daemon answers `nullradix status`'
    (Get-Daemon)[0].ProcessId
}

# the NTFS file id; a file deleted and written again gets a new one, unlike its creation time
function Get-FileId([string]$path) {
    $line = fsutil file queryfileid $path
    if ($LASTEXITCODE -ne 0) { Assert-True $false "fsutil reads the file id of $path" }
    [string]$line
}

function Get-Texts($window) {
    $all = $window.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)
    (@($all | ForEach-Object { $_.Current.Name }) + $window.Current.Name) -join ' | '
}

Add-Type -Namespace Native -Name Win -MemberDefinition @'
[DllImport("user32.dll")] public static extern IntPtr GetParent(IntPtr window);
[DllImport("user32.dll")] public static extern int GetDlgCtrlID(IntPtr window);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
'@

# posts the click and returns at once; an invoke would wait while the click shows a modal box
function Invoke-Button($window, [string]$name) {
    $condition = [Windows.Automation.AndCondition]::new(
        [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Button),
        [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $name))
    $button = $window.FindFirst([Windows.Automation.TreeScope]::Descendants, $condition)
    if (-not $button -or -not $button.Current.IsEnabled) { return $false }
    $handle = [IntPtr]$button.Current.NativeWindowHandle
    $command = 0x0111
    [Native.Win]::PostMessage([Native.Win]::GetParent($handle), $command, [IntPtr][Native.Win]::GetDlgCtrlID($handle), $handle)
}

# clicks through the pages like a person and notes where the leave hook speaks
function Update-ThroughPages {
    $installer = Start-Process -FilePath $Setup -PassThru
    $byProcess = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ProcessIdProperty, $installer.Id)
    $root = [Windows.Automation.AutomationElement]::RootElement
    $left = $false
    $hint = $null
    $seen = ''
    $deadline = (Get-Date).AddSeconds(300)
    while (-not $installer.HasExited) {
        $windows = @($root.FindAll([Windows.Automation.TreeScope]::Children, $byProcess) | ForEach-Object {
            [pscustomobject]@{ Element = $_; Texts = Get-Texts $_ }
        })
        $shown = @($windows | ForEach-Object { $_.Texts }) -join ' || '
        if ($shown -ne $seen) {
            $seen = $shown
            Write-Host "  page: $shown"
        }
        if ((Get-Date) -gt $deadline) {
            Stop-Process -Id $installer.Id -Force
            Assert-True $false "the update finishes within 300 s (last page: $seen)"
        }
        foreach ($window in $windows) {
            if ($window.Texts -match 'Uninstall before installing|already installed') {
                Assert-True $false 'no page offers to uninstall first'
            }
        }
        $box = $windows | Where-Object { $_.Texts -match 'closes for the update' } | Select-Object -First 1
        if ($box) {
            # the box is owned by the installer window; its Welcome page still shows beside it
            $hint = if ($left -and $box.Texts -match 'Welcome to') { 'when the Welcome page was left' } else { 'elsewhere' }
            Invoke-Button $box.Element 'OK' | Out-Null
        } else {
            foreach ($window in $windows) {
                if (-not $left -and $window.Texts -match 'Welcome to') {
                    $left = Invoke-Button $window.Element 'Next >'
                } elseif ($left) {
                    foreach ($name in 'Install', 'Next >', 'Finish') {
                        if (Invoke-Button $window.Element $name) { break }
                    }
                }
            }
        }
        Start-Sleep -Milliseconds 700
    }
    Assert-True ($installer.ExitCode -eq 0) "the update ends with 0 (got $($installer.ExitCode))"
    Assert-True ($hint -eq 'when the Welcome page was left') "the leave hook asked to close NULLRADIX $hint"
    Write-Report '- ok: no page offered to uninstall first'
}

Write-Report '### Install, update and uninstall on windows-latest'
Write-Report ''
$release = Join-Path $env:RUNNER_TEMP 'release'
New-Item -ItemType Directory -Force -Path $release | Out-Null
gh release download --repo $env:GITHUB_REPOSITORY --pattern '*_x64-setup.exe' --pattern 'SHA256SUMS' --dir $release --clobber
$released = Get-ChildItem -LiteralPath $release -Filter '*_x64-setup.exe' | Select-Object -First 1
$sum = (Get-FileHash -Algorithm SHA256 -LiteralPath $released.FullName).Hash.ToLower()
$listed = Select-String -LiteralPath (Join-Path $release 'SHA256SUMS') -SimpleMatch $released.Name | Select-Object -First 1
Write-Report "1. Install the latest release, $($released.Name), with /S"
Assert-True ($listed -and $listed.Line.ToLower().StartsWith($sum)) 'its SHA-256 matches SHA256SUMS of the release'
$first = Start-Process -FilePath $released.FullName -ArgumentList '/S' -Wait -PassThru
Assert-True ($first.ExitCode -eq 0) "the installer ends with 0 (got $($first.ExitCode))"
Assert-True (Test-Path -LiteralPath $app) "nullradix-desktop.exe $((Get-Item $app).VersionInfo.ProductVersion) is installed"
$daemon = Start-App
New-Item -ItemType Directory -Force -Path $data | Out-Null
Set-Content -LiteralPath (Join-Path $data 'install-run.txt') -Value 'kept'
$born = Get-FileId $app

Write-Report "2. Update to this build, $(Split-Path -Leaf $Setup), through its pages while the app runs"
Update-ThroughPages
Assert-True ((Get-FileId $app) -eq $born) 'the app file keeps its file id: written over in place, not uninstalled and installed anew'
Assert-True (Test-Path -LiteralPath (Join-Path $data 'install-run.txt')) 'the data folder keeps its files'
Assert-True ((Get-ItemProperty $uninstallKey).UninstallString -and -not (Get-ItemProperty $uninstallKey).NullradixUninstallString) 'the uninstall entry is back in place'
Assert-True (Test-PathEntry) 'the user PATH names the install folder once'
Assert-True (-not (Get-Process -Id $daemon -ErrorAction Ignore)) 'the daemon of the old version was stopped'
Start-App | Out-Null

Write-Report '3. Uninstall with /S while the app runs'
$uninstall = Start-Process -FilePath (Join-Path $dir 'uninstall.exe') -ArgumentList '/S' -Wait -PassThru
Assert-True ($uninstall.ExitCode -eq 0) "the uninstaller ends with 0 (got $($uninstall.ExitCode))"
Wait-Until { @(Get-Process -Name 'Un_*' -ErrorAction Ignore).Count -eq 0 } 120 'the uninstaller copy in TEMP ends'
Assert-True ((Get-OwnProcesses).Count -eq 0) 'no process of NULLRADIX is left'
$left = @(Get-ChildItem -LiteralPath $dir -Force | ForEach-Object { $_.Name } | Sort-Object)
Assert-True (@($left | Where-Object { $_ -notin 'data', 'cache' }).Count -eq 0) "only the data and cache folders stay in the install folder ($($left -join ', '))"
Assert-True (Test-Path -LiteralPath (Join-Path $data 'install-run.txt')) 'the data folder remains'
Assert-True (-not (Test-PathEntry)) 'the user PATH no longer names the install folder'
Assert-True (-not (Test-Path $uninstallKey)) 'the uninstall entry is gone'
Assert-True (-not (Test-Path 'HKCU:\Software\Classes\nullradix')) 'nullradix:// links are no longer registered'
Publish-Report
