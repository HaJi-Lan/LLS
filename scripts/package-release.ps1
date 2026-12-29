$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
Push-Location -LiteralPath $root
try {
    cargo build --release --locked --target x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw 'LLS Release build failed' }

    $releaseDir = Join-Path $root 'target/x86_64-pc-windows-msvc/release'
    $builtExecutable = Join-Path $releaseDir 'LLS.exe'
    $rootExecutable = Join-Path $root 'LLS.exe'
    if (-not (Test-Path -LiteralPath $builtExecutable -PathType Leaf)) {
        throw "Release executable was not found at $builtExecutable"
    }
    Copy-Item -LiteralPath $builtExecutable -Destination $rootExecutable -Force

    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem

    $package = Join-Path $releaseDir 'LLS-windows-x64.zip'
    $temporaryPackage = Join-Path $releaseDir ("LLS-$([guid]::NewGuid().ToString('N')).zip")
    try {
        $archive = [IO.Compression.ZipFile]::Open($temporaryPackage, [IO.Compression.ZipArchiveMode]::Create)
        try {
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $archive, (Join-Path $releaseDir 'LLS.exe'), 'LLS.exe'
            ) | Out-Null
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $archive, (Join-Path $root 'LICENSE'), 'assets/LLS-LICENSE.txt'
            ) | Out-Null
            $assets = Join-Path $root 'assets'
            foreach ($file in (Get-ChildItem -LiteralPath $assets -Recurse -File -Force)) {
                $entry = $file.FullName.Substring($root.Length + 1).Replace('\', '/')
                [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                    $archive, $file.FullName, $entry
                ) | Out-Null
            }
        } finally {
            $archive.Dispose()
        }
        Move-Item -LiteralPath $temporaryPackage -Destination $package -Force
    } finally {
        if (Test-Path -LiteralPath $temporaryPackage) {
            Remove-Item -LiteralPath $temporaryPackage
        }
    }
    Get-FileHash -Algorithm SHA256 -LiteralPath $package
} finally {
    Pop-Location
}
