"""Runs the real plugins in the real gateway, in front of a real gRPC server.

Usage: python3 test/end_to_end.py [--program ../engine/target/release/limentin]

Needs the Python package grpcio, best in a virtual environment, and what `./build.sh` makes.
"""

from __future__ import annotations

import argparse
import base64
import gzip
import http.client
import json
import socket
import struct
import subprocess
import tempfile
import threading
import time
from concurrent import futures
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import grpc
from google.protobuf import descriptor_pb2, descriptor_pool, message_factory

HERE = Path(__file__).resolve().parent.parent
BUILT = HERE / "target/wasm32-wasip2/release"
SHOP = HERE / "json-to-grpc/test/shop.pb"
PAGE = "<a href='http://old.test/a'>http://old.test</a>\n" * 2000

CONFIG = """\
[[virtual_servers]]
name = "web"
listen = "127.0.0.1:{gateway}"
routes = [
  {{ path = "/pages", pool = "web", rules = [{{ plugin = "replace-text" }}] }},
  {{ path = "/keys-only", pool = "web", rules = [{{ plugin = "api-key" }}] }},
  {{ path = "/chat", pool = "web", rules = [{{ plugin = "mask-words" }}] }},
  {{ path = "/old", pool = "web", rules = [{{ plugin = "rewrite" }}] }},
  {{ path = "/", pool = "shop", rules = [{{ plugin = ["grpc-web", "json-to-grpc"] }}] }},
]

# gRPC comes without TLS here.
[[listeners]]
address = "127.0.0.1:{gateway}"
http2 = true

[[pools]]
name = "web"
servers = ["127.0.0.1:{web}"]

[[pools]]
name = "shop"
servers = ["127.0.0.1:{shop}"]
http2 = true

[[plugins]]
name = "replace-text"
file = "{built}/replace_text.wasm"

[plugins.settings]
replace = [{{ find = "http://old.test", with = "https://new.example" }}]

[[plugins]]
name = "api-key"
file = "{built}/api_key.wasm"
pools = ["web"]
settings = {{ pool = "web", seconds = 60 }}

[[plugins]]
name = "mask-words"
file = "{built}/mask_words.wasm"
settings = {{ words = ["secret"] }}

[[plugins]]
name = "rewrite"
file = "{built}/rewrite.wasm"

[[plugins]]
name = "grpc-web"
file = "{built}/grpc_web.wasm"
settings = {{ origins = ["https://shop.example"] }}

[[plugins]]
name = "json-to-grpc"
file = "{built}/json_to_grpc.wasm"
files = {{ descriptors = "{descriptors}" }}
"""

keys_asked: list[str] = []


def shop_types() -> dict[str, type]:
    files = descriptor_pb2.FileDescriptorSet.FromString(SHOP.read_bytes())
    pool = descriptor_pool.DescriptorPool()
    for file in files.file:
        pool.Add(file)
    names = ["Item", "GetRequest", "PutRequest", "BuyRequest"]
    find = pool.FindMessageTypeByName
    return {name: message_factory.GetMessageClass(find(f"shop.v1.{name}")) for name in names}


TYPES = shop_types()


def item(name: str, price: float = 0) -> object:
    return TYPES["Item"](name=name, price=price)


def get(request, context):
    if request.id == "none":
        context.abort(grpc.StatusCode.NOT_FOUND, "no such café")
    kept = dict(context.invocation_metadata())
    return item(f"{request.id} {','.join(request.tags)} {kept.get('x-tenant', '')}", 2.5)


def list_items(request, context):
    for number in range(request.limit):
        yield item(f"item {number}")
    if request.id == "broken":
        context.abort(grpc.StatusCode.INTERNAL, "the shelf fell over")


def start_shop() -> tuple[grpc.Server, int]:
    def one(handler, request: str, make=grpc.unary_unary_rpc_method_handler):
        read, write = TYPES[request].FromString, TYPES["Item"].SerializeToString
        return make(handler, request_deserializer=read, response_serializer=write)

    methods = {
        "Get": one(get, "GetRequest"),
        "Put": one(lambda request, _: request.item, "PutRequest"),
        "Buy": one(lambda request, _: item(f"{request.count} of {request.id}"), "BuyRequest"),
        "List": one(list_items, "GetRequest", grpc.unary_stream_rpc_method_handler),
    }
    server = grpc.server(futures.ThreadPoolExecutor(8))
    handler = grpc.method_handlers_generic_handler("shop.v1.Shop", methods)
    server.add_generic_rpc_handlers((handler,))
    port = server.add_insecure_port("127.0.0.1:0")
    server.start()
    return server, port


def read_message(stream) -> bytes:
    head = stream.read(2)
    length = head[1] & 127
    mask = stream.read(4) if head[1] & 128 else bytes(4)
    return bytes(byte ^ mask[at % 4] for at, byte in enumerate(stream.read(length)))


class Web(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self) -> None:
        if self.headers.get("upgrade"):
            self.send_response(101)
            self.send_header("connection", "upgrade")
            self.send_header("upgrade", "websocket")
            self.end_headers()
            said = read_message(self.rfile)
            self.wfile.write(bytes([0x81, len(said)]) + said)
            self.close_connection = True
            return
        status, kind, body = 200, "text/plain", self.path.encode()
        if self.path.startswith("/keys/"):
            keys_asked.append(self.path)
            status, body = (200, b"ada\n") if self.path == "/keys/good" else (404, b"")
        elif self.path == "/pages/html":
            kind, body = "text/html; charset=utf-8", PAGE.encode()
        elif self.path == "/pages/text":
            body = PAGE.encode()
        elif self.path == "/keys-only":
            body = self.headers.get("x-user", "nobody").encode()
        self.send_response(status)
        # A browser that takes packed pages must get the changed one all the same.
        if self.path == "/pages/html" and "gzip" in self.headers.get("accept-encoding", ""):
            body = gzip.compress(body)
            self.send_header("content-encoding", "gzip")
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_: object) -> None:
        pass


class Test:
    def __init__(self, port: int) -> None:
        self.port = port
        self.wrong = 0

    def ask(self, method: str, path: str, body=None, headers=None):
        client = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        client.request(method, path, body, headers or {})
        answer = client.getresponse()
        return answer.status, answer.headers, answer.read()

    def say(self, what: str, got: object, wanted: object) -> None:
        fine = got == wanted
        self.wrong += not fine
        print(f"{'ok   ' if fine else 'WRONG'} {what}")
        if not fine:
            print(f"      got    {got!r:.300}\n      wanted {wanted!r:.300}")

    def replace_text(self) -> None:
        wanted = PAGE.replace("http://old.test", "https://new.example").encode()
        asks_packed = {"accept-encoding": "gzip"}
        _, _, body = self.ask("GET", "/pages/html", headers=asks_packed)
        self.say("replace-text changes a page of 98 KB", body, wanted)
        _, _, body = self.ask("GET", "/pages/text")
        self.say("replace-text leaves other types alone", body, PAGE.encode())

    def examples(self) -> None:
        self.say("rewrite", self.ask("GET", "/old/a?b=1")[2], b"/new/a?b=1")
        for key, wanted in [("good", (200, b"ada")), ("good", (200, b"ada")), ("bad", (401, None))]:
            headers = {"x-api-key": key, "x-user": "root"}
            status, _, body = self.ask("GET", "/keys-only", headers=headers)
            self.say(f"api-key with a {key} key", (status, wanted[1] and body), wanted)
        self.say("api-key without one", self.ask("GET", "/keys-only")[0], 401)
        self.say("api-key asks once per key", keys_asked, ["/keys/good", "/keys/bad"])
        with socket.create_connection(("127.0.0.1", self.port), timeout=10) as client:
            key = base64.b64encode(bytes(16)).decode()
            client.sendall(
                "GET /chat HTTP/1.1\r\nhost: a\r\nconnection: upgrade\r\nupgrade: websocket\r\n"
                f"sec-websocket-version: 13\r\nsec-websocket-key: {key}\r\n\r\n".encode()
            )
            stream = client.makefile("rb")
            while stream.readline().strip():
                pass
            said = b"my secret"
            client.sendall(bytes([0x81, 0x80 | len(said), 0, 0, 0, 0]) + said)
            self.say("mask-words", read_message(stream), b"my ******")

    def json(self) -> None:
        def ask(method: str, path: str, body: object = None, headers=None):
            body = None if body is None else json.dumps(body)
            status, _, answer = self.ask(method, path, body, headers)
            return status, [json.loads(line) for line in answer.splitlines()]

        tenant = {"x-tenant": "t1"}
        got = ask("GET", "/v1/items/a%2Fb?tags=x&tags=y", headers=tenant)
        self.say("json-to-grpc: GET", got, (200, [{"name": "a/b x,y t1", "price": 2.5}]))
        got = ask("PUT", "/v1/items/7", {"name": "tea", "price": 3})
        self.say("json-to-grpc: PUT", got, (200, [{"name": "tea", "price": 3.0}]))
        got = ask("POST", "/v1/items/7:buy", {"count": 2})
        self.say("json-to-grpc: POST with a verb", got, (200, [{"name": "2 of 7"}]))
        got = ask("POST", "/shop.v1.Shop/Get", {"id": "x"})
        self.say("json-to-grpc: by its name", got, (200, [{"name": "x  ", "price": 2.5}]))
        got = ask("GET", "/v1/items/none")
        self.say("json-to-grpc: not found", got, (404, [{"code": 5, "message": "no such café"}]))
        self.say("json-to-grpc: a wrong field", ask("GET", "/v1/items/1?x=1")[0], 400)
        self.say("json-to-grpc: a stream to the server", ask("POST", "/shop.v1.Shop/Fill", {})[0], 501)
        items = [{"name": f"item {number}"} for number in range(300)]
        self.say("json-to-grpc: a stream", ask("GET", "/v1/items?limit=300"), (200, items))
        error = {"error": {"code": 13, "message": "the shelf fell over"}}
        got = ask("GET", "/v1/items?limit=2&id=broken")
        self.say("json-to-grpc: a stream that fails", got, (200, [*items[:2], error]))

    def browsers(self) -> None:
        message = TYPES["GetRequest"](id="x").SerializeToString()
        frame = struct.pack(">BI", 0, len(message)) + message
        origin = {"origin": "https://shop.example", "x-grpc-web": "1"}
        for text in [False, True]:
            kind = "application/grpc-web-text" if text else "application/grpc-web+proto"
            body = base64.b64encode(frame) if text else frame
            headers = origin | {"content-type": kind, "accept": kind}
            status, headers, answer = self.ask("POST", "/shop.v1.Shop/Get", body, headers)
            # Each piece is packed by itself, so there can be `=` in the middle.
            if text:
                parts = [answer[at : at + 4] for at in range(0, len(answer), 4)]
                answer = b"".join(base64.b64decode(part) for part in parts)
            flag, length = struct.unpack(">BI", answer[:5])
            got = TYPES["Item"].FromString(answer[5 : 5 + length]).name
            last = answer[5 + length :]
            allowed = headers.get("access-control-allow-origin")
            wanted = (200, 0, "x  ", 0x80, True, "https://shop.example")
            got = (status, flag, got, last[0], b"grpc-status:0" in last.replace(b" ", b""), allowed)
            self.say(f"grpc-web: {kind}", got, wanted)
        headers = origin | {"access-control-request-method": "POST"}
        status, headers, _ = self.ask("OPTIONS", "/shop.v1.Shop/Get", headers=headers)
        got = (status, headers.get("access-control-allow-origin"))
        self.say("grpc-web: the question before", got, (204, "https://shop.example"))

    def real_grpc(self) -> None:
        options = [("grpc.enable_http_proxy", 0)]
        with grpc.insecure_channel(f"127.0.0.1:{self.port}", options) as channel:
            call = channel.unary_stream(
                "/shop.v1.Shop/List",
                request_serializer=TYPES["GetRequest"].SerializeToString,
                response_deserializer=TYPES["Item"].FromString,
            )
            names = [one.name for one in call(TYPES["GetRequest"](limit=3), timeout=10)]
        self.say("gRPC itself goes through as it is", names, ["item 0", "item 1", "item 2"])


def free_port() -> int:
    with socket.socket() as found:
        found.bind(("127.0.0.1", 0))
        return found.getsockname()[1]


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--program", default=HERE.parent / "engine/target/release/limentin")
    program = parser.parse_args().program
    web = ThreadingHTTPServer(("127.0.0.1", 0), Web)
    threading.Thread(target=web.serve_forever, daemon=True).start()
    shop, shop_port = start_shop()
    gateway = free_port()
    with tempfile.TemporaryDirectory() as folder:
        config = Path(folder, "limentin.toml")
        ports = {"gateway": gateway, "web": web.server_port, "shop": shop_port}
        config.write_text(CONFIG.format(built=BUILT, descriptors=SHOP, **ports))
        running = subprocess.Popen([program, "run", config])
        try:
            for _ in range(200):
                with socket.socket() as probe:
                    if probe.connect_ex(("127.0.0.1", gateway)) == 0:
                        break
                time.sleep(0.05)
            test = Test(gateway)
            for part in [test.replace_text, test.examples, test.json, test.browsers, test.real_grpc]:
                part()
        finally:
            running.terminate()
            running.wait(10)
            shop.stop(None)
    print("all fine" if not test.wrong else f"{test.wrong} wrong")
    return int(test.wrong > 0)


if __name__ == "__main__":
    raise SystemExit(main())
