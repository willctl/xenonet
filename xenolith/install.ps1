# Installs the newest Xenolith release on Windows, or updates the one that is there. It builds
# nothing and asks nothing, but for Windows' own prompt the first time, to register the service.
# From a normal terminal (not one inside the Claude or ChatGPT desktop app):
#
#   irm https://raw.githubusercontent.com/willctl/xenonet/main/xenolith/install.ps1 | iex
#
# Saved to a file, it passes its options to `xenolith install` (--wiki-dir <path>, --port N,
# --no-approve). It checks the archive against the release's SHA256SUMS before it unpacks it. Once
# Xenolith is installed, `xenolith update` does the same (cli/src/update_cli.rs).
& {
  $ErrorActionPreference = 'Stop'
  $ProgressPreference = 'SilentlyContinue'
  [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
  $list = 'https://api.github.com/repos/willctl/xenonet/releases?per_page=50'
  $downloads = 'https://github.com/willctl/xenonet/releases/download'
  # For the tests: a server on this machine.
  if ($env:XENOLITH_RELEASES) {
    if ($env:XENOLITH_RELEASES -notmatch '^http://127\.0\.0\.1:[0-9]+$') { throw 'XENOLITH_RELEASES may only be http://127.0.0.1:<port>' }
    $list = "$env:XENOLITH_RELEASES/releases"
    $downloads = "$env:XENOLITH_RELEASES/download"
  }
  $releases = Invoke-RestMethod -UseBasicParsing -Uri $list
  $version = $releases | Where-Object { -not $_.draft -and -not $_.prerelease -and $_.tag_name -match '^xenolith-v[0-9]+\.[0-9]+\.[0-9]+$' } |
    ForEach-Object { [version]$_.tag_name.Substring(10) } | Sort-Object | Select-Object -Last 1
  if (-not $version) { throw 'No published Xenolith release was found.' }
  $folder = "xenolith-$version-win32-x64"
  $tmp = Join-Path ([IO.Path]::GetTempPath()) ('xenolith-install-' + [guid]::NewGuid().ToString('N'))
  New-Item -ItemType Directory -Path $tmp | Out-Null
  try {
    Write-Host "Getting Xenolith $version (win32-x64)"
    Invoke-WebRequest -UseBasicParsing -Uri "$downloads/xenolith-v$version/SHA256SUMS" -OutFile "$tmp\SHA256SUMS"
    Invoke-WebRequest -UseBasicParsing -Uri "$downloads/xenolith-v$version/$folder.zip" -OutFile "$tmp\$folder.zip"
    $want = Get-Content "$tmp\SHA256SUMS" | ForEach-Object { $sum, $name = $_ -split '\s+\*?', 2; if ($name -eq "$folder.zip") { $sum } }
    # Not Get-FileHash: Windows PowerShell started from PowerShell 7 can't find it.
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $got = [BitConverter]::ToString($sha.ComputeHash([IO.File]::ReadAllBytes("$tmp\$folder.zip"))).Replace('-', '') } finally { $sha.Dispose() }
    if (-not $want -or $got -ne $want) { throw "$folder.zip is not what the release's SHA256SUMS says: nothing was installed." }
    # Windows' own tar reads a zip; a Git tar earlier on PATH would not.
    & "$env:SystemRoot\System32\tar.exe" -xf "$tmp\$folder.zip" -C $tmp
    if ($LASTEXITCODE -ne 0) { throw "Could not unpack $folder.zip." }
    & "$tmp\$folder\xenolith.exe" install @args
    if ($LASTEXITCODE -ne 0) { throw 'The installer stopped (above).' }
  } finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
  }
} @args
