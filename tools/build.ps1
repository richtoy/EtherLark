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
    -Release                 make the files for a release on GitHub instead, in out\release\ : a zip with
                             the Windows app, the Android app as release build, and their SHA-256
                             (build-release.cmd does this). Leaves the apps in out\ alone.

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
    [switch]$Esp32,
    [switch]$Release
)
$ErrorActionPreference = "Stop"

# All steps are in this one file on purpose. PowerShell reads a script completely before running it,
# so the update below may replace this file, or check out a commit that doesn't have it yet.
$root = Split-Path $PSScriptRoot      # the repository
$beside = Split-Path $root            # the folder that holds the repository, rfa-tools and the ESP32 projects
$out = Join-Path $root "out"
$sdk = Join-Path $env:LOCALAPPDATA "Android\Sdk"
$releaseOut = Join-Path $out "release"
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

# Puts the compilers for the Windows app on the PATH of this script.
function Use-WindowsTools {
    # MSVC can't build libhackrf (it needs pthreads), so the C and C++ parts use the gcc from WinLibs
    $winlibs = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Directory -Filter "BrechtSanders.WinLibs*" -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $winlibs) { throw "WinLibs MinGW not found (winget install BrechtSanders.WinLibs.POSIX.UCRT)" }
    $env:PATH = (Join-Path $winlibs.FullName "mingw64\bin") + ";$env:USERPROFILE\.cargo\bin;$env:PATH"
    $env:CC_x86_64_pc_windows_gnu = "gcc"
    $env:CXX_x86_64_pc_windows_gnu = "g++"
    $env:AR_x86_64_pc_windows_gnu = "ar"
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = "gcc"
}

function Build-Windows {
    Use-WindowsTools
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

# Java, the Android SDK, MkDocs and cargo for the Android app.
function Use-AndroidTools {
    $env:JAVA_HOME = Join-Path $env:ProgramFiles "Android\Android Studio\jbr"
    if (-not (Test-Path "$env:JAVA_HOME\bin\java.exe")) { throw "Android Studio's Java not found at $env:JAVA_HOME" }
    $env:ANDROID_HOME = $sdk
    $mkdocs = Join-Path $beside "rfa-tools\mkdocs"
    if (-not (Test-Path "$mkdocs\Scripts\mkdocs.exe")) {
        throw "MkDocs not found. Install it with: py -m venv `"$mkdocs`" and then `"$mkdocs\Scripts\pip`" install mkdocs-material"
    }
    $env:PATH = "$mkdocs\Scripts;$env:JAVA_HOME\bin;$env:USERPROFILE\.cargo\bin;$env:PATH"
}

# Installs an app on the connected phone. A phone that is connected by USB and by wireless debugging at
# once is listed twice, and adb then refuses to choose, so this names one connection: USB if there is one.
function Install-Apk([string]$Apk) {
    $adb = Join-Path $sdk "platform-tools\adb.exe"
    Invoke-Step "`"$adb`" devices"
    # One line per connection: serial number, tab, state. Only the state "device" is ready for use.
    $ready = @(& $adb devices | Where-Object { $_ -match "\tdevice\s*$" } | ForEach-Object { ($_ -split "\t")[0] })
    # Wireless ones look like adb-SERIAL-xxxxxx._adb-tls-connect._tcp or 192.168.1.20:5555
    $usb = @($ready | Where-Object { $_ -notmatch "\._adb|:\d+$" })
    if ($usb.Count) { $ready = $usb }
    if (-not $ready.Count) { throw "no phone is ready: connect it, unlock it and allow USB debugging" }
    if ($ready.Count -gt 1) { throw "more than one phone is connected, leave only one: $($ready -join ', ')" }
    Invoke-Step "`"$adb`" -s `"$($ready[0])`" install -r `"$Apk`""
}

function Build-Android {
    Use-AndroidTools
    $commit = Get-Commit
    $tasks = ":app:assembleFossDebug"
    if ($Test) { $tasks += " :app:testFossDebugUnitTest" }
    Invoke-Step ".\gradlew.bat --no-daemon --console=plain $tasks"
    $apk = Join-Path $out "Etherlark-foss-debug.apk"
    Copy-Item (Join-Path $root "app\build\outputs\apk\foss\debug\app-foss-debug.apk") $apk -Force
    Write-Version "Etherlark-foss-debug.version" $commit
    Say "Android app: $apk ($commit)" "Green"
    if ($Install) { Install-Apk $apk }
}

function Build-Esp32([string]$Name) {
    $folder = Join-Path $beside $Name
    if (-not $NoUpdate) { Invoke-Step "git pull --ff-only" $folder }
    Invoke-Step "`"$env:USERPROFILE\.platformio\penv\Scripts\pio.exe`" run" $folder
}

# The version in the source, such as 1.1. Both apps must have the same one.
function Get-ReleaseVersion {
    $cargo = [regex]::Match((Get-Content (Join-Path $root "windows\Cargo.toml") -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
    $gradle = [regex]::Match((Get-Content (Join-Path $root "app\build.gradle.kts") -Raw), 'versionName = "([^"]+)"').Groups[1].Value
    $version = $cargo -replace '\.0$', ''      # Cargo wants three numbers: 1.1.0 is version 1.1
    if (-not $version -or $version -ne $gradle) { throw "the versions differ: Windows $version, Android $gradle" }
    $version
}

# The commit for a release. A release must match its tag, so changed files are refused.
function Get-ReleaseCommit {
    $commit = Get-Commit
    if ($commit -like "*+changes") { throw "there are changed files in $root, so this would not be the source of the release" }
    $commit
}

# Writes the SHA-256 of a finished file beside it, for the release text.
function Write-Hash([string]$File) {
    $hash = (Get-FileHash $File -Algorithm SHA256).Hash.ToLower()
    Set-Content "$File.sha256" "$hash  $(Split-Path $File -Leaf)"
    Say "$File" "Green"
    Say "  SHA-256 $hash" "Green"
}

function Build-WindowsRelease {
    Use-WindowsTools
    $version = Get-ReleaseVersion
    $commit = Get-ReleaseCommit
    $crate = Join-Path $root "windows"

    # Compilers put the paths of source files into a program, and with them the name of the Windows user.
    # These options replace that folder by ~. They go with a folder of their own (target\publish), since
    # other options would make the everyday build start from nothing each time.
    $env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=~"
    $slashes = $env:USERPROFILE.Replace("\", "/")      # gcc may get either kind of path
    $env:CFLAGS_x86_64_pc_windows_gnu = "-ffile-prefix-map=$env:USERPROFILE=~ -ffile-prefix-map=$slashes=~"
    $env:CXXFLAGS_x86_64_pc_windows_gnu = $env:CFLAGS_x86_64_pc_windows_gnu
    try {
        $build = "--release --locked --target x86_64-pc-windows-gnu --target-dir target\publish"
        Invoke-Step "cargo build $build" $crate
        if ($Test) { Invoke-Step "cargo test $build" $crate }
    } finally {
        # the Android build after this one has options of its own
        Remove-Item Env:CARGO_ENCODED_RUSTFLAGS, Env:CFLAGS_x86_64_pc_windows_gnu, Env:CXXFLAGS_x86_64_pc_windows_gnu
    }

    $name = "Etherlark-$version-windows-x64"
    $folder = Join-Path $releaseOut $name
    if (Test-Path $folder) { Remove-Item $folder -Recurse -Force }
    New-Item -ItemType Directory -Force $folder | Out-Null
    $exe = Join-Path $folder "etherlark.exe"
    Copy-Item (Join-Path $crate "target\publish\x86_64-pc-windows-gnu\release\etherlark.exe") $exe
    $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe))
    if ($text.Replace("/", "\").IndexOf($env:USERPROFILE.Replace("/", "\"), [StringComparison]::OrdinalIgnoreCase) -ge 0) {
        Say "Note: etherlark.exe still contains the folder name $env:USERPROFILE. It works all the same." "Yellow"
    }
    (Get-Content (Join-Path $root "windows\release-readme.txt")) -replace "@VERSION@", $version | Set-Content (Join-Path $folder "README.txt")
    Copy-Item (Join-Path $root "windows\THIRD-PARTY-LICENSES.txt") $folder
    # GPL version 3: the libraries need it, so it applies to the app as a whole
    Copy-Item (Join-Path $root "LICENSES\GPL-3.0.txt") (Join-Path $folder "COPYING.txt")

    $zip = Join-Path $releaseOut "$name.zip"
    Compress-Archive -Path $folder -DestinationPath $zip -Force
    Remove-Item $folder -Recurse -Force
    Say "Windows app $version from commit $commit" "Green"
    Write-Hash $zip
}

function Build-AndroidRelease {
    Use-AndroidTools
    $version = Get-ReleaseVersion
    $commit = Get-ReleaseCommit
    # A release build: smaller and faster than the debug build, and without its remote control over adb
    $tasks = ":app:assembleFossRelease"
    if ($Test) { $tasks += " :app:testFossDebugUnitTest" }
    Invoke-Step ".\gradlew.bat --no-daemon --console=plain $tasks"
    $apk = Join-Path $releaseOut "Etherlark-$version-android.apk"
    Copy-Item (Join-Path $root "app\build\outputs\apk\foss\release\app-foss-release.apk") $apk -Force

    # Android only installs an update that has the same signature as the app on the phone. So every
    # release has to be signed with the same debug.keystore, which means: made on the same PC. Gradle
    # takes it from %ANDROID_SDK_HOME%\.android if that variable is set (Pluto: C:\Android), otherwise
    # from %USERPROFILE%\.android, and makes a new one without asking if there is none.
    $tools = Get-ChildItem (Join-Path $sdk "build-tools") -Directory |
        Where-Object { $_.Name -match '^\d+(\.\d+)+$' } | Sort-Object { [version]$_.Name } | Select-Object -Last 1
    if (-not $tools) { throw "no Android build-tools found in $sdk" }
    Invoke-Step "`"$($tools.FullName)\apksigner.bat`" verify --print-certs `"$apk`""
    Say "Android app $version from commit $commit, signed on $env:COMPUTERNAME" "Green"
    Write-Hash $apk
    if ($Install) { Install-Apk $apk }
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
if ($Release) { New-Item -ItemType Directory -Force $releaseOut | Out-Null }
if ($Release -and -not $failed) {
    if ($Target -ne "Android") { Invoke-Part "Windows release" { Build-WindowsRelease } }
    if ($Target -ne "Windows") { Invoke-Part "Android release" { Build-AndroidRelease } }
} elseif (-not $failed) {      # never build old source as if it were new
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
