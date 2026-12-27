param(
    [Parameter(Mandatory=$true)][string]$Source,
    [string]$Protoc,
    [string]$Libclang,
    [string]$VcLtl,
    [string]$YyThunks
)
$ErrorActionPreference='Stop'
$expected='2d5d1c9ee8538dbed4e3111f4f19e73a279a7d3c'
$sourceDirectory=(Resolve-Path -LiteralPath $Source).Path
$revision=git -C $sourceDirectory rev-parse HEAD
if($LASTEXITCODE -ne 0 -or $revision -ne $expected){throw 'Source must be a separate EasyTier v2.7.2 checkout (2d5d1c9).'}
$patch=Join-Path $PSScriptRoot 'easytier-2.7.2-stability.patch'
$changes=git -C $sourceDirectory status --porcelain
if($LASTEXITCODE -ne 0){throw 'Could not read EasyTier checkout status.'}
if($changes){
    git -C $sourceDirectory apply --reverse --check $patch
    if($LASTEXITCODE -ne 0){throw 'Use a clean separate checkout or the patched EasyTier v2.7.2 source.'}
}else{
    git -C $sourceDirectory apply --check $patch
    if($LASTEXITCODE -ne 0){throw 'The stability patch does not apply to this source.'}
    git -C $sourceDirectory apply $patch
    if($LASTEXITCODE -ne 0){throw 'Failed to apply the stability patch.'}
}
if($Protoc){$env:PROTOC=(Resolve-Path -LiteralPath $Protoc).Path}
if($Libclang){$env:LIBCLANG_PATH=(Resolve-Path -LiteralPath $Libclang).Path}
if($VcLtl){$env:VC_LTL=(Resolve-Path -LiteralPath $VcLtl).Path}
if($YyThunks){$env:YY_THUNKS=(Resolve-Path -LiteralPath $YyThunks).Path}
Push-Location $sourceDirectory
try {
    cargo build --locked --release --target x86_64-pc-windows-msvc -p easytier-ffi
    if($LASTEXITCODE -ne 0){throw 'EasyTier core build failed.'}
    $target=if($env:CARGO_TARGET_DIR){$env:CARGO_TARGET_DIR}else{Join-Path $sourceDirectory 'target'}
    $binary=Join-Path $target 'x86_64-pc-windows-msvc/release/easytier_ffi.dll'
    $runtime=Join-Path $PSScriptRoot '../runtime'
    $installed=Join-Path $runtime 'easytier_ffi.dll'
    if(Test-Path -LiteralPath $installed){
        $backup=Join-Path $runtime ('core-backups/'+(Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
        New-Item -ItemType Directory -Path $backup | Out-Null
        Copy-Item -LiteralPath $installed -Destination (Join-Path $backup 'easytier_ffi.dll')
    }
    Copy-Item -LiteralPath $binary -Destination $installed
    Get-FileHash -LiteralPath $installed -Algorithm SHA256
} finally {Pop-Location}
