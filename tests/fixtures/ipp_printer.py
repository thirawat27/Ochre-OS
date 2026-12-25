"""A small network printer (IPP over HTTP) for the Ochre test suite.

Listens on 127.0.0.1 (the guest reaches it as 10.0.2.2) on a free port, prints
`IPP_PORT=<port>` and then `ready`. `/ipp/print` reads PDF, `/ipp/raster` only
takes PWG Raster. A job whose document is not of the kind that it says is
refused, so the guest sees the error.
"""
import http.server
import socketserver
import struct
import sys

PRINT_JOB, GET_ATTRIBUTES = 0x0002, 0x000B
OK, BAD_FORMAT, NO_OPERATION = 0x0000, 0x040A, 0x0501
STARTS = {"application/pdf": b"%PDF-", "image/pwg-raster": b"RaS2PwgRaster\0"}


def value(tag, name, data):
    name = name.encode()
    return struct.pack(">BH", tag, len(name)) + name + struct.pack(">H", len(data)) + data


def read(body):
    """The operation, the attributes and the document of a request."""
    operation = struct.unpack(">H", body[2:4])[0]
    at, last, values = 8, "", {}
    while body[at] != 3:
        if body[at] < 0x10:
            at += 1
            continue
        at += 1
        parts = []
        for _ in range(2):
            size = struct.unpack(">H", body[at : at + 2])[0]
            parts.append(body[at + 2 : at + 2 + size])
            at += 2 + size
        last = parts[0].decode() or last
        values.setdefault(last, []).append(parts[1])
    return operation, values, body[at + 1 :]


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_POST(self):
        operation, values, document = read(self.rfile.read(int(self.headers["Content-Length"])))
        kind = "image/pwg-raster" if self.path == "/ipp/raster" else "application/pdf"
        status, more = OK, b""
        if operation == GET_ATTRIBUTES:
            more = value(0x42, "printer-name", b"Test Printer") + value(0x49, "document-format-supported", kind.encode())
        elif operation == PRINT_JOB:
            named = values["document-format"][0].decode()
            if named != kind or not document.startswith(STARTS[kind]):
                status = BAD_FORMAT
            more = value(0x21, "job-id", struct.pack(">i", 1)) + value(0x23, "job-state", struct.pack(">i", 5))
            sys.stderr.write(f"ipp_printer: {named}, {len(document)} bytes, status {status:#06x}\n")
        else:
            status = NO_OPERATION
        body = b"\x02\x00" + struct.pack(">H", status) + b"\0\0\0\1\x01"
        body += value(0x47, "attributes-charset", b"utf-8") + value(0x48, "attributes-natural-language", b"en")
        body += b"\x04" + more + b"\x03"
        self.send_response(200)
        self.send_header("Content-Type", "application/ipp")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, fmt, *args):
        sys.stderr.write("ipp_printer: " + (fmt % args) + "\n")


def main():
    socketserver.ThreadingTCPServer.allow_reuse_address = True
    with socketserver.ThreadingTCPServer(("127.0.0.1", 0), Handler) as srv:
        print(f"IPP_PORT={srv.server_address[1]}", flush=True)
        print("ready", flush=True)
        srv.serve_forever()


if __name__ == "__main__":
    main()
