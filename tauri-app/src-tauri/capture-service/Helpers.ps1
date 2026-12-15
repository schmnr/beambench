# Run in an x64 VS developer environment. CI supplies the desktop release credentials.
param([Parameter(Mandatory=$true)][string]$Bundle,[switch]$Release)
$ErrorActionPreference='Stop'
. "$PSScriptRoot\Sign.ps1"
$Bundle=[IO.Directory]::CreateDirectory($Bundle).FullName
$fx=Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319'
$visible=Join-Path $Bundle 'BeamBench-Visible.exe'
& "$fx\csc.exe" /nologo /optimize+ /platform:x64 "/out:$visible" "/reference:$fx\WPF\UIAutomationClient.dll" "/reference:$fx\WPF\UIAutomationTypes.dll" "/reference:$fx\WPF\WindowsBase.dll" "$PSScriptRoot\Visible.cs"
if($LASTEXITCODE){throw 'Visible settings build failed'}
& $visible test
if($LASTEXITCODE){throw 'Visible settings tests failed'}
$observer=Join-Path $Bundle 'BeamBench-Observe.exe'
Push-Location $Bundle
try{
  foreach($source in 'observer_test','observe'){
    $file=if($source -eq 'observe'){$observer}else{Join-Path $Bundle 'observer_test.exe'}
    & cl.exe /nologo /EHsc /std:c++20 /O2 /MT "/Fe$file" "$PSScriptRoot\..\observer\$source.cpp" advapi32.lib shell32.lib windowsapp.lib ws2_32.lib ole32.lib
    if($LASTEXITCODE){throw 'Event observer build failed'}
    Remove-Item -LiteralPath "$Bundle\$source.obj"
    if($source -eq 'observer_test'){
      & $file
      if($LASTEXITCODE){throw 'Observer test failed'}
      Remove-Item -LiteralPath $file
    }
  }
  if($Release){foreach($binary in $visible,$observer){Invoke-BeamSigning $binary}}
}finally{Pop-Location}
