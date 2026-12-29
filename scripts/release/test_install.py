"""Exercise the platform launcher on a real package in a private temporary home."""
from pathlib import Path
import http.client
import json
import os
import socket
import subprocess
import sys
import tempfile
import time

windows = os.name == "nt"
packages = Path(sys.argv[1]).resolve()
archive, = packages.glob("*.zip" if windows else "*.tar.gz")
checksum, = packages.glob("*.sha256")
installer = (["powershell.exe", "-NoProfile", "-File", "scripts/quick-start.ps1",
              "-Archive", archive, "-ChecksumFile", checksum, "-Yes", "-DownloadOnly"]
             if windows else ["sh", "scripts/quick-start.sh", "--archive", archive,
                              "--checksum-file", checksum, "--yes", "--download-only"])

with tempfile.TemporaryDirectory(prefix="Universus test ") as temp:
    root = Path(temp)
    env = dict(os.environ, UNIVERSUS_HOME=temp)
    if windows:
        # Windows PowerShell loads its own modules, even from a PowerShell 7 runner.
        env = {k:v for k,v in env.items() if k.lower() != "psmodulepath"}
    subprocess.run(installer, env=env, check=True, timeout=90, stdin=subprocess.DEVNULL)
    program, = (root / "bin").rglob("universus-local.exe" if windows else "universus-local")
    data = root / "example colony"
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    server = subprocess.Popen([program, "serve", "--data", data, "--port", str(port)])
    try:
        for attempt in range(100):
            if server.poll() is not None:
                raise RuntimeError("Solo server ended before startup")
            connection = http.client.HTTPConnection("127.0.0.1", port, timeout=3)
            try:
                connection.request("GET", "/api/state")
                response = connection.getresponse()
                if response.status != 200 or not json.loads(response.read()):
                    raise RuntimeError("No game state")
                break
            except ConnectionRefusedError:
                time.sleep(0.1)
            finally:
                connection.close()
        else:
            raise TimeoutError("No response from the installed game")
        json.loads((data / "colony.json").read_bytes())
        print("Verified local installation, HTTP state and JSON save")
    finally:
        server.terminate()
        server.wait(timeout=10)
