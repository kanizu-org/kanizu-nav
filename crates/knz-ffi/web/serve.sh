#!/usr/bin/env sh
# One command for a phone: builds the map module, then serves the harness to
# the local network over HTTPS (self-signed; WebGPU needs a secure context).
#
#   crates/knz-ffi/web/serve.sh            # https://<this machine's LAN address>:8443/
#   crates/knz-ffi/web/serve.sh --http     # http://…:8080/, WebGL2 only on other devices
#
# Arguments go to serve.py (--port, --host, --http).
set -eu
here=$(dirname "$0")
"$here/build.sh"
exec python3 "$here/serve.py" "$@"
