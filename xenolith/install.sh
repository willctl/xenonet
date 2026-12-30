#!/bin/sh
# Keep published installation links working after the repository split.
set -eu
installer=$(curl -q -fsSL --proto '=https' --proto-redir '=https' https://raw.githubusercontent.com/willctl/xenolith/main/install.sh)
printf '%s\n' "$installer" | sh -s -- "$@"
