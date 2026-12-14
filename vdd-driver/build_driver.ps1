<#
.SYNOPSIS
Builds the P2P Remote Virtual Display UMDF2/IddCx driver and the vddctl test tool.

Requires Windows SDK + WDK 10.0.26100 and VS 2022 C++ build tools.
Output: vdd-driver\build\P2PVdd.dll, build\vddctl.exe, package\P2PVdd.inf
#>
[CmdletBinding()]
param([switch]$Clean)

$ErrorActionPreference = "Stop"
$Root = $PSScriptRoot

# The repo path contains non-ASCII characters. cl.exe/cmd.exe mix ANSI and OEM
# code pages, so drive the compiler through an ASCII junction instead.
$LinkRoot = Join-Path $env:LOCALAPPDATA "P2PVddBuildLink"
if (Test-Path $LinkRoot) { [System.IO.Directory]::Delete($LinkRoot, $false) }
New-Item -ItemType Junction -Path $LinkRoot -Target $Root | Out-Null

$SrcDir = Join-Path $LinkRoot "src"
$IncDir = Join-Path $LinkRoot "include"
$OutDir = Join-Path $LinkRoot "build"
$PkgDir = Join-Path $LinkRoot "package"

$Vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $Vswhere)) { throw "vswhere.exe not found; install VS 2022 C++ build tools" }
$VsPath = (& $Vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Select-Object -First 1)
if (-not $VsPath) { throw "No VS 2022 installation with the C++ toolset found" }
$VcVars = Join-Path $VsPath "VC\Auxiliary\Build\vcvars64.bat"
if (-not (Test-Path $VcVars)) { throw "vcvars64.bat not found: $VcVars" }

$Kits = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10"
$SdkVer = "10.0.26100.0"
$UmdfVer = "2.25"
$IddVer = "1.2"
foreach ($p in @(
    (Join-Path $Kits "Include\wdf\umdf\$UmdfVer\wdf.h"),
    (Join-Path $Kits "Include\$SdkVer\um\iddcx\$IddVer\IddCx.h"),
    (Join-Path $Kits "Lib\wdf\umdf\x64\$UmdfVer\WdfDriverStubUm.lib"),
    (Join-Path $Kits "Lib\$SdkVer\um\x64\iddcx\$IddVer\iddcxstub.lib")
)) {
    if (-not (Test-Path $p)) { throw "WDK file missing: $p (install WDK $SdkVer)" }
}

if ($Clean -and (Test-Path $OutDir)) { Remove-Item $OutDir -Recurse -Force }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
New-Item -ItemType Directory -Force -Path $PkgDir | Out-Null

$driverInc = @(
    (Join-Path $Kits "Include\wdf\umdf\$UmdfVer"),
    (Join-Path $Kits "Include\$SdkVer\um\iddcx\$IddVer"),
    (Join-Path $Kits "Include\$SdkVer\um"),
    (Join-Path $Kits "Include\$SdkVer\shared"),
    (Join-Path $Kits "Include\$SdkVer\ucrt"),
    $IncDir
) | ForEach-Object { "/I`"$_`"" }

$libPaths = @(
    (Join-Path $Kits "Lib\$SdkVer\um\x64"),
    (Join-Path $Kits "Lib\wdf\umdf\x64\$UmdfVer")
) | ForEach-Object { "/LIBPATH:`"$_`"" }

$defs = @(
    "/DNOMINMAX", "/DWIN32_LEAN_AND_MEAN", "/D_WIN64", "/D_AMD64_", "/DAMD64",
    "/DUMDF_DRIVER", "/DUMDF_VERSION_MAJOR=2", "/DUMDF_VERSION_MINOR=25",
    "/DUMDF_USING_NTSTATUS", "/D_UNICODE", "/DUNICODE",
    "/DIDDCX_VERSION_MAJOR=1", "/DIDDCX_VERSION_MINOR=2",
    "/DIDDCX_MINIMUM_VERSION_REQUIRED=2", "/D_ATL_NO_WIN_SUPPORT"
) -join " "

$objDir = Join-Path $OutDir "obj"
New-Item -ItemType Directory -Force -Path $objDir | Out-Null

$bat = Join-Path $OutDir "build.bat"
$lines = @(
    "@echo off",
    "call `"$VcVars`" >nul",
    "if errorlevel 1 exit /b 1",
    "cl /nologo /c /std:c++17 /EHsc /MD /O2 /W3 /GS- $defs $($driverInc -join ' ') /Fo:`"$objDir\\`" `"$SrcDir\Driver.cpp`" `"$SrcDir\Monitor.cpp`" `"$SrcDir\Edid.cpp`"",
    "if errorlevel 1 exit /b 1",
    "link /nologo /DLL /MACHINE:X64 /OUT:`"$OutDir\P2PVdd.dll`" /OPT:REF /OPT:ICF $($libPaths -join ' ') `"$objDir\Driver.obj`" `"$objDir\Monitor.obj`" `"$objDir\Edid.obj`" `"$(Join-Path $Kits "Lib\wdf\umdf\x64\$UmdfVer\WdfDriverStubUm.lib")`" `"$(Join-Path $Kits "Lib\$SdkVer\um\x64\iddcx\$IddVer\iddcxstub.lib")`" OneCoreUAP.lib avrt.lib d3d11.lib dxgi.lib ntdll.lib advapi32.lib",
    "if errorlevel 1 exit /b 1",
    "cl /nologo /std:c++17 /EHsc /MT /O2 /D_CRT_SECURE_NO_WARNINGS /I`"$IncDir`" /Fe:`"$OutDir\vddctl.exe`" `"$SrcDir\vddctl.cpp`" setupapi.lib user32.lib",
    "if errorlevel 1 exit /b 1",
    "cl /nologo /std:c++17 /EHsc /MT /O2 /D_CRT_SECURE_NO_WARNINGS /Fe:`"$OutDir\vddload.exe`" `"$SrcDir\vddload.cpp`" d3d11.lib dxgi.lib user32.lib",
    "if errorlevel 1 exit /b 1",
    "exit /b 0"
)
Set-Content -Path $bat -Value $lines -Encoding ASCII

Write-Host "[build] compiling UMDF2 IddCx driver..."
& cmd.exe /c "`"$bat`""
if ($LASTEXITCODE -ne 0) { throw "driver build failed (exit $LASTEXITCODE)" }

Copy-Item (Join-Path $OutDir "P2PVdd.dll") (Join-Path $PkgDir "P2PVdd.dll") -Force
Copy-Item (Join-Path $Root "P2PVdd.inf") (Join-Path $PkgDir "P2PVdd.inf") -Force

Write-Host "[build] OK"
Get-ChildItem $OutDir -File | Select-Object Name, Length
