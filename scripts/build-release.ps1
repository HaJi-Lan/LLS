$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$target = Join-Path $root 'target/release/LLS.exe'
$destination = Join-Path $root 'LLS.exe'

Push-Location -LiteralPath $root
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) {
        throw 'LLS Release build failed'
    }

    if (-not (Test-Path -LiteralPath $target -PathType Leaf)) {
        throw "Release executable was not found at $target"
    }

    Copy-Item -LiteralPath $target -Destination $destination -Force
    Write-Host "Release executable copied to $destination"
    Get-Item -LiteralPath $destination | Select-Object FullName, Length, LastWriteTime
}
finally {
    Pop-Location
}
