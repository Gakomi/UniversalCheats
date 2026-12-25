"""Starts the installed test app and passes its answers on."""
import socket
import subprocess
import sys
import threading

PACKAGE = "io.github.gakomi.cocostest"

server = socket.socket()
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
server.bind(("127.0.0.1", 18493))
server.listen()
server.settimeout(20)
subprocess.run(["adb", "shell", "am", "force-stop", PACKAGE], check=True)
subprocess.run(
    ["adb", "shell", "am", "start", "-W", "-n", f"{PACKAGE}/org.cocos2dx.lib.Cocos2dxActivity"],
    check=True, stdout=subprocess.DEVNULL,
)
app, _ = server.accept()


def listen():
    for line in app.makefile("r"):
        print(line, end="", flush=True)


threading.Thread(target=listen, daemon=True).start()
for line in sys.stdin:
    app.sendall(line.encode())
