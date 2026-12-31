<#
  Builds Etherlark on a Windows PC. Start it through build-all.cmd, build-windows.cmd or
  build-android.cmd in the root of the repository; they pass their options on to this script.

  By default it first updates this folder to the latest master from GitHub. The results go to out\ :
    etherlark.exe                the Windows app (the one before it is kept as etherlark-prev.exe)
    Etherlark-foss-debug.apk     the Android app
    *.version                    beside each: the commit it was built from, and when
    build.log                    everything the last run printed

  Options:
    -Ref origin/claude/xyz   build a branch or commit instead of master
    -NoUpdate                build the files as they are now, without contacting GitHub
    -Test                    also run the unit tests
    -NoInstall               Windows: build only, leave out\etherlark.exe alone
    -Run                     Windows: start the new etherlark.exe afterwards
    -Install                 Android: install the app on the connected phone (USB or wireless adb)
    -Esp32                   also update and build the ESP32 projects in the folders beside this one

  Needed on the PC, in the same places on every PC:
    Rust (rustup) with the targets x86_64-pc-windows-gnu and aarch64-linux-android
    WinLibs MinGW-w64 (winget install BrechtSanders.WinLibs.POSIX.UCRT)
    Android Studio, for its Java, and the Android SDK and NDK in %LOCALAPPDATA%\Android\Sdk
    MkDocs with the Material theme in rfa-tools\mkdocs beside this repository, for the app's manual
    PlatformIO in %USERPROFILE%\.platformio (only for -Esp32)
#>
[CmdletBinding()]      # stops at an option it does not know, instead of ignoring it
param(
    [ValidateSet("All", "Windows", "Android")]
    [string]$Target = "All",
    [string]$Ref = "origin/master",
    [switch]$NoUpdate,
    [switch]$Test,
    [switch]$NoInstall,
    [switch]$Run,
    [switch]$Install,
    [switch]$Esp32
)
$ErrorActionPreference = "Stop"

# All steps are in this one file on purpose. PowerShell reads a script completely before running it,
# so the update below may replace this file, or check out a commit that doesn't have it yet.
$root = Split-Path $PSScriptRoot      # the repository
$beside = Split-Path $root            # the folder that holds the repository, rfa-tools and the ESP32 projects
$out = Join-Path $root "out"
$sdk = Join-Path $env:LOCALAPPDATA "Android\Sdk"
$log = Join-Path $out "build.log"
New-Item -ItemType Directory -Force $out | Out-Null
Set-Content $log "Started $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss') on $env:COMPUTERNAME"

# Prints a line on the screen and in the log.
function Say([string]$Text, [string]$Color = "Gray") {
    Write-Host $Text -ForegroundColor $Color
    Add-Content $log $Text
}

# Runs a command line in $Folder with its output on the screen and in the log, and stops if it fails.
# It goes through cmd because PowerShell 5 turns redirected error output into errors, and git, cargo
# and gradle all print ordinary progress there.
function Invoke-Step([string]$Command, [string]$Folder = $root) {
    Say "== $Command" "Cyan"
    Push-Location $Folder
    try {
        cmd /d /s /c "$Command 2>&1" | ForEach-Object { Say $_ }
        if ($LASTEXITCODE) { throw "failed (exit code $LASTEXITCODE): $Command" }
    } finally {
        Pop-Location
    }
}

# The commit that is checked out now; "+changes" when tracked files differ from it.
function Get-Commit {
    $commit = (git -C $root rev-parse --short HEAD).Trim()
    if (git -C $root status --porcelain --untracked-files=no) { $commit += "+changes" }
    $commit
}

function Write-Version([string]$Name, [string]$Commit) {
    Set-Content (Join-Path $out $Name) "$Commit $(Get-Date -Format 'yyyy-MM-dd HH:mm')"
}

function Update-Source {
    Invoke-Step "git fetch --prune origin"
    if ($Ref -eq "origin/master") {
        Invoke-Step "git checkout master"
        Invoke-Step "git merge --ff-only origin/master"
    } else {
        Invoke-Step "git checkout --detach `"$Ref`""
    }
    Invoke-Step "git submodule update --init --recursive"
}

function Build-Windows {
    # MSVC can't build libhackrf (it needs pthreads), so the C and C++ parts use the gcc from WinLibs
    $winlibs = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Directory -Filter "BrechtSanders.WinLibs*" -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $winlibs) { throw "WinLibs MinGW not found (winget install BrechtSanders.WinLibs.POSIX.UCRT)" }
    $env:PATH = (Join-Path $winlibs.FullName "mingw64\bin") + ";$env:USERPROFILE\.cargo\bin;$env:PATH"
    $env:CC_x86_64_pc_windows_gnu = "gcc"
    $env:CXX_x86_64_pc_windows_gnu = "g++"
    $env:AR_x86_64_pc_windows_gnu = "ar"
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = "gcc"

    $commit = Get-Commit
    $crate = Join-Path $root "windows"
    Invoke-Step "cargo build --release --target x86_64-pc-windows-gnu" $crate
    if ($Test) { Invoke-Step "cargo test --release --target x86_64-pc-windows-gnu" $crate }
    $exe = Join-Path $crate "target\x86_64-pc-windows-gnu\release\etherlark.exe"
    if ($NoInstall) { Say "Built $exe ($commit), not installed" "Green"; return }

    # Close the Etherlark that runs from out\, so its exe can be replaced (it saves its settings on close)
    $installed = Join-Path $out "etherlark.exe"
    $running = @(Get-Process etherlark -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $installed })
    foreach ($p in $running) {
        Say "== Closing the running Etherlark" "Cyan"
        [void]$p.CloseMainWindow()
        if (-not $p.WaitForExit(10000)) { $p.Kill(); $p.WaitForExit() }
    }
    if (Test-Path $installed) { Copy-Item $installed (Join-Path $out "etherlark-prev.exe") -Force }
    Copy-Item $exe $installed -Force
    Write-Version "etherlark.version" $commit
    Say "Windows app: $installed ($commit)" "Green"
    if ($Run) { Start-Process $installed -WorkingDirectory $out }
}

function Build-Android {
    $env:JAVA_HOME = Join-Path $env:ProgramFiles "Android\Android Studio\jbr"
    if (-not (Test-Path "$env:JAVA_HOME\bin\java.exe")) { throw "Android Studio's Java not found at $env:JAVA_HOME" }
    $env:ANDROID_HOME = $sdk
    $mkdocs = Join-Path $beside "rfa-tools\mkdocs"
    if (-not (Test-Path "$mkdocs\Scripts\mkdocs.exe")) {
        throw "MkDocs not found. Install it with: py -m venv `"$mkdocs`" and then `"$mkdocs\Scripts\pip`" install mkdocs-material"
    }
    $env:PATH = "$mkdocs\Scripts;$env:JAVA_HOME\bin;$env:USERPROFILE\.cargo\bin;$env:PATH"

    $commit = Get-Commit
    $tasks = ":app:assembleFossDebug"
    if ($Test) { $tasks += " :app:testFossDebugUnitTest" }
    Invoke-Step ".\gradlew.bat --no-daemon --console=plain $tasks"
    $apk = Join-Path $out "Etherlark-foss-debug.apk"
    Copy-Item (Join-Path $root "app\build\outputs\apk\foss\debug\app-foss-debug.apk") $apk -Force
    Write-Version "Etherlark-foss-debug.version" $commit
    Say "Android app: $apk ($commit)" "Green"
    if ($Install) {
        $adb = Join-Path $sdk "platform-tools\adb.exe"
        Invoke-Step "`"$adb`" devices"
        Invoke-Step "`"$adb`" install -r `"$apk`""
    }
}

function Build-Esp32([string]$Name) {
    $folder = Join-Path $beside $Name
    if (-not $NoUpdate) { Invoke-Step "git pull --ff-only" $folder }
    Invoke-Step "`"$env:USERPROFILE\.platformio\penv\Scripts\pio.exe`" run" $folder
}

# Runs one part of the build. A part that fails is noted, and the others are still built.
$failed = @()
function Invoke-Part([string]$Name, [scriptblock]$Body) {
    Say ""
    Say "==== $Name" "Cyan"
    try { & $Body } catch {
        Say "$Name $_" "Red"
        $script:failed += $Name
    }
}

if (-not $NoUpdate) { Invoke-Part "Update" { Update-Source } }
if (-not $failed) {      # never build old source as if it were new
    if ($Target -ne "Android") { Invoke-Part "Windows app" { Build-Windows } }
    if ($Target -ne "Windows") { Invoke-Part "Android app" { Build-Android } }
}
if ($Esp32) {
    foreach ($name in "esp32-adf4351-lab", "esp32-ad9833-siggen") { Invoke-Part $name { Build-Esp32 $name } }
}
Say ""
if ($failed) {
    Say "==== FAILED: $($failed -join ', ') (details in $log)" "Red"
    exit 1
}
Say "==== ALL OK" "Green"
exit 0
