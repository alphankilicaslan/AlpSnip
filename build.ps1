param([string]$Version = "")
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
if ($Version) {
    $c = Get-Content Cargo.toml -Raw -Encoding UTF8
    $c = ([regex]'(?m)^version = "[^"]+"').Replace($c, "version = `"$Version`"", 1)  # yalnizca [package] surumu
    [IO.File]::WriteAllText("$PSScriptRoot\Cargo.toml", $c, (New-Object Text.UTF8Encoding($false)))
    Write-Host "Surum: $Version"
}
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "cargo build basarisiz" }
Copy-Item "$PSScriptRoot\target\release\alpsnip.exe" "$PSScriptRoot\AlpSnip.exe" -Force
Write-Host "Hazir: $PSScriptRoot\AlpSnip.exe"
