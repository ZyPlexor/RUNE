$ErrorActionPreference='Stop'
$root=Split-Path -Parent $MyInvocation.MyCommand.Path
$desktop=[Environment]::GetFolderPath('Desktop')
$link=(New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $desktop 'RUNE.lnk'))
$link.TargetPath=Join-Path $root 'target\release\rune.exe'
$link.Arguments=''
$link.WorkingDirectory=$root
$link.IconLocation=(Join-Path $root 'assets\rune.ico')+',0'
$link.Description='RUNE ALPHA — asistente local'
$link.Save()
