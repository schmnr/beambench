# Tauri signs installer artifacts here. The exact desktop was already signed
# before Setup embedded its digest. Never allow a second signature to change it.
param([Parameter(Mandatory=$true)][string]$Binary)
$ErrorActionPreference='Stop'
. "$PSScriptRoot\Sign.ps1"
if((Split-Path -Leaf $Binary) -eq 'beambench-tauri.exe'){
    Assert-BeamSignature $Binary
    if((Get-FileHash -LiteralPath $Binary).Hash -ne $env:BB_DISCOVERY_DESKTOP_HASH){
        throw 'Desktop changed after enrollment package creation.'
    }
}else{
    Invoke-BeamSigning $Binary
}
