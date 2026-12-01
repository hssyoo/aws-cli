"""A stand-in CLI for `cargo xtask diff --self-test`, which drives the
capture's paths the real CLI's happy path leaves alone (`standin.jsonl`):

- `sleep SECONDS`: outlives its timeout;
- `env`: prints its environment, a `NAME=value` line each, sorted;
- `get COUNT`: sends COUNT requests through the proxy (HTTPS_PROXY, trusting
  AWS_CA_BUNDLE), a connection each, printing each reply's status and body,
  or `closed` for a connection closed unanswered;
- `chunked`: sends through the proxy a body of two chunks, `hel` and `lo`;
- `malformed`: sends through the proxy a request the stub cannot parse;
- `uuid`: sends through the proxy a request whose `X-Token` header is a
  fresh version 4 UUID, as an idempotency token bound to a header is;
- `imds`: fetches credentials from AWS_EC2_METADATA_SERVICE_ENDPOINT
  (IMDSv2: a token, the role, its credentials), then once more without
  the token, printing each status and body;
- `container`: fetches AWS_CONTAINER_CREDENTIALS_FULL_URI, printing the
  status and body;
- `write`: leaves in its working directory a binary file `out.bin`, a
  JSON file `d/nested.json`, an empty directory `empty`, a symlink `link`
  to `out.bin`, and `fresh.txt`, twelve fresh digits; and `leaked` when
  `out.bin` was there before it ran;
- `write-big BYTES`: leaves a file of BYTES zero bytes, `big.bin`.

It uses the standard library alone, on the host's python3.
"""

from __future__ import annotations

import http.client
import os
import ssl
import sys
import time
import urllib.parse
import uuid
from typing import Final

HOST: Final = "standin.example.com"


def proxied() -> http.client.HTTPSConnection:
    proxy = urllib.parse.urlsplit(os.environ["HTTPS_PROXY"])
    context = ssl.create_default_context(cafile=os.environ["AWS_CA_BUNDLE"])
    connection = http.client.HTTPSConnection(
        proxy.hostname or "", proxy.port, context=context, timeout=10
    )
    connection.set_tunnel(HOST, 443)
    return connection


def get(count: int) -> None:
    for index in range(count):
        connection = proxied()
        try:
            connection.request("GET", f"/{index}")
            response = connection.getresponse()
            print(response.status, response.read().decode())
        except (ConnectionError, http.client.HTTPException):
            print("closed")
        finally:
            connection.close()


def chunked() -> None:
    connection = proxied()
    connection.request("PUT", "/chunked", body=iter([b"hel", b"lo"]), encode_chunked=True)
    print(connection.getresponse().status)
    connection.close()


def malformed() -> None:
    connection = proxied()
    connection.connect()
    if connection.sock is not None:
        connection.sock.sendall(b"GET /a\xe9 HTTP/1.1\r\nHost: " + HOST.encode() + b"\r\n\r\n")
        connection.sock.recv(1024)
    connection.close()


def token() -> None:
    connection = proxied()
    connection.request("POST", "/token", headers={"X-Token": str(uuid.uuid4())})
    print(connection.getresponse().status)
    connection.close()


def fetch(url: str, method: str = "GET", headers: dict[str, str] | None = None) -> str:
    """`url`'s body, directly (no proxy), after printing its status and body."""
    parts = urllib.parse.urlsplit(url)
    connection = http.client.HTTPConnection(parts.hostname or "", parts.port, timeout=10)
    connection.request(method, parts.path, headers=headers or {})
    response = connection.getresponse()
    body = response.read().decode()
    connection.close()
    print(response.status, body)
    return body


def imds() -> None:
    endpoint = os.environ["AWS_EC2_METADATA_SERVICE_ENDPOINT"].rstrip("/")
    ttl = {"x-aws-ec2-metadata-token-ttl-seconds": "21600"}
    token = fetch(f"{endpoint}/latest/api/token", "PUT", ttl)
    path = f"{endpoint}/latest/meta-data/iam/security-credentials/"
    role = fetch(path, headers={"x-aws-ec2-metadata-token": token})
    fetch(path + role, headers={"x-aws-ec2-metadata-token": token})
    fetch(path)


def write() -> None:
    if os.path.lexists("out.bin"):
        open("leaked", "w").close()
    with open("out.bin", "wb") as stream:
        stream.write(b"\xff\x00bin")
    os.makedirs("d", exist_ok=True)
    with open("d/nested.json", "w") as stream:
        stream.write('{"a": 1}')
    os.makedirs("empty", exist_ok=True)
    if not os.path.lexists("link"):
        os.symlink("out.bin", "link")
    with open("fresh.txt", "w") as stream:
        stream.write(str(uuid.uuid4().int)[:12])


def main() -> None:
    command, *rest = sys.argv[1:]
    if command == "sleep":
        time.sleep(float(rest[0]))
    elif command == "env":
        for name in sorted(os.environ):
            print(f"{name}={os.environ[name]}")
    elif command == "get":
        get(int(rest[0]))
    elif command == "chunked":
        chunked()
    elif command == "malformed":
        malformed()
    elif command == "uuid":
        token()
    elif command == "imds":
        imds()
    elif command == "container":
        fetch(os.environ["AWS_CONTAINER_CREDENTIALS_FULL_URI"])
    elif command == "write":
        write()
    elif command == "write-big":
        with open("big.bin", "wb") as stream:
            stream.write(bytes(int(rest[0])))
    else:
        raise SystemExit(f"standin: unknown command {command}")


if __name__ == "__main__":
    main()
