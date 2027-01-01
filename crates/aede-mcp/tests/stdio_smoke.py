"""Exercise both MCP profiles over stdio with a fictional HTTP account and real CLI."""
import hashlib
import http.server
import json
import os
from pathlib import Path
import queue
import re
import socket
import signal
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import parse_qs, urlsplit
import wave
from stdio_failure import verify_broken_output

binary, cli = map(lambda p: Path(p).resolve(), sys.argv[1:3])


class MCP:
    def __init__(self, env, protocol="2025-11-25", initialize=True):
        self.process = subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=subprocess.PIPE, text=True, env=env)
        self.replies, self.sequence = queue.Queue(), 0
        threading.Thread(target=self.read, daemon=True).start()
        self.errors = []
        threading.Thread(target=lambda: self.errors.extend(self.process.stderr), daemon=True).start()
        self.meta = {} if initialize else {
            "io.modelcontextprotocol/protocolVersion": protocol,
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": {"name": "portable-test", "version": "1"},
        }
        self.version = None
        if not initialize:
            return
        reply = self.send("initialize", {"protocolVersion": protocol, "capabilities": {},
                          "clientInfo": {"name": "local-test", "version": "1"}})
        assert reply["serverInfo"]["name"] == "aede-mcp", reply
        assert reply["protocolVersion"] == protocol, reply
        self.version = reply["serverInfo"]["version"]
        self.write({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def read(self):
        for line in self.process.stdout:
            self.replies.put(json.loads(line))  # Every stdout line must be MCP, never raw CLI output.

    def write(self, value):
        self.process.stdin.write(json.dumps(value) + "\n")
        self.process.stdin.flush()

    def send(self, method, params=None):
        self.sequence += 1
        parameters = dict(params or {})
        if self.meta:
            parameters["_meta"] = self.meta
        self.write({"jsonrpc": "2.0", "id": self.sequence, "method": method, "params": parameters})
        response = self.replies.get(timeout=15)
        assert response["id"] == self.sequence, response
        assert "result" in response, response
        return response["result"]

    def tool(self, name, arguments):
        result = self.send("tools/call", {"name": name, "arguments": arguments})
        assert not result.get("isError"), result
        return json.loads(result["content"][0]["text"])

    def command(self, arguments):
        result = self.tool("aede_command", {"arguments": arguments})
        deadline = time.monotonic() + 15
        while result["running"] or not result["input_complete"] or not all(result[key]["complete"] for key in ["stdout", "stderr"]):
            assert time.monotonic() < deadline, result
            time.sleep(0.01)
            result = self.tool("aede_job", {"job": result["job"]})
        return result

    def close(self):
        self.process.stdin.close()
        try:
            assert self.process.wait(timeout=6) == 0, self.errors
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
            raise AssertionError("MCP failed to stop after stdin closed")


def compatible_clients(env, names, tool, arguments):
    """Probe protocol shapes, not branded-client implementations or model quality."""
    for protocol in ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25", "2026-07-28"]:
        client = MCP(env, protocol=protocol, initialize=protocol != "2026-07-28")
        try:
            tools = client.send("tools/list")["tools"]
            assert {row["name"] for row in tools} == names, (protocol, tools)
            assert all(row["inputSchema"].get("type") == "object" for row in tools), protocol
            client.tool(tool, arguments)
        finally:
            client.close()


token, calls = "a" * 64, []
account = {"id": "local", "username": "reader", "role": "user", "enabled": True}


class Handler(http.server.BaseHTTPRequestHandler):
    session_reply = (200, account)
    catalogue_status = 200

    def do_GET(self):
        route = urlsplit(self.path)
        calls.append((route.path, parse_qs(route.query)))
        if self.headers.get("Authorization") != f"Bearer {token}":
            self.send_error(401)
            return
        if route.path == "/api/auth/v1/session":
            status, body = self.session_reply
        else:
            status = self.catalogue_status
            body = {"route": route.path, "query": parse_qs(route.query)}
        self.send_response(status)
        self.end_headers()
        if status != 204:
            self.wfile.write(json.dumps(body).encode())

    def log_message(self, *_args):
        pass


base_env = {k: v for k, v in os.environ.items() if not k.startswith("AEDE_MCP_")}
with tempfile.TemporaryDirectory() as directory, http.server.HTTPServer(("127.0.0.1", 0), Handler) as backend:
    worker = threading.Thread(target=backend.serve_forever, daemon=True)
    worker.start()
    token_file = Path(directory) / "session.token"
    token_file.write_text(token)
    token_file.chmod(0o600)
    env = dict(base_env, AEDE_MCP_URL=f"http://127.0.0.1:{backend.server_port}", AEDE_MCP_TOKEN_FILE=str(token_file))
    client = MCP(env)
    try:
        listed = client.send("tools/list")["tools"]
        account_tools = {"search_catalogue", "artist_discovery", "credit_coverage", "compare_editions"}
        assert {tool["name"] for tool in listed} == account_tools
        assert all(tool.get("annotations", {}).get("readOnlyHint") is True for tool in listed), listed
        client.tool("search_catalogue", {"query": "Jazz & Soul", "kind": "albums", "offset": 20})
        assert calls == [("/api/auth/v1/session", {}),
            ("/api/me/v1/global-search", {"q": ["Jazz & Soul"], "kind": ["albums"], "limit": ["20"], "offset": ["20"]})], calls
        client.tool("artist_discovery", {"reference": "artist:Echo & Co."})
        assert calls[-1] == ("/api/me/v1/presentation/artist-discovery", {"ref": ["artist:Echo & Co."]}), calls
        client.tool("credit_coverage", {"status": "waiting"})
        assert calls[-1] == ("/api/v1/credit-audit", {"limit": ["20"], "offset": ["0"], "status": ["waiting"]}), calls
        client.tool("compare_editions", {"reference": "release:one", "edition": "release:two"})
        assert calls[-1] == ("/api/v1/presentation/edition-comparison", {"ref": ["release:one"], "edition": ["release:two"]}), calls
        token_file.write_text("b" * 64)
        result = client.send("tools/call", {"name": "credit_coverage", "arguments": {}})
        assert result["isError"], result
        assert calls[-1] == ("/api/auth/v1/session", {}), calls
        token_file.write_text(token)
        compatible_clients(env, account_tools, "credit_coverage", {})
        for reply in [(204, None), (206, account), (200, None), (200, {}),
                      (200, dict(account, enabled=False)), (200, {"token": token})]:
            Handler.session_reply = reply
            count = len(calls)
            result = client.send("tools/call", {"name": "credit_coverage", "arguments": {}})
            assert result["isError"] and token not in str(result), reply[0]
            assert calls[count:] == [("/api/auth/v1/session", {})], calls[count:]
        Handler.session_reply = (200, account)
        for status in (204, 206):
            Handler.catalogue_status = status
            result = client.send("tools/call", {"name": "credit_coverage", "arguments": {}})
            assert result["isError"], result
    finally:
        client.close()
        backend.shutdown()
        worker.join()


def serve(client):
    job = client.tool("aede_command", {"arguments": ["serve", "--port=0"]})
    deadline = time.monotonic() + 10
    while True:
        assert job["running"], job
        match = re.search(r"http://127\.0\.0\.1:(\d+)", job["stdout"]["text"] + job["stderr"]["text"])
        if match:
            port = int(match[1])
            with socket.create_connection(("127.0.0.1", port), timeout=1):
                return job["job"], port
        assert time.monotonic() < deadline, job
        time.sleep(0.02)
        job = client.tool("aede_job", {"job": job["job"]})


def closed(port):
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=1):
            raise AssertionError("Owned CLI server survived cleanup")
    except ConnectionRefusedError:
        pass


with tempfile.TemporaryDirectory() as directory:
    root = Path(directory)
    data, music = root / "catalogue", root / "Music with spaces"
    music.mkdir()
    song = music / "literal ; $(no shell).wav"
    with wave.open(str(song), "wb") as audio:
        audio.setparams((1, 2, 8000, 0, "NONE", "not compressed"))
        audio.writeframes(b"\0\0" * 400)
    original = hashlib.sha256(song.read_bytes()).digest()
    client = MCP(dict(base_env, AEDE_MCP_DATA=str(data), AEDE_MCP_CLI=str(cli)))
    try:
        listed = {t["name"]: t for t in client.send("tools/list")["tools"]}
        assert set(listed) == {"aede_command", "aede_job", "aede_stop", "phemios_control", "phemios_application"}, listed
        assert listed["aede_command"]["annotations"]["destructiveHint"] is True
        assert listed["aede_job"]["annotations"]["readOnlyHint"] is True
        assert json.loads(client.command(["--version", "--json"])["stdout"]["text"])["aede"] == client.version
        help_result = client.command(["help"])
        assert help_result["success"] and "COMMANDS" in help_result["stdout"]["text"]
        assert client.command(["scan", str(music), "--json"])["success"]
        for arguments in [["stats", "--json"], ["query", 'title:"literal;$(echo nope)"', "--json"], ["stats", "--nonexistent"]]:
            direct = subprocess.run([cli, *arguments], env=dict(base_env, AEDE_HOME=str(data)), capture_output=True, text=True, timeout=10)
            result = client.command(arguments)
            assert result["stdout"]["text"] == direct.stdout, (arguments, result, direct.stdout)
            assert result["stderr"]["text"] == direct.stderr, (arguments, result, direct.stderr)
            assert result["exit_code"] == direct.returncode
        backup = root / "backup.json"
        assert client.command(["backup", str(backup)])["success"]
        assert backup.is_file()
        denied = client.send("tools/call", {"name": "aede_command", "arguments": {"arguments": ["--data=elsewhere", "stats"]}})
        assert denied["isError"], denied
        job, port = serve(client)
        assert client.tool("aede_stop", {"job": job})["stopped"]
        closed(port)
        _, port = serve(client)
        assert hashlib.sha256(song.read_bytes()).digest() == original
    finally:
        client.close()
    closed(port)

# Phémios mode relays into the application and refuses a second standalone player.
with tempfile.TemporaryDirectory() as directory, socket.socket() as listener:
    root = Path(directory)
    listener.bind(("127.0.0.1", 0))
    listener.listen(4)
    listener.settimeout(5)
    descriptor = root / "phemios-player.json"
    secret, player_calls, player_errors = "c" * 64, [], []
    descriptor.write_text(json.dumps({"version": 1, "address": f"127.0.0.1:{listener.getsockname()[1]}", "token": secret, "catalogue": str(root)}))
    descriptor.chmod(0o600)
    def receiver():
        try:
            for _ in range(12):
                connection, _ = listener.accept()
                with connection:
                    connection.settimeout(5)
                    incoming = json.loads(connection.makefile("rb").readline(16385))
                    assert incoming["token"] == secret
                    player_calls.append(incoming["request"])
                    connection.sendall((json.dumps({"ok": True, "result": {"player": "phemios", "status": "playing"}}) + "\n").encode())
        except Exception as error:
            player_errors.append(str(error))
    worker = threading.Thread(target=receiver, daemon=True)
    worker.start()
    client = MCP(dict(base_env, AEDE_MCP_DATA=str(root), AEDE_MCP_CLI=str(cli), AEDE_MCP_PHEMIOS=str(descriptor)))
    try:
        refused = client.send("tools/call", {"name": "aede_command", "arguments": {"arguments": ["play", "Example Album"]}})
        assert refused.get("isError") and "phemios_control" in refused["content"][0]["text"], refused
        for request in [{"action": "status"}, {"action": "play", "query": "Example Album"}, {"action": "pause"}]:
            assert client.tool("phemios_control", request)["player"] == "phemios"
        assert client.tool("phemios_application", {"command": {"type": "annotation", "reference": "release:example", "loved": True}})["player"] == "phemios"
        assert [row["action"] for row in player_calls] == ["status", "play", "pause", "application"], player_calls
        assert client.tool("phemios_application", {"command": {"type": "search", "kind": "albums", "query": "Example", "offset": 2, "limit": 5}})["player"] == "phemios"
        assert player_calls[-1]["command"]["query"] == "Example", player_calls
        assert player_calls[3]["command"]["type"] == "annotation" and player_calls[3]["command"]["loved"] is True, player_calls
        refused = client.send("tools/call", {"name": "phemios_application", "arguments": {"command": {"type": "volume", "value": 2}}})
        assert refused.get("isError"), refused
        for values in [{"display": ""}, {"sort": ""}, {"year": -1}]:
            refused = client.send("tools/call", {"name": "phemios_application", "arguments": {"command": {"type": "filters", "values": values}}})
            assert refused.get("isError"), refused
        assert len(player_calls) == 5, "Invalid filters reached the application"
        requested = {"type": "file_tags", "operation": "review"}
        assert client.tool("phemios_application", {"command": requested})["player"] == "phemios"
        assert player_calls[-1]["command"]["operation"] == "review"
        for command in [dict(requested, approval_password="fixture"), dict(requested, operation="write")]:
            refused = client.send("tools/call", {"name": "phemios_application", "arguments": {"command": command}})
            assert refused.get("isError"), refused
        assert len(player_calls) == 6, "A forbidden tag operation reached the application"
        collection = "collection:collection-" + "a" * 64
        assert client.tool("phemios_control", {"action": "play", "reference": collection})["player"] == "phemios"
        assert player_calls[-1]["reference"] == collection
        invalid = client.send("tools/call", {"name": "phemios_control", "arguments": {"action": "play", "reference": "collection:Name"}})
        assert invalid.get("isError") and len(player_calls) == 7, invalid
        compatible_clients(dict(base_env, AEDE_MCP_DATA=str(root), AEDE_MCP_CLI=str(cli), AEDE_MCP_PHEMIOS=str(descriptor)),
            {"aede_command", "aede_job", "aede_stop", "phemios_control", "phemios_application"},
            "phemios_application", {"command": {"type": "capabilities"}})
        assert len(player_calls) == 12 and all(row["command"]["type"] == "capabilities" for row in player_calls[7:]), player_calls
    finally:
        client.close()
        worker.join(timeout=6)
    assert not worker.is_alive() and not player_errors, player_errors

# Claude Code and other launchers can signal the companion before closing stdin.
if os.name == "posix":
    for stop_signal in [signal.SIGINT, signal.SIGTERM]:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            state_file = root / "fixture.json"
            fixture = Path(__file__).with_name("signal_cli_fixture.py").resolve()
            client = MCP(dict(base_env, AEDE_MCP_DATA=str(root), AEDE_MCP_CLI=str(fixture), AEDE_MCP_SIGNAL_FIXTURE=str(state_file)))
            child = None
            try:
                assert client.tool("aede_command", {"arguments": ["fixture"]})["running"]
                deadline = time.monotonic() + 5
                while not state_file.exists():
                    assert time.monotonic() < deadline, "Fixture did not start"
                    time.sleep(0.01)
                child = json.loads(state_file.read_text())
                client.process.send_signal(stop_signal)
                assert client.process.wait(timeout=2) == 0, "Signal shutdown bypassed owned-job cleanup"
                closed(child["port"])
            finally:
                if client.process.poll() is None:
                    client.process.kill()
                    client.process.wait()
                client.process.stdin.close()
                if child:
                    try:
                        os.killpg(child["pid"], signal.SIGKILL)
                    except ProcessLookupError:
                        pass

# Response-pipe failure retires both profiles, including owned local work.
if os.name == "posix":
    for local in [True, False]:
        verify_broken_output(binary, base_env, local)
    verify_broken_output(binary, base_env, True, stalled=True)

# A delegated CLI worker may have a forced catalogue and simulated TTY.
# These inherited settings cannot be used for a standalone MCP launcher.
with tempfile.TemporaryDirectory() as directory:
    env = dict(base_env, AEDE_MCP_CLI=str(cli), AEDE_MCP_DATA=directory,
               AEDE_DELEGATED_CHILD="1", AEDE_DELEGATED_DATA_DIR=str(Path(directory) / "other"))
    refused = subprocess.run([binary], env=env, input="", capture_output=True, text=True, timeout=5)
    assert refused.returncode and "AEDE_DELEGATED_CHILD" in refused.stderr, refused

    if os.name == "posix":
        env = dict(base_env, AEDE_MCP_CLI=str(cli), AEDE_MCP_DATA=directory + "/\udcff")
        refused = subprocess.run([binary], env=env, input="", capture_output=True, text=True, timeout=5)
        assert refused.returncode and "AEDE_MCP_DATA" in refused.stderr, refused

# Conflicting profiles must fail before accepting a request or exposing CLI tools.
conflict = subprocess.run([binary], input="", capture_output=True, text=True,
    env=dict(base_env, AEDE_MCP_DATA=str(Path(tempfile.gettempdir())), AEDE_MCP_URL="http://127.0.0.1:1"), timeout=5)
assert conflict.returncode != 0 and not conflict.stdout
print("MCP profiles, five protocol revisions, account refusal, CLI parity, catalogue writes, owned Stop, disconnect/broken-output cleanup and Phémios relay verified.")
