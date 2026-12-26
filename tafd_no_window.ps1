$paths = @(
    ".\tafd.exe",
    ".\target\release\tafd.exe"
)

$exe = $paths | Where-Object { Test-Path $_ -PathType Leaf } | Select-Object -First 1

if ($exe) {
    Start-Process -FilePath $exe -WindowStyle Hidden
} else {
    Write-Error "Failed to find executable: tafd.exe"
}
