param(
    [Parameter(Mandatory = $true)][string] $BinaryDirectory,
    [Parameter(Mandatory = $true)][string] $OutputPath
)
$ErrorActionPreference = 'Stop'
$binaryRoot = (Resolve-Path -LiteralPath $BinaryDirectory).Path
$executable = Join-Path $binaryRoot 'Sotto.exe'
if (-not (Test-Path -LiteralPath $executable)) { throw "Sotto.exe not found in $binaryRoot" }
# The GigaAM adapter is built by Cargo alongside the Sherpa runtime.
foreach ($name in @('onnxruntime.dll', 'onnxruntime_providers_shared.dll', 'sherpa-onnx-c-api.dll', 'sherpa-onnx-cxx-api.dll', 'sotto-gigaam-runtime.dll')) {
    if (-not (Test-Path -LiteralPath (Join-Path $binaryRoot $name))) { throw "Missing runtime: $name" }
}
$staging = Join-Path ([IO.Path]::GetTempPath()) ('sotto-portable-' + [guid]::NewGuid().ToString('N'))
# Only remove the unique directory created by this invocation.
$tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\', '/')
$staging = [IO.Path]::GetFullPath($staging)
if ([IO.Path]::GetDirectoryName($staging) -ne $tempRoot) {
    throw "Portable staging directory is outside the temporary root"
}
New-Item -ItemType Directory -Path $staging | Out-Null
try {
    Copy-Item -LiteralPath $executable -Destination $staging
    $bin = New-Item -ItemType Directory -Path (Join-Path $staging 'bin')
    Copy-Item -LiteralPath (Join-Path $binaryRoot 'bin/sotto.exe') -Destination $bin.FullName
    Get-ChildItem -LiteralPath $binaryRoot -Filter '*.dll' -File | Copy-Item -Destination $staging
    Copy-Item -LiteralPath (Join-Path $binaryRoot 'GIGAAM-RUNTIME-LICENSE.txt') -Destination $staging
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot '../desktop/src-tauri/resources/spelling/README_ru_RU.txt') -Destination (Join-Path $staging 'RUSSIAN-DICTIONARY-LICENSE.txt')
    New-Item -ItemType File -Path (Join-Path $staging 'portable.flag') | Out-Null
    Set-Content -LiteralPath (Join-Path $staging 'README.txt') -Encoding UTF8 -Value @"
Sotto portable for Windows x64
Extract this ZIP to a writable folder and run Sotto.exe.
Run .\bin\sotto.exe --help for the optional console commands. This ZIP leaves PATH unchanged.
Microsoft Edge WebView2 Runtime is required.
Settings, models, history and logs are stored in the adjacent data folder.
API keys use Windows Credential Manager and do not move to another computer.
To update, close Sotto through its tray menu and replace the application files.
Keep the data folder and portable.flag. Do not run the installed and portable copies together.
"@
    $archive = [IO.Path]::GetFullPath($OutputPath)
    New-Item -ItemType Directory -Force -Path ([IO.Path]::GetDirectoryName($archive)) | Out-Null
    Compress-Archive -Path (Join-Path $staging '*') -DestinationPath $archive -Force
    Write-Output $archive
} finally {
    Remove-Item -LiteralPath $staging -Recurse -Force
}
