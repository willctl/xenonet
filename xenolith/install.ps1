# Keep published installation links working after the repository split.
& {
  $ErrorActionPreference = 'Stop'
  $installer = Invoke-RestMethod -UseBasicParsing -Uri 'https://raw.githubusercontent.com/willctl/xenolith/main/install.ps1'
  & ([scriptblock]::Create($installer)) @args
} @args
