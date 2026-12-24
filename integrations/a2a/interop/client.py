# The official Python SDK's client against XenoNet's door: every call an
# A2A client makes, a JSON line for each. client.mjs is the same on the
# JavaScript SDK.
#
#   A2A_TOKEN=… client.py <base url>
import asyncio
import json
import os
import sys

import httpx
from a2a.client import A2ACardResolver, ClientConfig, ClientFactory
from a2a.helpers import get_message_text
from a2a.types import a2a_pb2 as pb
from google.protobuf.json_format import ParseDict

BASE = sys.argv[1]
TOKEN = os.environ.get("A2A_TOKEN", "")
state = pb.TaskState.Name
sent = 0


def say(case, **what):
    print(json.dumps({"case": case, **what}), flush=True)


def ask(text, target=None, context="", part=None, now=False, **configuration):
    global sent
    sent += 1
    message = {"messageId": f"py-{sent}", "role": "ROLE_USER", "contextId": context, "parts": [part or {"text": text}]}
    if target:
        message["metadata"] = {"target": target}
    configuration = {"acceptedOutputModes": ["text/plain"], "returnImmediately": now, **configuration}
    return ParseDict({"message": message, "configuration": configuration}, pb.SendMessageRequest())


def shown(event):
    kind = event.WhichOneof("payload")
    v = getattr(event, kind)
    if kind == "message":
        return [kind, get_message_text(v)]
    if kind == "artifact_update":
        return [kind, "".join(p.text for p in v.artifact.parts)]
    return [kind, state(v.status.state), get_message_text(v.status.message)]


async def case(name, run):
    try:
        say(name, **(await run()))
    except Exception as e:
        say(name, error=type(e).__name__, code=getattr(e, "code", None), message=str(e)[:200])


async def main():
    async with httpx.AsyncClient(headers={"Authorization": f"Bearer {TOKEN}"}, timeout=30, trust_env=False) as http:
        card = await A2ACardResolver(http, BASE).get_agent_card()
        say("card", name=card.name, url=card.supported_interfaces[0].url, scheme=card.security_schemes["gateway"].http_auth_security_scheme.scheme)
        plain = ClientFactory(ClientConfig(httpx_client=http, streaming=False)).create(card)
        client = ClientFactory(ClientConfig(httpx_client=http)).create(card)
        kept = {}

        async def events(stream):
            out = []
            async for e in stream:
                out.append(shown(e))
                if e.WhichOneof("payload") == "task":
                    kept["task"], kept["context"] = e.task.id, e.task.context_id
            return {"events": out}

        await case("send", lambda: events(plain.send_message(ask("Is the build green?", "claude:x"))))
        done = dict(kept)

        async def get():
            t = await client.get_task(pb.GetTaskRequest(id=done["task"], history_length=1))
            return {"state": state(t.status.state), "history": len(t.history), "artifacts": len(t.artifacts)}

        await case("get", get)
        await case("send on in the context", lambda: events(plain.send_message(ask("And the tests?", context=done["context"]))))
        await case("send out of scope", lambda: events(plain.send_message(ask("hi", "claude:elsewhere"))))
        await case("stream", lambda: events(client.send_message(ask("Is the build green?", "claude:x"))))
        await case("stream a file", lambda: events(client.send_message(ask("", "claude:x", part={"url": "https://example.com/a.pdf"}))))
        await case("send at once", lambda: events(plain.send_message(ask("Take your time", "claude:slow", now=True))))
        await case("subscribe", lambda: events(client.subscribe(pb.SubscribeToTaskRequest(id=kept["task"]))))
        await case("subscribe once over", lambda: events(client.subscribe(pb.SubscribeToTaskRequest(id=kept["task"]))))
        await case("send to cancel", lambda: events(plain.send_message(ask("Never mind", "claude:never", now=True))))

        async def cancel():
            t = await client.cancel_task(pb.CancelTaskRequest(id=kept["task"]))
            return {"state": state(t.status.state)}

        await case("cancel", cancel)
        await case("cancel again", cancel)

        async def listed():
            r = await client.list_tasks(pb.ListTasksRequest(page_size=2))
            n = await client.list_tasks(pb.ListTasksRequest(page_size=2, page_token=r.next_page_token, status=pb.TASK_STATE_COMPLETED))
            return {"tasks": len(r.tasks), "total": r.total_size, "next": bool(r.next_page_token), "then": len(n.tasks)}

        await case("list", listed)

        async def unknown():
            return {"state": state((await client.get_task(pb.GetTaskRequest(id="nope"))).status.state)}

        await case("get no such task", unknown)
        push = {"taskId": kept["task"], "url": "https://example.com/hook"}

        async def create_push():
            return {"id": (await client.create_task_push_notification_config(ParseDict(push, pb.TaskPushNotificationConfig()))).id}

        await case("push config", create_push)
        await case("send with a push config", lambda: events(plain.send_message(ask("hi", "claude:x", taskPushNotificationConfig=push))))

        async def extended():
            return {"name": (await client.get_extended_agent_card(pb.GetExtendedAgentCardRequest())).name}

        await case("extended card", extended)
    async with httpx.AsyncClient(headers={"Authorization": "Bearer xenonet_gateway_nope"}, trust_env=False) as http:
        wrong = ClientFactory(ClientConfig(httpx_client=http)).create(card)
        await case("wrong token", lambda: events(wrong.send_message(ask("hi", "claude:x"))))


asyncio.run(main())
