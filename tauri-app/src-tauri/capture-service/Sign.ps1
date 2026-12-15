function Assert-BeamSignature([string]$Binary){
    if((Get-AuthenticodeSignature -LiteralPath $Binary).Status -ne 'Valid'){throw "Invalid signature on $Binary"}
}
function Invoke-BeamSigning([string]$Binary){
    foreach($name in 'WINDOWS_SIGNING_ENDPOINT','WINDOWS_SIGNING_ACCOUNT','WINDOWS_SIGNING_CERTIFICATE_PROFILE'){
        if(![Environment]::GetEnvironmentVariable($name)){throw "Missing hosted signing configuration $name"}
    }
    artifact-signing-cli -e $env:WINDOWS_SIGNING_ENDPOINT -a $env:WINDOWS_SIGNING_ACCOUNT -c $env:WINDOWS_SIGNING_CERTIFICATE_PROFILE -d 'Beam Bench' $Binary
    if($LASTEXITCODE){throw "Hosted signing failed for $Binary"}
    Assert-BeamSignature $Binary
}
