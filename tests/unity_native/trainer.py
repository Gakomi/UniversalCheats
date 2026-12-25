"""A stand-in for the trainer: accepts the bridge and speaks its protocol.

Used by test_mock.py and probe.py. Python 3 standard library only.
"""
import json
import socket
import time

PORT = 18492
TOKEN = "/" + "0123456789abcdef" * 3


class Trainer:
    def __init__(self, token=TOKEN):
        self.token = token
        self.server = socket.socket()
        self.server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.server.bind(("127.0.0.1", PORT))
        self.server.listen()
        self.socket = None
        self.state = {}
        self.beats = self.snapshots = 0

    def accept(self, timeout=60):
        self.server.settimeout(timeout)
        self.socket, _ = self.server.accept()
        self.socket.settimeout(0.05)
        self.buffer = b""
        end = time.time() + 5
        while b"\n" not in self.buffer and time.time() < end:
            self._read()
        line, self.buffer = self.buffer.split(b"\n", 1)
        assert line.decode() == self.token, line

    def close(self):
        self.socket.close()
        self.socket = None

    def _read(self):
        try:
            data = self.socket.recv(1 << 20)
        except socket.timeout:
            return
        if not data:
            raise ConnectionError("the game closed the connection")
        self.buffer += data

    def poll(self):
        """Reads for a moment. Returns the number of new snapshots."""
        self._read()
        *lines, self.buffer = self.buffer.split(b"\n")
        fresh = 0
        for line in lines:
            message = json.loads(line)
            if message["type"] == "beat":
                self.beats += 1
                continue
            assert message["type"] == "unity", message
            self.state = message["unity"]
            self.size = len(line)
            self.snapshots += 1
            fresh += 1
        return fresh

    def wait(self, test=None, timeout=30, what=""):
        """Waits for a snapshot that passes a test, or for the second next one."""
        end = time.time() + timeout
        seen = 0
        while time.time() < end:
            fresh = self.poll()
            seen += fresh
            if fresh and (test(self.state) if test else seen >= 2):
                return self.state
        short = {k: v for k, v in self.state.items() if k != "rows"}
        raise TimeoutError(f"{what or 'snapshot'} did not come; last: {short}, {len(self.state.get('rows', []))} rows")

    def raw(self, *messages):
        self.socket.settimeout(10)
        self.socket.sendall("".join(json.dumps(m) + "\n" for m in messages).encode())
        self.socket.settimeout(0.05)

    def send(self, action, id="", kind="", value="", op=None):
        message = {"type": "unity", "action": action, "id": id, "kind": kind, "value": value}
        self.raw({"op": op, **message} if op else message)

    def rows(self, group, name=None):
        return [r for r in self.state["rows"] if r["group"] == group and (name is None or r["name"] == name)]

    def ask(self, *texts):
        """Sends scans such as "first exact 100 class=Hero" at once, see src/scan.rs."""
        requests = []
        for text in texts:
            request = {"cmd": "scan", "scope": "field", "mode": "exact", "value": "", "tolerance": "", "kind": "", "object": "",
                       "class": "", "field": "", "limit": 0}
            for i, word in enumerate(text.split(" ")):
                name, found, value = word.partition("=")
                request[name if found else ("step", "mode", "value")[i]] = value if found else word
            requests.append({**request, "limit": int(request["limit"])})
        self.raw(*requests)

    def new_scan(self):
        self.ask("new")
        self.wait(lambda s: s["scan"]["generation"] == 0 and not s["searching"], 10, "new scan")
        assert self.state["matches"] == 0

    def scan(self, text, timeout=120):
        """Runs a scan and returns (matches, seconds)."""
        if text.startswith("first"):
            self.new_scan()
        generation = self.state["scan"]["generation"] + 1
        start = time.time()
        self.ask(text)
        self.wait(lambda s: s["scan"]["generation"] == generation and not s["searching"], timeout, text)
        return self.state["matches"], time.time() - start
