"""Local Windows integration checks. One elevation prompt for kernel events."""
import json
from pathlib import Path
import socket
import subprocess
import tempfile
import time


def record(mode, target, action):
    with subprocess.Popen(
        [str(Path("BeamBench-Observe.exe").resolve()), mode, "4"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8"
    ) as child:
        child.stdin.write(target + "\n")
        child.stdin.close()
        assert child.stdout.readline().strip() == "READY"
        action()
        result = child.stdout.read()
        assert child.wait() == 0 and target not in result
        return json.loads(result)


with tempfile.TemporaryDirectory() as directory:
    file = Path(directory) / "private.txt"

    def create():
        file.write_bytes(b"x" * 14)
        time.sleep(.5)
        file.write_bytes(b"y" * 120)

    changes = record("file", directory, create)
    assert file.name not in json.dumps(changes)
    assert [s["length"] for s in changes["samples"] if s["length"]] == [14, 120]

with socket.socket() as server, socket.socket(type=socket.SOCK_DGRAM) as udp, \
        socket.socket(type=socket.SOCK_DGRAM) as sender:
    server.bind(("127.0.0.1", 0))
    server.listen()
    address = server.getsockname()
    udp.bind(address)
    sender.settimeout(1)

    def echo():
        with socket.create_connection(address) as client, server.accept()[0] as peer:
            for _ in range(3):
                sender.sendto(b"u" * 17, address)
                _, addr = udp.recvfrom(100)
                udp.sendto(b"v" * 19, addr)
                sender.recvfrom(100)
                client.sendall(b"x" * 33)
                peer.recv(100)
                peer.sendall(b"y" * 21)
                client.recv(100)
                time.sleep(.25)

    events = record("network", "127.0.0.1:" + str(address[1]), echo)
    assert events["count"] == 12 and events["inbound"] == 6 and events["bytes"] == 270
    assert sorted((s["endpoint"], s["length"]) for s in events["samples"]) == \
        sorted([(1, 17), (129, 19), (0, 33), (128, 21)] * 3)
print("Folder and local TCP/UDP checks passed.")
