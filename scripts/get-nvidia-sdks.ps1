# Fetches NVIDIA Streamline (DLSS 4 Super Resolution, Multi-Frame Generation, and Reflex; ~70 MB)
# directly from NVIDIA's official GitHub release into nvidia-sdk\Streamline\bin\x64 (git-ignored).
# Adapted from trustno1-coder/VIctory-NVIDIA (GPL-3.0-or-later).
# NVIDIA's binaries and licences remain NVIDIA's property and are never stored in this repository.
param(
    [string]$StreamlineTag = 'v2.14.16',
    [string]$To = ''
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$sdk = if ($To) { $To } else { Join-Path $root 'nvidia-sdk' }
$sl = Join-Path $sdk 'Streamline'
$bin = Join-Path $sl 'bin\x64'
$dlls = @(
    'sl.interposer.dll',
    'sl.common.dll',
    'sl.dlss.dll',
    'sl.dlss_g.dll',
    'sl.reflex.dll',
    'sl.pcl.dll',
    'nvngx_dlss.dll',
    'nvngx_dlssg.dll'
)

function Get-File([string]$Url, [string]$Dest) {
    New-Item -ItemType Directory -Force (Split-Path $Dest) | Out-Null
    $part = "$Dest.part"
    if (Get-Command curl.exe -ErrorAction SilentlyContinue) {
        & curl.exe --location --fail --silent --show-error --progress-bar --output $part $Url
        if ($LASTEXITCODE -ne 0) {
            Remove-Item $part -ErrorAction SilentlyContinue
            throw "Failed to download $Url"
        }
    } else {
        Invoke-WebRequest -Uri $Url -OutFile $part -UseBasicParsing -ErrorAction Stop
    }
    Move-Item $part $Dest -Force
}

function Get-Range([string]$Url, [long]$First, [long]$Last) {
    $req = [Net.HttpWebRequest]::Create($Url)
    $req.UserAgent = 'victory-rtx-streamline-fetch'
    $req.AddRange($First, $Last)
    $resp = $req.GetResponse()
    try {
        if ([int]$resp.StatusCode -ne 206) { throw 'Server did not return HTTP 206 Partial Content' }
        $ms = New-Object IO.MemoryStream
        $resp.GetResponseStream().CopyTo($ms)
        , $ms.ToArray()
    } finally {
        $resp.Close()
    }
}

function Get-FromZip([string]$Url, [string]$Want, [string]$Into) {
    $head = [Net.HttpWebRequest]::Create($Url)
    $head.Method = 'HEAD'
    $head.UserAgent = 'victory-rtx-streamline-fetch'
    $resp = $head.GetResponse()
    $real = $resp.ResponseUri.AbsoluteUri
    $length = $resp.ContentLength
    $resp.Close()

    $tailLen = [Math]::Min($length, 2MB)
    $tail = Get-Range $real ($length - $tailLen) ($length - 1)
    $end = -1
    for ($i = $tail.Length - 22; $i -ge 0; $i--) {
        if ($tail[$i] -eq 0x50 -and $tail[$i + 1] -eq 0x4b -and $tail[$i + 2] -eq 5 -and $tail[$i + 3] -eq 6) {
            $end = $i
            break
        }
    }
    if ($end -lt 0) { throw 'ZIP end-of-central-directory record not found' }
    $dirSize = [BitConverter]::ToUInt32($tail, $end + 12)
    $dirAt = [BitConverter]::ToUInt32($tail, $end + 16)
    if ($dirAt -eq [uint32]::MaxValue) { throw 'ZIP64 archives are not supported by range fetch' }
    $dir = if ($dirAt -ge $length - $tailLen) {
        $from = [int]($dirAt - ($length - $tailLen))
        , $tail[$from..($from + $dirSize - 1)]
    } else {
        Get-Range $real $dirAt ($dirAt + $dirSize - 1)
    }

    $got = 0
    $at = 0
    while ($at + 46 -le $dir.Length -and [BitConverter]::ToUInt32($dir, $at) -eq 0x02014b50) {
        $method = [BitConverter]::ToUInt16($dir, $at + 10)
        $packed = [BitConverter]::ToUInt32($dir, $at + 20)
        $size = [BitConverter]::ToUInt32($dir, $at + 24)
        $nameLen = [BitConverter]::ToUInt16($dir, $at + 28)
        $extraLen = [BitConverter]::ToUInt16($dir, $at + 30)
        $noteLen = [BitConverter]::ToUInt16($dir, $at + 32)
        $headerAt = [BitConverter]::ToUInt32($dir, $at + 42)
        $name = [Text.Encoding]::UTF8.GetString($dir, $at + 46, $nameLen)
        $at += 46 + $nameLen + $extraLen + $noteLen
        if ($name -notmatch $Want) { continue }

        $piece = Get-Range $real $headerAt ($headerAt + 30 + $nameLen + 2048 + $packed - 1)
        if ([BitConverter]::ToUInt32($piece, 0) -ne 0x04034b50) { throw "Missing local file header for $name" }
        $dataAt = 30 + [BitConverter]::ToUInt16($piece, 26) + [BitConverter]::ToUInt16($piece, 28)
        if ($dataAt + $packed -gt $piece.Length) { throw "Unexpected local header size for $name" }
        $out = [IO.MemoryStream]::new()
        if ($method -eq 0) {
            $out.Write($piece, $dataAt, [int]$packed)
        } elseif ($method -eq 8) {
            $in = [IO.MemoryStream]::new($piece, $dataAt, [int]$packed)
            $z = [IO.Compression.DeflateStream]::new($in, [IO.Compression.CompressionMode]::Decompress)
            $z.CopyTo($out)
            $z.Close()
        } else {
            throw "Unsupported ZIP compression method ($method) for $name"
        }
        if ($out.Length -ne $size) { throw "$name decompressed to $($out.Length) bytes (expected $size)" }
        $rel = ($name -replace '^.*?(?=(bin/x64/|license\.txt$))', '') -replace '/', '\'
        $dest = Join-Path $Into $rel
        New-Item -ItemType Directory -Force (Split-Path $dest) | Out-Null
        [IO.File]::WriteAllBytes($dest, $out.ToArray())
        Write-Host ("  {0,-32} {1,6:N1} MB" -f $rel, ($size / 1MB))
        $got++
    }
    $got
}

Write-Host "Fetching NVIDIA Streamline $StreamlineTag (DLSS 4 + Frame Generation + Reflex, ~70 MB)" -ForegroundColor Cyan
Write-Host "Source: https://github.com/NVIDIA-RTX/Streamline/releases/tag/$StreamlineTag"
$missing = @($dlls | Where-Object { -not (Test-Path (Join-Path $bin $_)) })
if (-not $missing) {
    Write-Host "  All required DLLs already present in $bin" -ForegroundColor Green
} else {
    $url = "https://github.com/NVIDIA-RTX/Streamline/releases/download/$StreamlineTag/streamline-sdk-$StreamlineTag.zip"
    $names = ($dlls | ForEach-Object { [regex]::Escape($_) }) -join '|'
    $want = "(^|/)bin/x64/($names|[^/]*license[^/]*\.txt)$|^([^/]+/)?license\.txt$"
    try {
        [void](Get-FromZip $url $want $sl)
    } catch {
        Write-Host "  Range fetch unavailable ($($_.Exception.Message)); downloading full archive instead..." -ForegroundColor Yellow
    }
    if (@($dlls | Where-Object { -not (Test-Path (Join-Path $bin $_)) })) {
        $zip = Join-Path $sdk "streamline-sdk-$StreamlineTag.zip"
        Get-File $url $zip
        $into = Join-Path $sdk 'streamline-unpacked'
        Expand-Archive -Path $zip -DestinationPath $into -Force -ErrorAction Stop
        $found = Get-ChildItem $into -Recurse -Filter 'sl.interposer.dll' |
            Where-Object { $_.FullName -match '\\bin\\x64\\sl\.interposer\.dll$' -and $_.FullName -notmatch '\\development\\' } |
            Select-Object -First 1
        if (-not $found) { throw 'bin\x64\sl.interposer.dll not found in downloaded archive.' }
        $top = Split-Path (Split-Path (Split-Path $found.FullName))
        New-Item -ItemType Directory -Force $bin | Out-Null
        Get-ChildItem (Join-Path $top 'bin\x64') -File |
            Where-Object { $dlls -contains $_.Name -or $_.Name -match 'license.*\.txt$' } |
            Copy-Item -Destination $bin -Force
        Copy-Item (Join-Path $top 'license.txt') $sl -Force -ErrorAction SilentlyContinue
        Remove-Item $into -Recurse -Force -ErrorAction SilentlyContinue
        Remove-Item $zip -Force -ErrorAction SilentlyContinue
    }
}

$still = @($dlls | Where-Object { -not (Test-Path (Join-Path $bin $_)) })
if ($still) { throw "Missing required Streamline files: $($still -join ', ')" }
Write-Host ""
Write-Host "Ready! NVIDIA Streamline DLLs installed in: $bin" -ForegroundColor Green
Write-Host "Licences saved beside the DLLs under: $sl"
