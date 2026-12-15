# Run after building the custom-protocol Windows desktop and observer.
param([Parameter(Mandatory=$true)][string]$Bundle,[switch]$Release)
$ErrorActionPreference='Stop'
. "$PSScriptRoot\Sign.ps1"
$Bundle=(Resolve-Path -LiteralPath $Bundle).Path
$csc=Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$tool='C:\Program Files\USBPcap\USBPcapCMD.exe'
$toolPin='8B13173E9453FDA9914D707C732880DE44081E20E1113B3A2C827ABD7A28B15D'
if(!$Release){
  Assert-BeamSignature $tool
  if((Get-FileHash -LiteralPath $tool).Hash -ne $toolPin){throw 'Unexpected USBPcap build'}
}
$common=@('/nologo','/platform:x64','/optimize+','/reference:System.Management.dll','/reference:System.ServiceProcess.dll')
$service=Join-Path $Bundle 'BeamBenchCapture.exe'
$source=Join-Path $PSScriptRoot 'Capture.cs'
$test=Join-Path $PSScriptRoot 'CaptureTests.cs'
$temp=New-Item -Path (Join-Path $env:TEMP ('BeamBench-'+[Guid]::NewGuid().ToString('N'))) -ItemType Directory
try {
  $checks=Join-Path $temp.FullName 'Tests.exe'
  & $csc @common /main:Test "/out:$checks" $source $test (Join-Path $PSScriptRoot 'Driver.cs') (Join-Path $PSScriptRoot 'EnrollmentFiles.cs')
  if($LASTEXITCODE){throw 'Test build failed'}
  & $checks
  if($LASTEXITCODE){throw 'Packet tests failed'}
  & $csc @common /target:winexe "/out:$service" $source
  if($LASTEXITCODE){throw 'Service build failed'}
  if($Release){Invoke-BeamSigning $service}
  $template=Get-Content (Join-Path $PSScriptRoot 'Setup.cs.in') -Raw
  $pins=@{SERVICE=$service;APP=(Join-Path $Bundle 'BeamBench-Discovery.exe');OBSERVER=(Join-Path $Bundle 'BeamBench-Observe.exe');CLI=(Join-Path $Bundle 'beambench-cli.exe');VISIBLE=(Join-Path $Bundle 'BeamBench-Visible.exe')}
  [long]$sequence=0
  if($Release){
    if(![long]::TryParse($env:GITHUB_RUN_NUMBER,[ref]$sequence) -or $sequence -lt 1){throw 'Missing release sequence'}
  }
  $template=$template.Replace('RELEASE_SEQUENCE',$sequence.ToString()).Replace('HASH_USBPCAP',$toolPin)
  if($Release){foreach($binary in $pins.Values){Assert-BeamSignature $binary}}
  foreach($k in $pins.Keys){$template=$template.Replace("HASH_$k",(Get-FileHash -LiteralPath $pins[$k] -Algorithm SHA256).Hash)}
  $setup=Join-Path $temp.FullName 'Setup.cs'
  Set-Content -LiteralPath $setup -Value $template -Encoding UTF8
  $out=Join-Path $Bundle 'Setup.exe'
  & $csc @common /target:winexe /reference:System.Windows.Forms.dll /reference:Microsoft.VisualBasic.dll "/out:$out" $setup (Join-Path $PSScriptRoot 'Driver.cs') (Join-Path $PSScriptRoot 'EnrollmentFiles.cs')
  if($LASTEXITCODE){throw 'Installer build failed'}
  if($Release){Invoke-BeamSigning $out}
} finally {
  foreach($name in 'Tests.exe','Setup.cs'){
    $child=Join-Path $temp.FullName $name
    if(Test-Path -LiteralPath $child){Remove-Item -LiteralPath $child}
  }
  Remove-Item -LiteralPath $temp.FullName
}
