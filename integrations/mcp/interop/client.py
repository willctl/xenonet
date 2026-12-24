"""The official Python SDK's client against one of XenoNet's servers, for
run.mjs: python client.py <spec as JSON>; prints what it saw as JSON."""

import asyncio
import json
import sys

import mcp
from mcp.client.stdio import StdioServerParameters, stdio_client

spec = json.loads(sys.argv[1])


async def main() -> None:
    if "url" in spec:
        import httpx2
        from mcp.client.streamable_http import streamable_http_client

        transport = streamable_http_client(spec["url"], http_client=httpx2.AsyncClient(headers=spec["headers"], trust_env=False))
    else:
        transport = stdio_client(StdioServerParameters(command=spec["command"], args=spec["args"], env=spec["env"]))
    async with mcp.Client(transport, mode=spec["mode"]) as client:
        tools = (await client.list_tools()).tools
        out = {"version": client.protocol_version, "tools": len(tools)}
        call = await client.call_tool(spec["tool"], spec["arguments"])
        out["call"] = {"error": bool(call.is_error), "text": bool(call.content and call.content[0].text), "structured": call.structured_content is not None}
        bad = await client.call_tool(spec["tool"], spec["wrong"])
        out["wrongArguments"] = "tool error" if bad.is_error else "accepted"
        try:
            await client.call_tool("no_such_tool", {})
            out["noSuchTool"] = "accepted"
        except mcp.MCPError as e:
            out["noSuchTool"] = e.error.code
        print(json.dumps(out))


asyncio.run(main())
