#!/usr/bin/env python3
"""Disposable CLI process whose listening port exposes shutdown to the stdio test."""
import json
import os
from pathlib import Path
import socket
import sys
import time

with socket.socket() as listener:
    listener.bind(("127.0.0.1", 0))
    listener.listen(1)
    if sys.argv[1:] == ["verbose"]:
        print("x" * 240000, flush=True)
    state = Path(os.environ["AEDE_MCP_SIGNAL_FIXTURE"])
    pending = state.with_suffix(".tmp")
    pending.write_text(json.dumps({"pid": os.getpid(), "port": listener.getsockname()[1]}))
    pending.replace(state)
    time.sleep(30)
