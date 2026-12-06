#!/usr/bin/env python3
"""Serves the wasm map harness (this directory) to the local network.

    python3 crates/knz-ffi/web/serve.py [--port 8443] [--http] [--host 0.0.0.0]

HTTPS by default, with a self-signed certificate made once with openssl and
kept outside the repository: browsers offer WebGPU only to a secure context,
and a phone reaching this machine by its LAN address is not one over plain
HTTP. The phone shows a certificate warning to click through once. With
--http the harness still works, on WebGL2.

Static files only. The server never sees a package: the page reads the
.knznav the user picks inside the browser.
"""

import argparse
import http.server
import ipaddress
import os
import socket
import ssl
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent


class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".wasm": "application/wasm", ".js": "text/javascript", ".mjs": "text/javascript"}

    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(ROOT), **kwargs)

    def end_headers(self):
        # A rebuilt module must reach the phone without a cache flush.
        self.send_header("Cache-Control", "no-store")
        super().end_headers()


def lan_addresses():
    """IPv4 addresses other devices can reach this machine on, best guess first."""
    found = []
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
            probe.connect(("192.0.2.1", 9))  # TEST-NET-1: no packet is sent for a UDP connect
            found.append(probe.getsockname()[0])
    except OSError:
        pass
    try:
        for info in socket.getaddrinfo(socket.gethostname(), None, socket.AF_INET):
            found.append(info[4][0])
    except OSError:
        pass
    seen = []
    for address in found:
        if address not in seen and not ipaddress.ip_address(address).is_loopback:
            seen.append(address)
    return seen


def certificate(addresses):
    """A self-signed certificate for localhost and `addresses`, made once and reused."""
    cache = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache")) / "knz-web-harness"
    cache.mkdir(parents=True, exist_ok=True)
    cert, key = cache / "cert.pem", cache / "key.pem"
    names = ["DNS:localhost", "IP:127.0.0.1", *(f"IP:{a}" for a in addresses)]
    stamp = cache / "names.txt"
    if not (cert.exists() and key.exists() and stamp.exists() and stamp.read_text() == ",".join(names)):
        subprocess.run(
            ["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "825", "-keyout", str(key), "-out", str(cert),
             "-subj", "/CN=knz web harness", "-addext", "subjectAltName=" + ",".join(names)],
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        stamp.write_text(",".join(names))
    return cert, key


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--port", type=int, default=None, help="default 8443 (HTTPS) or 8080 (--http)")
    parser.add_argument("--host", default="0.0.0.0", help="address to listen on (default: every interface)")
    parser.add_argument("--http", action="store_true", help="plain HTTP: WebGL2 only on another device")
    args = parser.parse_args()

    if not (ROOT / "pkg" / "knz_ffi_bg.wasm").exists():
        sys.exit("no wasm module yet: run crates/knz-ffi/web/build.sh first")
    port = args.port or (8080 if args.http else 8443)
    addresses = lan_addresses()
    server = http.server.ThreadingHTTPServer((args.host, port), Handler)
    scheme = "http"
    if not args.http:
        cert, key = certificate(addresses)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        server.socket = context.wrap_socket(server.socket, server_side=True)
        scheme = "https"
    print(f"serving {ROOT} (static files only; packages stay on the device that opens them)")
    print(f"  this machine: {scheme}://localhost:{port}/")
    for address in addresses:
        print(f"  network:      {scheme}://{address}:{port}/")
    if scheme == "https":
        print("  self-signed certificate: accept the warning once on each device")
    else:
        print("  plain HTTP: other devices get WebGL2 only (WebGPU needs a secure context)")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
