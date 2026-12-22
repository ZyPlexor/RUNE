# Marca la cabecera descriptiva de models\rune-pro.gguf como RUNE PRO.
# Solo cambia general.name / general.basename / general.author / general.description.
# Conserva general.architecture, los tensores y las atribuciones legales (Apache-2.0, base Qwen3.6-35B-A3B, cuantizacion Unsloth).
# Ejecutar con RUNE cerrado y la descarga terminada. Requiere D:\Mi-IA\.tmp\venv con gguf instalado.
param(
    [string]$Model = (Join-Path (Split-Path -Parent $PSScriptRoot) 'models\rune-pro.gguf'),
    [switch]$Check,
    [switch]$LibraryCheck,
    [switch]$SelfTest
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$python = Join-Path $root '.tmp\venv\Scripts\python.exe'
$script = Join-Path $root 'scripts\brand_rune_pro.py'
if (-not (Test-Path -LiteralPath $python)) { throw "No se encontro el Python aislado: $python" }
if (-not (Test-Path -LiteralPath $script)) { throw "No se encontro el script: $script" }
$arguments = @('-I', $script)
if ($SelfTest) { $arguments += '--self-test' } else {
    $arguments += $Model
    if ($Check) { $arguments += '--check' }
    if ($LibraryCheck) { $arguments += '--library-check' }
}
& $python @arguments
exit $LASTEXITCODE
