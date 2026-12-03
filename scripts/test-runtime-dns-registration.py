#!/usr/bin/env python3
"""Exercise the system dnsmasq service on a disposable Linux client.

Pass the runtime CLI, runtime DNS port, live HTTPS URL, CA file, expected body,
and an unrelated DNS hostname served by the client's usual upstream.
"""
import http.client
from pathlib import Path
import socket
import ssl
import subprocess
import sys
from urllib.parse import urlsplit

runtime, dns_port, endpoint, ca, body, upstream = sys.argv[1:]
url = urlsplit(endpoint)
assert url.scheme == "https" and url.hostname.endswith((".localhost", ".codeyard.local"))
assert not Path("/etc/dnsmasq.d/codeyard-localhost.conf").exists()


def addresses(host):
    try:
        return {a[4][0] for a in socket.getaddrinfo(host, 0, type=socket.SOCK_STREAM)}
    except socket.gaierror as exc:
        if exc.errno != socket.EAI_NONAME:
            raise
        return set()


def cli(*args):
    subprocess.run([runtime, "domains", "dns", *args], check=True, timeout=60)


baseline = addresses(upstream)
assert baseline and not addresses(url.hostname)
try:
    for _ in range(2):
        cli("register", dns_port)
        assert addresses(upstream) == baseline
        assert addresses(url.hostname) == {"127.0.0.1", "::1"}
        with_ssl = ssl.create_default_context(cafile=ca)
        connection = http.client.HTTPSConnection(url.hostname, url.port, context=with_ssl, timeout=5)
        try:
            connection.request("GET", url.path or "/")
            reply = connection.getresponse()
            assert reply.status == 200 and reply.read().decode().strip() == body
        finally:
            connection.close()
finally:
    cli("unregister")
cli("unregister")
assert not addresses(url.hostname) and addresses(upstream) == baseline
print("dnsmasq system resolution, HTTPS, unrelated upstream and removal verified")
