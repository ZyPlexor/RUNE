$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$env:CARGO_HOME = Join-Path $root '.cargo-home'
$env:CARGO_TARGET_DIR = Join-Path $root 'target'
$env:TEMP = Join-Path $root '.tmp'; $env:TMP = $env:TEMP
$env:VULKAN_SDK = Join-Path $root '.tools\vulkan-sdk'
$env:LIBCLANG_PATH = Join-Path $root '.tools\ext\libclang\libclang-18.1.1.data\platlib\clang\native'
$env:CMAKE_GENERATOR = 'Ninja'
$env:PATH = (Join-Path $root '.tools\ninja') + ';' + (Join-Path $env:VULKAN_SDK 'Bin') + ';' + $env:PATH
Set-Location $root
cargo build --release @args
