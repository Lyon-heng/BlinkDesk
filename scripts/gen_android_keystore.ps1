$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$AndroidDir = Join-Path $Root "android-client"
$KeystorePath = Join-Path $AndroidDir "release-keystore.jks"
$PropsPath = Join-Path $AndroidDir "keystore.properties"

$StorePass = $env:ANDROID_KEYSTORE_PASSWORD
if ([string]::IsNullOrWhiteSpace($StorePass)) {
    $sec = Read-Host "Enter PKCS12 release keystore password" -AsSecureString
    $ptr = [System.Runtime.InteropServices.Marshal]::SecureStringToBSTR($sec)
    try {
        $StorePass = [System.Runtime.InteropServices.Marshal]::PtrToStringBSTR($ptr)
    } finally {
        [System.Runtime.InteropServices.Marshal]::ZeroFreeBSTR($ptr)
    }
}
if ([string]::IsNullOrWhiteSpace($StorePass)) {
    throw "ANDROID_KEYSTORE_PASSWORD or interactive password is required"
}

$Keytool = "C:\Tools\jdk-17.0.21.1+2\bin\keytool.exe"
if (-not (Test-Path $Keytool)) { $Keytool = "keytool" }

if (-not (Test-Path $KeystorePath)) {
    & $Keytool -genkeypair -v `
        -storetype PKCS12 `
        -keystore $KeystorePath `
        -alias "remotepc" `
        -keyalg RSA -keysize 3072 -validity 3650 `
        -storepass $StorePass `
        -keypass $StorePass `
        -dname "CN=Agile Capsule, O=Agile Capsule, L=Shanghai, C=CN"
}

$propsContent = @"
storeFile=release-keystore.jks
storePassword=$StorePass
keyAlias=remotepc
keyPassword=$StorePass
"@ -replace "`r`n", "`n"
[System.IO.File]::WriteAllText($PropsPath, $propsContent, [System.Text.UTF8Encoding]::new($false))

Write-Host "[OK] RSA-3072 PKCS12 keystore & local keystore.properties configured at $AndroidDir"
