#requires -Version 5.1
<#
.SYNOPSIS
Actualiza un GGUF ALPHA/PRO mediante una transaccion local con backups.
.DESCRIPTION
Prefiere rune-alpha.gguf / rune-pro.gguf en Descargas (KnownFolder HKCU).
Usa su manifiesto adyacente si existe; en otro caso usa el manifiesto de HF,
o el par manual -ExpectedSha256 y -ExpectedSize. Sin integridad esperada no instala.
HF: Zuz2/RUNE-{PROFILE}-GGUF; captura primero la revision de la API y usa
resolve/{sha}/ para TODOS los archivos. El manifiesto debe tener schema_version=1,
profile, filename, sha256, size, base_model, architecture, quantization,
trained_context=4096. Un hash prueba integridad, no la autoria del publicador.

-WhatIf no crea archivos, no descarga y no verifica el contenido del modelo.
-Confirm autoriza la transaccion completa (incluido rollback si es necesario).
No borra fuentes ni backups; solo limpia temporales creados por esta ejecucion.
Los backups se conservan incluso despues de un rollback. No detiene procesos.

IMPORTANTE: versiones antiguas de RUNE descargan hashes hardcodeados. Subir un
modelo nuevo a HF NO actualiza esos clientes. PRO ahora es denso: hay que probar
compatibilidad y revisar la configuracion MoE. Este script NO cambia codigo,
repositorios remotos, ejecutables ni Rust, y NO recompila nada.
Memoria/VRAM y contexto util dependen del modelo, cuantizacion y runtime:
NO se garantiza funcionamiento en 8 GB ni contexto efectivo de 4096 tokens.

HF_TOKEN es opcional; repositorios publicos no necesitan autenticacion. Nunca
se imprime el token y no se envia Authorization en redirecciones externas.
Las descargas usan HttpClient sin timeout total corto; pueden tardar horas.
.EXAMPLE
.\scripts\actualizar_modelo_local.ps1 -Target Alpha -WhatIf
.EXAMPLE
.\scripts\actualizar_modelo_local.ps1 -Target Pro -SkipInstalled -Confirm
.EXAMPLE
.\scripts\actualizar_modelo_local.ps1 -Target Alpha -ExpectedSha256 ('a' * 64) -ExpectedSize 123456789
#>
[CmdletBinding(SupportsShouldProcess = $true, ConfirmImpact = 'High')]
param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('Alpha', 'Pro')]
    [string]$Target,
    [string]$ExpectedSha256,
    [long]$ExpectedSize,
    [switch]$SkipInstalled
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ownedFiles = New-Object 'System.Collections.Generic.List[string]'
$ownedDirectories = New-Object 'System.Collections.Generic.List[string]'
$states = New-Object 'System.Collections.Generic.List[object]'
$httpClient = $null
$httpHandler = $null

function Assert-SafePath([string]$Path) {
    if ([string]::IsNullOrWhiteSpace($Path) -or -not [IO.Path]::IsPathRooted($Path)) {
        throw 'Se requiere una ruta absoluta no vacia.'
    }
    $full = [IO.Path]::GetFullPath($Path)
    # Rechaza tambien junctions/symlinks en cualquier padre existente.
    $cursor = $full
    while (-not [string]::IsNullOrEmpty($cursor)) {
        try {
            $item = Get-Item -LiteralPath $cursor -Force -ErrorAction Stop
            if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "Ruta reparse point no permitida: $cursor"
            }
        }
        catch [System.Management.Automation.ItemNotFoundException] {
            # El componente aun no existe; aun asi se inspeccionan sus padres.
        }
        $parent = [IO.Directory]::GetParent($cursor)
        if ($null -eq $parent) { break }
        $cursor = $parent.FullName
    }
    return $full
}

function Test-File([string]$Path) {
    $null = Assert-SafePath $Path
    if (Test-Path -LiteralPath $Path) {
        if (-not [IO.File]::Exists($Path)) { throw "Se esperaba archivo: $Path" }
        return $true
    }
    return $false
}

function New-OwnedDirectory([string]$Path) {
    $null = Assert-SafePath $Path
    if (Test-Path -LiteralPath $Path) {
        if (-not [IO.Directory]::Exists($Path)) { throw "Se esperaba directorio: $Path" }
        return
    }
    # Crear solo un nivel cada vez, para registrar exactamente los propios.
    $parent = [IO.Path]::GetDirectoryName($Path)
    if (-not [IO.Directory]::Exists($parent)) { New-OwnedDirectory $parent }
    $null = Assert-SafePath $Path
    $null = [IO.Directory]::CreateDirectory($Path)
    $ownedDirectories.Add($Path)
}

function Assert-RuneStopped {
    # Tambien cubre nombres como RUNE-Pro y rune_helper. No mata procesos.
    $running = @(Get-Process -ErrorAction Stop | Where-Object {
        $_.ProcessName -match '(?i)^rune(?:$|[-_ .])'
    })
    if ($running.Count -gt 0) {
        $ids = ($running | ForEach-Object { $_.Id }) -join ', '
        throw "RUNE esta ejecutandose (PID: $ids). Cierre RUNE y vuelva a intentar."
    }
}

function Get-DownloadsFolder {
    $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders'
    $values = Get-ItemProperty -LiteralPath $key -ErrorAction Stop
    $property = $values.PSObject.Properties['{374DE290-123F-4565-9164-39C4925E467B}']
    if ($null -eq $property -or [string]::IsNullOrWhiteSpace([string]$property.Value)) {
        throw 'No se encontro Downloads KnownFolder en el registro HKCU.'
    }
    return (Assert-SafePath ([Environment]::ExpandEnvironmentVariables([string]$property.Value)))
}

function Copy-OwnedFile([string]$From, [string]$To) {
    $null = Assert-SafePath $From
    $null = Assert-SafePath $To
    $inputStream = $null
    $outputStream = $null
    try {
        $inputStream = [IO.File]::Open($From, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
        $outputStream = [IO.File]::Open($To, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        $ownedFiles.Add($To)
        $inputStream.CopyTo($outputStream, 1048576)
        $outputStream.Flush($true)
    }
    finally {
        if ($null -ne $outputStream) { $outputStream.Dispose() }
        if ($null -ne $inputStream) { $inputStream.Dispose() }
    }
}

function Save-HfFile([uri]$Uri, [string]$To, [long]$MaxBytes = 0) {
    $null = Assert-SafePath $To
    if ($Uri.Scheme -ne 'https' -or $Uri.Host -ne 'huggingface.co') {
        throw 'El origen de una descarga debe ser https://huggingface.co.'
    }
    $current = $Uri
    for ($redirect = 0; $redirect -le 10; $redirect++) {
        $request = $null
        $response = $null
        $body = $null
        $output = $null
        try {
            if ($current.Scheme -ne 'https' -or -not [string]::IsNullOrEmpty($current.UserInfo)) {
                throw 'Redireccion insegura rechazada.'
            }
            $request = New-Object System.Net.Http.HttpRequestMessage([System.Net.Http.HttpMethod]::Get, $current)
            # Sin DefaultRequestHeaders: ninguna credencial persiste entre hosts.
            if ($current.Host -eq 'huggingface.co' -and $current.IsDefaultPort -and
                -not [string]::IsNullOrWhiteSpace($env:HF_TOKEN)) {
                try {
                    $request.Headers.Authorization = New-Object System.Net.Http.Headers.AuthenticationHeaderValue('Bearer', $env:HF_TOKEN)
                }
                catch { throw 'HF_TOKEN no es valido como credencial HTTP; valor omitido.' }
            }
            try {
                $response = $httpClient.SendAsync($request, [System.Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
            }
            catch { throw 'Fallo de transporte HTTPS; no se muestran URL ni credenciales.' }
            $status = [int]$response.StatusCode
            if ($status -in @(301, 302, 303, 307, 308)) {
                if ($null -eq $response.Headers.Location) { throw 'Redireccion sin Location.' }
                $current = New-Object System.Uri($current, $response.Headers.Location)
                continue
            }
            if (-not $response.IsSuccessStatusCode) { throw "Descarga HF rechazada (HTTP $status)." }
            $length = $response.Content.Headers.ContentLength
            if ($MaxBytes -gt 0 -and $null -ne $length -and $length -gt $MaxBytes) {
                throw 'Respuesta mayor que el limite esperado.'
            }
            $body = $response.Content.ReadAsStreamAsync().GetAwaiter().GetResult()
            $output = [IO.File]::Open($To, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
            $ownedFiles.Add($To)
            $buffer = New-Object byte[] 1048576
            [long]$total = 0
            while (($count = $body.Read($buffer, 0, $buffer.Length)) -gt 0) {
                $total += $count
                if ($MaxBytes -gt 0 -and $total -gt $MaxBytes) { throw 'Respuesta mayor que el limite esperado.' }
                $output.Write($buffer, 0, $count)
            }
            $output.Flush($true)
            return
        }
        finally {
            if ($null -ne $output) { $output.Dispose() }
            if ($null -ne $body) { $body.Dispose() }
            if ($null -ne $response) { $response.Dispose() }
            if ($null -ne $request) { $request.Dispose() }
        }
    }
    throw 'Demasiadas redirecciones HTTPS.'
}

function Read-SmallJson([string]$Path) {
    if (-not (Test-File $Path)) { throw "Falta archivo JSON: $Path" }
    if ((Get-Item -LiteralPath $Path).Length -gt 1048576) { throw 'JSON demasiado grande (maximo 1 MiB).' }
    try { return ([IO.File]::ReadAllText($Path) | ConvertFrom-Json -ErrorAction Stop) }
    catch { throw "JSON invalido: $Path" }
}

function Assert-Integer($Value, [string]$Name) {
    if ($null -eq $Value -or $Value -is [bool] -or
        -not ($Value -is [int] -or $Value -is [long] -or $Value -is [System.Numerics.BigInteger])) {
        throw "El manifiesto requiere un entero JSON en $Name."
    }
}

function Read-Manifest([string]$Path, [string]$Profile, [string]$Filename) {
    $manifest = Read-SmallJson $Path
    foreach ($field in @('schema_version', 'profile', 'filename', 'sha256', 'size', 'base_model', 'architecture', 'quantization', 'trained_context')) {
        if ($null -eq $manifest -or $null -eq $manifest.PSObject.Properties[$field]) {
            throw "Campo obligatorio ausente en manifiesto: $field"
        }
    }
    Assert-Integer $manifest.schema_version 'schema_version'
    Assert-Integer $manifest.size 'size'
    Assert-Integer $manifest.trained_context 'trained_context'
    if ($manifest.schema_version -ne 1 -or $manifest.trained_context -ne 4096) {
        throw 'Manifiesto incompatible: requiere schema_version=1 y trained_context=4096.'
    }
    if ($manifest.profile -isnot [string] -or $manifest.profile -cne $Profile -or
        $manifest.filename -isnot [string] -or $manifest.filename -cne $Filename) {
        throw 'Profile o filename del manifiesto no corresponde al destino.'
    }
    if ($manifest.sha256 -isnot [string] -or $manifest.sha256 -notmatch '\A[a-fA-F0-9]{64}\z' -or
        $manifest.size -lt 8 -or $manifest.size -gt [long]::MaxValue) {
        throw 'SHA256 o size del manifiesto invalido.'
    }
    foreach ($field in @('base_model', 'architecture', 'quantization')) {
        if ($manifest.$field -isnot [string] -or [string]::IsNullOrWhiteSpace($manifest.$field)) {
            throw "Campo del manifiesto invalido: $field"
        }
    }
    return $manifest
}

function Assert-Gguf([string]$Path, [string]$Sha256, [long]$Size) {
    if (-not (Test-File $Path)) { throw "Falta GGUF: $Path" }
    $stream = $null
    $sha = $null
    try {
        $stream = [IO.File]::Open($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
        if ($stream.Length -ne $Size -or $stream.Length -lt 8) { throw "Longitud GGUF incorrecta: $Path" }
        $magic = New-Object byte[] 4
        if ($stream.Read($magic, 0, 4) -ne 4 -or [Text.Encoding]::ASCII.GetString($magic) -cne 'GGUF') {
            throw "Magic GGUF incorrecto: $Path"
        }
        $stream.Position = 0
        $sha = [Security.Cryptography.SHA256]::Create()
        $actual = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '')
        if (-not $actual.Equals($Sha256, [StringComparison]::OrdinalIgnoreCase)) {
            throw "SHA256 incorrecto: $Path"
        }
    }
    finally {
        if ($null -ne $sha) { $sha.Dispose() }
        if ($null -ne $stream) { $stream.Dispose() }
    }
}

try {
    $manualHash = $PSBoundParameters.ContainsKey('ExpectedSha256')
    $manualSize = $PSBoundParameters.ContainsKey('ExpectedSize')
    if ($manualHash -ne $manualSize) { throw 'ExpectedSha256 y ExpectedSize deben proporcionarse juntos.' }
    if ($manualHash -and ($ExpectedSha256 -notmatch '\A[a-fA-F0-9]{64}\z' -or $ExpectedSize -lt 8)) {
        throw 'El par manual debe contener SHA256 hexadecimal de 64 caracteres y size >= 8.'
    }
    $profile = $Target.ToUpperInvariant()
    $slug = $Target.ToLowerInvariant()
    $filename = "rune-$slug.gguf"
    $manifestName = "rune-$slug.manifest.json"
    $project = Assert-SafePath ([IO.Path]::GetDirectoryName($PSScriptRoot))
    $downloads = Get-DownloadsFolder
    $localSource = Assert-SafePath (Join-Path $downloads $filename)
    $hasLocal = Test-File $localSource
    $destinations = New-Object 'System.Collections.Generic.List[string]'
    $destinations.Add((Assert-SafePath (Join-Path $project "models\$filename")))
    if (-not $SkipInstalled) {
        if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) { throw 'LOCALAPPDATA no esta definido.' }
        $installed = Assert-SafePath (Join-Path $env:LOCALAPPDATA 'Programs\RUNE')
        $exe = Join-Path $installed 'RUNE.exe'
        if (Test-File $exe) {
            $destinations.Add((Assert-SafePath (Join-Path $installed "models\$filename")))
        }
        else { Write-Host 'No existe Programs\RUNE\RUNE.exe: se omite destino instalado; no se crea instalacion.' }
    }
    foreach ($dest in $destinations) {
        if ($dest.Equals($localSource, [StringComparison]::OrdinalIgnoreCase)) {
            throw "El destino coincide con la fuente: $dest"
        }
        $null = Test-File $dest
    }
    Assert-RuneStopped
    Write-Warning 'Clientes antiguos usan hashes hardcodeados: publicar en HF NO los actualiza. PRO denso requiere pruebas/revision de MoE; este script no recompila ni corrige esa configuracion.'
    Write-Warning 'No se garantiza memoria/contexto en equipos de 8 GB; trained_context=4096 no garantiza contexto efectivo.'
    Write-Host ("Fuente: " + $(if ($hasLocal) { $localSource } else { "HF Zuz2/RUNE-$profile-GGUF" }))
    foreach ($dest in $destinations) { Write-Host "Destino: $dest" }
    if (-not $PSCmdlet.ShouldProcess(($destinations -join '; '), 'Descargar/preparar, verificar SHA256 e instalar GGUF con backups y rollback')) {
        return
    }

    $stage = Join-Path $project ('.tmp\update-model-' + [Guid]::NewGuid().ToString('N'))
    if (Test-Path -LiteralPath $stage) { throw 'El staging unico ya existe; no se reutiliza.' }
    New-OwnedDirectory $stage
    $stageModel = Join-Path $stage $filename
    $localManifest = Join-Path $downloads $manifestName
    $manifest = $null
    $needRemoteManifest = $true
    if ($hasLocal -and (Test-File $localManifest)) {
        $manifest = Read-Manifest $localManifest $profile $filename
        $needRemoteManifest = $false
        Write-Host "Manifiesto local: $localManifest"
    }
    elseif ($manualHash) {
        $needRemoteManifest = $false
        Write-Host 'Integridad esperada: par SHA256/size proporcionado manualmente.'
    }
    if (-not $hasLocal -or $needRemoteManifest) {
        Add-Type -AssemblyName System.Net.Http
        $httpHandler = New-Object System.Net.Http.HttpClientHandler
        $httpHandler.AllowAutoRedirect = $false
        $httpClient = New-Object System.Net.Http.HttpClient($httpHandler)
        $httpClient.Timeout = [System.Threading.Timeout]::InfiniteTimeSpan
        $repo = "Zuz2/RUNE-$profile-GGUF"
        $apiPath = Join-Path $stage 'hf-model.json'
        Save-HfFile ([uri]"https://huggingface.co/api/models/$repo") $apiPath 1048576
        $metadata = Read-SmallJson $apiPath
        if ($null -eq $metadata -or $null -eq $metadata.PSObject.Properties['sha'] -or
            $metadata.sha -isnot [string] -or $metadata.sha -notmatch '\A[a-fA-F0-9]{40}\z') {
            throw 'La API HF no devolvio una revision Git inmutable valida.'
        }
        $revision = $metadata.sha
        Write-Host "Revision HF fijada: $revision"
        $resolve = "https://huggingface.co/$repo/resolve/$revision"
        if ($needRemoteManifest) {
            $remoteManifest = Join-Path $stage $manifestName
            Save-HfFile ([uri]"$resolve/$manifestName") $remoteManifest 1048576
            $manifest = Read-Manifest $remoteManifest $profile $filename
            Write-Host "Manifiesto HF: $repo @ $revision / $manifestName"
        }
    }
    if ($null -ne $manifest) {
        if ($manualHash -and ($ExpectedSha256 -ine $manifest.sha256 -or $ExpectedSize -ne $manifest.size)) {
            throw 'El par manual no coincide con el manifiesto; no se continua.'
        }
        $ExpectedSha256 = $manifest.sha256
        $ExpectedSize = [long]$manifest.size
        Write-Host "Metadatos: base=$($manifest.base_model); arquitectura=$($manifest.architecture); cuantizacion=$($manifest.quantization); trained_context=4096"
    }
    elseif (-not $manualHash) { throw 'No hay manifiesto ni par manual de integridad; no se instala.' }

    if ($hasLocal) { Copy-OwnedFile $localSource $stageModel }
    else { Save-HfFile ([uri]"$resolve/$filename") $stageModel $ExpectedSize }
    Assert-Gguf $stageModel $ExpectedSha256 $ExpectedSize
    Write-Host "GGUF verificado: $ExpectedSize bytes; SHA256=$ExpectedSha256"

    foreach ($dest in $destinations) {
        $null = Assert-SafePath $dest
        New-OwnedDirectory ([IO.Path]::GetDirectoryName($dest))
        $unique = [Guid]::NewGuid().ToString('N')
        $prepared = "$dest.update-$unique.tmp"
        $backup = "$dest.backup-$unique.bak"
        if (Test-Path -LiteralPath $backup) { throw "Backup ya existente: $backup" }
        $state = [pscustomobject]@{
            Destination = $dest; Prepared = $prepared; Backup = $backup
            Existed = (Test-File $dest); Attempted = $false; Swapped = $false
        }
        $states.Add($state)
        Copy-OwnedFile $stageModel $prepared
    }
    # Todas las copias adyacentes se validan ANTES del primer swap.
    foreach ($state in $states) { Assert-Gguf $state.Prepared $ExpectedSha256 $ExpectedSize }
    Assert-RuneStopped
    foreach ($state in $states) {
        $null = Assert-SafePath $state.Destination
        $null = Assert-SafePath $state.Prepared
        $null = Assert-SafePath $state.Backup
        if ((Test-File $state.Destination) -ne $state.Existed -or (Test-Path -LiteralPath $state.Backup)) {
            throw "El destino cambio durante la preparacion: $($state.Destination)"
        }
    }
    foreach ($state in $states) {
        Assert-RuneStopped
        $null = Assert-SafePath $state.Destination
        $null = Assert-SafePath $state.Prepared
        $null = Assert-SafePath $state.Backup
        $state.Attempted = $true
        if ($state.Existed) {
            [IO.File]::Replace($state.Prepared, $state.Destination, $state.Backup, $false)
        }
        else { [IO.File]::Move($state.Prepared, $state.Destination) }
        $state.Swapped = $true
    }
    foreach ($state in $states) {
        Write-Host "Instalado: $($state.Destination)"
        if ($state.Existed) { Write-Host "Backup conservado: $($state.Backup)" }
        else { Write-Host 'Destino nuevo: no habia archivo anterior para respaldar.' }
    }
    Write-Host 'Actualizacion terminada. La fuente original no se ha borrado.'
}
catch {
    $failure = $_
    # Revertir en orden inverso. No consumir el backup original al restaurar.
    for ($i = $states.Count - 1; $i -ge 0; $i--) {
        $state = $states[$i]
        if (-not $state.Attempted) { continue }
        try {
            $null = Assert-SafePath $state.Destination
            $null = Assert-SafePath $state.Backup
            if ($state.Existed -and (Test-File $state.Backup)) {
                $restore = $state.Destination + '.restore-' + [Guid]::NewGuid().ToString('N') + '.tmp'
                Copy-OwnedFile $state.Backup $restore
                if (Test-File $state.Destination) {
                    $failedBackup = $state.Destination + '.failed-update-' + [Guid]::NewGuid().ToString('N') + '.bak'
                    $null = Assert-SafePath $failedBackup
                    [IO.File]::Replace($restore, $state.Destination, $failedBackup, $false)
                    Write-Warning "Copia del reemplazo fallido conservada: $failedBackup"
                }
                else { [IO.File]::Move($restore, $state.Destination) }
                Write-Warning "Restaurado: $($state.Destination); backup original conservado: $($state.Backup)"
            }
            elseif (-not $state.Existed -and ($state.Swapped -or -not [IO.File]::Exists($state.Prepared))) {
                if (Test-File $state.Destination) {
                    $recovery = $state.Destination + '.rollback-new-' + [Guid]::NewGuid().ToString('N') + '.bak'
                    $null = Assert-SafePath $recovery
                    [IO.File]::Move($state.Destination, $recovery)
                    Write-Warning "Destino nuevo retirado; copia conservada: $recovery"
                }
            }
            elseif ($state.Swapped) { throw 'No se encuentra el backup necesario para restaurar.' }
        }
        catch {
            Write-Warning "ROLLBACK INCOMPLETO en $($state.Destination): $($_.Exception.Message). Revisar backup: $($state.Backup)"
        }
    }
    foreach ($state in $states) {
        if ([IO.File]::Exists($state.Backup)) { Write-Warning "Backup disponible: $($state.Backup)" }
    }
    throw $failure
}
finally {
    if ($null -ne $httpClient) { $httpClient.Dispose() }
    if ($null -ne $httpHandler) { $httpHandler.Dispose() }
    foreach ($path in $ownedFiles) {
        try {
            $null = Assert-SafePath $path
            if ([IO.File]::Exists($path)) { [IO.File]::Delete($path) }
        }
        catch { Write-Warning "No se pudo limpiar temporal propio: $path" }
    }
    for ($i = $ownedDirectories.Count - 1; $i -ge 0; $i--) {
        $path = $ownedDirectories[$i]
        try {
            $null = Assert-SafePath $path
            # Nunca recursivo: si hay contenido ajeno, permanece intacto.
            if ([IO.Directory]::Exists($path)) { [IO.Directory]::Delete($path, $false) }
        }
        catch { Write-Verbose "Directorio conservado (no vacio o inaccesible): $path" }
    }
}
