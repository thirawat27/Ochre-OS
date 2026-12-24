"""Tries the web server in the guest: ordinary requests, wrong ones, many clients and slow ones.

Usage: web_client.py PORT
Exits non-zero (failing the case's `host` step) at the first wrong answer.
"""
import socket
import struct
import sys
import time

PORT = int(sys.argv[1])
INDEX = b"<h1>served by Ochre</h1>\n"
BIG = bytes(i % 251 for i in range(3_000_000))


def connect(timeout=30):
    # The port is QEMU's, which has few places for clients that come at once. Windows refuses the
    # others, before the guest hears of them; elsewhere they wait.
    for _ in range(100):
        try:
            return socket.create_connection(("127.0.0.1", PORT), timeout=timeout)
        except ConnectionRefusedError:
            time.sleep(0.1)
    return socket.create_connection(("127.0.0.1", PORT), timeout=timeout)


def answer(c, head_only=False):
    """One answer from connection `c`: status, headers, body."""
    got = b""
    while b"\r\n\r\n" not in got:
        part = c.recv(65536)
        if not part:
            return 0, {}, got
        got += part
    head, body = got.split(b"\r\n\r\n", 1)
    lines = head.decode().split("\r\n")
    headers = {k.lower(): v for k, v in (line.split(": ", 1) for line in lines[1:])}
    size = 0 if head_only else int(headers.get("content-length", 0))
    while len(body) < size:
        part = c.recv(65536)
        if not part:
            break
        body += part
    return int(lines[0].split()[1]), headers, body


def ask(target, more="", method="GET"):
    with connect() as c:
        c.sendall(f"{method} {target} HTTP/1.1\r\nHost: x\r\n{more}\r\n".encode())
        return answer(c, method == "HEAD")


def check(name, ok):
    print(name, "ok" if ok else "FAILED", flush=True)
    if not ok:
        sys.exit(1)


def ordinary():
    status, headers, body = ask("/")
    check("index", status == 200 and body == INDEX and headers["content-type"].startswith("text/html"))
    status, again, _ = ask("/", f"If-Modified-Since: {headers['last-modified']}\r\n")
    check("not modified", status == 304)
    status, headers, body = ask("/", method="HEAD")
    check("head", status == 200 and body == b"" and headers["content-length"] == str(len(INDEX)))
    status, _, body = ask("/big.bin")
    check("3 MB", status == 200 and body == BIG)
    status, headers, body = ask("/big.bin", "Range: bytes=1000000-1000099\r\n")
    check("range", status == 206 and body == BIG[1000000:1000100] and headers["content-range"] == "bytes 1000000-1000099/3000000")
    check("range past the end", ask("/big.bin", "Range: bytes=3000000-\r\n")[0] == 416)
    status, headers, _ = ask("/sub")
    check("folder", status == 301 and headers["location"] == "/sub/")
    check("no listing", ask("/sub/")[0] == 403)
    with connect() as c:
        for _ in range(50):
            c.sendall(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
            if answer(c)[2] != INDEX:
                check("keep-alive", False)
        c.sendall(b"GET /none HTTP/1.1\r\nHost: x\r\n\r\n" * 20)
        got = b""
        while got.count(b"HTTP/1.1 404") < 20:
            part = c.recv(65536)
            if not part:
                break
            got += part
        check("50 on one connection, and 20 at once", got.count(b"HTTP/1.1 404") == 20)


def hostile():
    for target in ["/../outside.txt", "/%2e%2e/outside.txt", "/..%2foutside.txt", "/%2e%2e%2foutside.txt", "/sub/../../outside.txt", "/%252e%252e/outside.txt",
                   "/link.txt", "/out/outside.txt", "/.hidden", "/%2ehidden", "//home/outside.txt", "/index.html%00.txt", "/..\\outside.txt"]:
        status, _, body = ask(target)
        check(f"refused {target}", status in (400, 404) and b"secret" not in body)
    check("post", ask("/", "Content-Length: 3\r\n", "POST")[0] == 405)
    for name, text, want in [
        ("no host", b"GET / HTTP/1.1\r\n\r\n", 400),
        ("rubbish", bytes(range(256)) + b"\r\n\r\n", 400),
        ("long line", b"GET /" + b"a" * 20000, 414),
        ("long headers", b"GET / HTTP/1.1\r\nHost: x\r\nA: " + b"b" * 20000, 431),
        ("version", b"GET / HTTP/3.0\r\n\r\n", 505),
    ]:
        with connect() as c:
            c.sendall(text)
            check(name, answer(c)[0] == want)


def reset(c):
    """Ends a connection with a reset instead of an orderly end."""
    c.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("hh" if sys.platform == "win32" else "ii", 1, 0))
    c.close()


def many():
    for _ in range(300):
        reset(connect())
    check("after 300 that vanished", ask("/")[2] == INDEX)
    # More that say nothing than there are places.
    mute = [connect() for _ in range(300)]
    began = time.time()
    check(f"beside 300 that say nothing", ask("/")[2] == INDEX)
    print("  answered after %.1f s" % (time.time() - began))
    # Some that ask for much and read nothing, and one that sends a letter at a time.
    greedy = [connect() for _ in range(20)]
    for c in greedy:
        c.sendall(b"GET /big.bin HTTP/1.1\r\nHost: x\r\n\r\n")
    slow = connect()
    for b in b"GET / HT":
        slow.sendall(bytes([b]))
        time.sleep(0.2)
    check("beside slow ones", ask("/big.bin")[2] == BIG)
    began = time.time()
    status = answer(slow)[0]
    took = time.time() - began
    check("the slow one was let go after %.0f s" % took, status in (0, 408) and took < 20)
    for c in mute + greedy + [slow]:
        c.close()
    # Each asks as soon as it is connected: QEMU on Windows serves about 64 connections at a time and
    # lets the others wait, longer than the server waits for a request.
    at_once = []
    for _ in range(150):
        at_once.append(connect())
        at_once[-1].sendall(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
    began = time.time()
    wrong = []
    for i, c in enumerate(at_once):
        try:
            got = answer(c)
        except OSError as e:
            got = e
        if isinstance(got, OSError) or got[2] != INDEX:
            wrong.append(f"  {i} from port {c.getsockname()[1]} after {time.time() - began:.1f} s: {got!r}")
    print(*wrong[:5], sep="\n", end="\n" if wrong else "")
    check(f"150 at once, {len(wrong)} wrong", not wrong)
    for c in at_once:
        c.close()


ordinary()
hostile()
many()
ordinary()
print("web client: all ok")
