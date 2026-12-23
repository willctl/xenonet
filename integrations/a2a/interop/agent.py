# An agent on the official Python SDK (a2a-sdk), for XenoNet's client to
# call. It does what the words it's sent say, as agent.mjs does on the
# JavaScript SDK, so the two are compared line by line.
#
#   agent.py <port> [<cert.pem> <key.pem>]
import asyncio
import os
import sys

import uvicorn
from a2a.helpers import new_task_from_user_message, new_text_message
from a2a.server.agent_execution import AgentExecutor
from a2a.server.request_handlers import DefaultRequestHandler
from a2a.server.routes import create_agent_card_routes, create_jsonrpc_routes
from a2a.server.tasks import InMemoryTaskStore, TaskUpdater
from a2a.types import a2a_pb2 as pb
from starlette.applications import Starlette
from starlette.middleware import Middleware
from starlette.middleware.base import BaseHTTPMiddleware
from starlette.responses import JSONResponse

PORT = int(sys.argv[1])
TLS = sys.argv[2:4]
TOKEN = os.environ.get("A2A_TOKEN", "")
BASE = f"{'https' if TLS else 'http'}://localhost:{PORT}"

CARD = pb.AgentCard(
    name="Scout",
    description="Answers by what it's asked",
    version="1.0.0",
    # It speaks 0.3 too, at the same address, as an agent that moved to 1.0
    # does: a caller gets 1.0 only by asking for it.
    supported_interfaces=[
        pb.AgentInterface(url=f"{BASE}/rpc", protocol_binding="JSONRPC", protocol_version=v) for v in ("0.3", "1.0")
    ],
    capabilities=pb.AgentCapabilities(streaming=True, push_notifications=False),
    default_input_modes=["text/plain"],
    default_output_modes=["text/plain"],
    # No tags: ProtoJSON leaves an empty list out.
    skills=[pb.AgentSkill(id="scout", name="Scout", description="Scouts")],
)
CARD.security_schemes["key"].http_auth_security_scheme.scheme = "Bearer"
CARD.security_schemes["old"].oauth2_security_scheme.flows.implicit.authorization_url = f"{BASE}/authorize"
CARD.security_requirements.add().schemes["key"].SetInParent()


def text(*words):
    return [pb.Part(text=w) for w in words]


class Scout(AgentExecutor):
    async def execute(self, context, queue):
        words = context.get_user_input()
        if words == "message":
            await queue.enqueue_event(new_text_message("just words", context_id=context.context_id))
            return
        if not context.current_task:
            await queue.enqueue_event(new_task_from_user_message(context.message))
        say = TaskUpdater(queue, context.task_id, context.context_id)
        note = lambda w: say.new_agent_message(text(w))
        if context.current_task and words == "main":
            await say.add_artifact(text("on main"), artifact_id="a1")
            return await say.complete()
        await say.start_work(note("reading"))
        if words == "hello":
            await say.add_artifact(text("the answer"), artifact_id="a1", name="Answer")
            await say.complete()
        elif words == "chunks":
            await say.add_artifact(text("The report"), artifact_id="a1", append=False, last_chunk=False)
            await say.add_artifact(text(" is whole."), artifact_id="a1", append=True, last_chunk=False)
            # The last chunk only says it's the last.
            await say.add_artifact([], artifact_id="a1", append=True, last_chunk=True)
            await say.complete(note("Done"))
        elif words == "bare":
            # A status whose message has a role and nothing else.
            await say.start_work(pb.Message(role=pb.ROLE_AGENT))
            await say.add_artifact([pb.Part()] + text("still here"), artifact_id="a1")
            await say.complete()
        elif words == "more":
            await say.requires_input(note("Which branch?"))
        elif words == "sign in":
            await say.requires_auth(note("Sign in at example.com"))
        elif words == "fail":
            await say.failed(note("it broke"))
        elif words == "reject":
            await say.reject(note("not that"))
        elif words == "later":
            await asyncio.sleep(2)
            await say.add_artifact(text("in the end"), artifact_id="a1")
            await say.complete()
        elif words == "slow":
            await asyncio.sleep(60)

    async def cancel(self, context, queue):
        await TaskUpdater(queue, context.task_id, context.context_id).cancel()


handler = DefaultRequestHandler(agent_executor=Scout(), task_store=InMemoryTaskStore(), agent_card=CARD)


class Bearer(BaseHTTPMiddleware):
    async def dispatch(self, request, call_next):
        if TOKEN and request.url.path == "/rpc" and request.headers.get("authorization") != f"Bearer {TOKEN}":
            return JSONResponse({"error": "no"}, status_code=401, headers={"www-authenticate": "Bearer"})
        return await call_next(request)


app = Starlette(routes=[*create_agent_card_routes(CARD), *create_jsonrpc_routes(handler, "/rpc", enable_v0_3_compat=True)], middleware=[Middleware(Bearer)])


if __name__ == "__main__":
    tls = {"ssl_certfile": TLS[0], "ssl_keyfile": TLS[1]} if TLS else {}
    uvicorn.run(app, host="127.0.0.1", port=PORT, log_level="error", **tls)
