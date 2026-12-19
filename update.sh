#!/bin/sh
# Rebuild and reinstall after a `git pull`. ~/.xinitrc is left as it is.
#   git pull && ./update.sh
# THEME, STYLE and PREFIX work as for install.sh.
set -eu
cd "$(dirname "$0")"
XINITRC=0 ./install.sh
echo 'If vwm is running, press [M]+Shift+R to switch to the new build.'
