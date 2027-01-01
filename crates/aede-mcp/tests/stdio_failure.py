"""Broken response pipes must retire the MCP connection and its owned work."""
import json
import os
from pathlib import Path
import select
import signal
import socket
import subprocess
import tempfile
import time


def verify_broken_output(binary, environment, local, stalled=False):
    with tempfile.TemporaryDirectory(prefix="aede-mcp-output-") as directory:
        root = Path(directory)
        state = root / "fixture.json"
        env = {key: value for key, value in environment.items() if not key.startswith("AEDE_MCP_")}
        if local:
            env.update(AEDE_MCP_DATA=directory,
                       AEDE_MCP_CLI=str(Path(__file__).with_name("signal_cli_fixture.py").resolve()),
                       AEDE_MCP_SIGNAL_FIXTURE=str(state))
        else:
            env.update(AEDE_MCP_URL="http://127.0.0.1:1", AEDE_MCP_TOKEN_FILE=str(root / "session"))
        process = subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                   stderr=subprocess.PIPE, text=True, env=env)
        child = None

        def write(value):
            process.stdin.write(json.dumps(value) + "\n")
            process.stdin.flush()

        def call(sequence, method, params):
            write(dict(jsonrpc="2.0", id=sequence, method=method, params=params))
            assert select.select([process.stdout], [], [], 5)[0], "Missing fixture response"
            return json.loads(process.stdout.readline())["result"]

        try:
            call(1, "initialize", dict(protocolVersion="2025-11-25", capabilities={},
                                      clientInfo=dict(name="broken-output-test", version="1")))
            write(dict(jsonrpc="2.0", method="notifications/initialized"))
            if local:
                result = call(2, "tools/call", dict(name="aede_command", arguments=dict(arguments=["verbose" if stalled else "fixture"])))
                assert not result.get("isError"), result
                deadline = time.monotonic() + 5
                while not state.exists():
                    assert time.monotonic() < deadline, "Fixture did not start"
                    time.sleep(0.01)
                child = json.loads(state.read_text())
            if stalled:
                job = json.loads(result["content"][0]["text"])["job"]
                # Wait until the job snapshot is larger than a pipe. Leave the
                # reader open without draining the next response, then send EOF.
                while True:
                    params = dict(name="aede_job", arguments=dict(job=job))
                    snapshot = call(3, "tools/call", params)
                    if json.loads(snapshot["content"][0]["text"])["stdout"]["bytes"] >= 240000:
                        break
                    assert time.monotonic() < deadline
                write(dict(jsonrpc="2.0", id=4, method="tools/call", params=params))
                assert select.select([process.stdout], [], [], 5)[0]
                process.stdin.close()
            else:
                process.stdout.close()
                write(dict(jsonrpc="2.0", id=3, method="tools/list", params={}))
            try:
                process.wait(timeout=8 if stalled else 5)
            except subprocess.TimeoutExpired:
                raise AssertionError("MCP survived loss of its client") from None
            if child:
                with socket.socket() as probe:
                    probe.settimeout(0.2)
                    assert probe.connect_ex(("127.0.0.1", child["port"])) != 0, "Owned task survived broken output"
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
            process.stdin.close()
            process.stdout.close()
            process.stderr.close()
            if child:
                try:
                    os.killpg(child["pid"], signal.SIGKILL)
                except ProcessLookupError:
                    pass
