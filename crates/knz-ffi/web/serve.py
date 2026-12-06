#!/usr/bin/env python3
"""Serves the wasm map harness to this machine and the local network.

    python3 crates/knz-ffi/web/serve.py [--port 8443] [--http] [--host ADDRESS ...]

The page reads the picked file in the browser and uploads nothing.

Only the harness is reachable: the page, its two scripts and the two built
modules in pkg-webgpu/ and pkg-webgl2/, nothing else in this directory or
outside it (no directory listings, no symlinks out). It listens on localhost and on this machine's
LAN address, not on every interface; --host replaces the LAN address.

HTTPS by default, with a self-signed certificate made once with openssl and
kept outside the repository: browsers offer WebGPU only to a secure context,
and a phone reaching this machine by its LAN address is not one over plain
HTTP. The phone shows a certificate warning to click through once. With
--http the harness still works, on WebGL2.
"""

import argparse
import http.server
import ipaddress
import os
import socket
import ssl
import subprocess
import sys
import threading
import urllib.parse
from pathlib import Path

ROOT = Path(__file__).resolve().parent

# URL path -> file under ROOT, and its type. Nothing else is served.
FILES = {
    "/": ("index.html", "text/html; charset=utf-8"),
    "/index.html": ("index.html", "text/html; charset=utf-8"),
    "/harness.js": ("harness.js", "text/javascript; charset=utf-8"),
    "/knz-web.js": ("knz-web.js", "text/javascript; charset=utf-8"),
    **{
        f"/{pkg}/{name}": (f"{pkg}/{name}", kind)
        for pkg in ("pkg-webgpu", "pkg-webgl2")
        for name, kind in (("knz_ffi.js", "text/javascript; charset=utf-8"), ("knz_ffi_bg.wasm", "application/wasm"))
    },
}


def resolve(url_path):
    """The file behind an allowed URL path, if it is a regular file inside ROOT once symlinks are resolved."""
    entry = FILES.get(url_path)
    if entry is None:
        return None
    try:
        file = (ROOT / entry[0]).resolve(strict=True)
    except OSError:
        return None
    if not file.is_relative_to(ROOT) or not file.is_file():
        return None
    return file, entry[1]


# How long a connection may take to finish the TLS handshake.
HANDSHAKE_TIMEOUT_S = 10


class TLSServer(http.server.ThreadingHTTPServer):
    """HTTPS with the handshake in each connection's own thread: a client that
    connects and says nothing holds up its thread, not the listener."""

    def __init__(self, address, handler, context):
        super().__init__(address, handler)
        self.context = context

    def finish_request(self, request, client_address):
        request.settimeout(HANDSHAKE_TIMEOUT_S)
        try:
            tls = self.context.wrap_socket(request, server_side=True)
        except OSError:
            return
        try:
            super().finish_request(tls, client_address)
        finally:
            self.shutdown_request(tls)


class Handler(http.server.BaseHTTPRequestHandler):
    server_version = "knz-harness"
    sys_version = ""

    def do_GET(self):
        self.respond(body=True)

    def do_HEAD(self):
        self.respond(body=False)

    def respond(self, body):
        found = resolve(urllib.parse.urlsplit(self.path).path)
        if found is None:
            self.send_error(404)
            return
        file, content_type = found
        data = file.read_bytes()
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(data)))
        # A rebuilt module must reach the phone without a cache flush.
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Referrer-Policy", "no-referrer")
        self.end_headers()
        if body:
            self.wfile.write(data)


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
    parser.add_argument("--host", action="append", default=None, metavar="ADDRESS",
                        help="address to listen on besides localhost (repeatable; default: this machine's LAN address)")
    parser.add_argument("--http", action="store_true", help="plain HTTP: WebGL2 only on another device")
    args = parser.parse_args()
    sys.stdout.reconfigure(line_buffering=True)

    if not all((ROOT / pkg / "knz_ffi_bg.wasm").exists() for pkg in ("pkg-webgpu", "pkg-webgl2")):
        sys.exit("no wasm modules yet: run crates/knz-ffi/web/build.sh first")
    unservable = [path for path in FILES if resolve(path) is None]
    if unservable:
        sys.exit(
            f"cannot serve {', '.join(unservable)}: each must be a regular file inside {ROOT} once symlinks are"
            " resolved (a pkg-*/ linked from elsewhere is not); run crates/knz-ffi/web/build.sh"
        )
    port = args.port or (8080 if args.http else 8443)
    detected = lan_addresses()
    lan = args.host if args.host is not None else detected[:1]
    hosts = ["127.0.0.1", *(host for host in lan if host != "127.0.0.1")]
    context = None
    if not args.http:
        cert, key = certificate(lan)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
    servers = []
    for host in hosts:
        servers.append(TLSServer((host, port), Handler, context) if context else http.server.ThreadingHTTPServer((host, port), Handler))
    scheme = "https" if context else "http"
    print("serving the harness only: index.html, harness.js, knz-web.js and pkg-{webgpu,webgl2}/knz_ffi{.js,_bg.wasm}")
    print("the page reads the picked file in the browser and uploads nothing")
    print(f"  this machine: {scheme}://localhost:{port}/")
    for host in hosts[1:]:
        print(f"  network:      {scheme}://{host}:{port}/")
    if len(hosts) == 1:
        print("  no LAN address found: localhost only (pass --host ADDRESS)")
    if context:
        print("  self-signed certificate: accept the warning once on each device")
    else:
        print("  plain HTTP: other devices get WebGL2 only (WebGPU needs a secure context)")
    for server in servers[1:]:
        threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        servers[0].serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
