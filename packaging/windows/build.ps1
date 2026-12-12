param([string]$Compiler = "ISCC.exe")
$ErrorActionPreference = "Stop"
Push-Location (Join-Path $PSScriptRoot "../..")
try {
    $manifest = cargo metadata --no-deps --format-version 1 --locked | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw "Cargo metadata failed" }
    if (-not ((rustc -vV) -match '^host: x86_64-pc-windows-(msvc|gnu)$')) { throw "Use a Windows x64 Rust toolchain" }
    $target = ((rustc -vV) -match '^host: ')[0].Substring(6)
    cargo build --release --locked --target $target
    if ($LASTEXITCODE -ne 0) { throw "Release build failed" }
    $binary = Join-Path $manifest.target_directory "$target/release/nanovna-desktop.exe"
    $out = (New-Item -ItemType Directory -Force dist).FullName
    & $Compiler "/DStudioVersion=$($manifest.packages[0].version)" "/DStudioBinary=$binary" "/DOutputFolder=$out" (Join-Path $PSScriptRoot studio.iss)
    if ($LASTEXITCODE -ne 0) { throw "Installer build failed" }
} finally { Pop-Location }
