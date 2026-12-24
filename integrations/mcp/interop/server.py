"""A made-up MCP server on the official Python SDK, for run.mjs:
python server.py stdio | sse <port> | json <port> (Streamable HTTP, answered
as an event stream or as JSON)."""

import sys

from mcp.server.mcpserver import MCPServer

server = MCPServer("fixture-py", version="1.0.0", instructions="Made up.")


@server.tool()
def add(a: int, b: int) -> int:
    "Adds"
    return a + b


@server.resource("note://fixed")
def fixed() -> str:
    "A fixed note"
    return "made up"


@server.resource("note://{name}")
def note(name: str) -> str:
    "A note by name"
    return name


if sys.argv[1] == "stdio":
    server.run()
else:
    server.run("streamable-http", port=int(sys.argv[2]), json_response=sys.argv[1] == "json")
