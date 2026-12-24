# What the Python SDK says A2A 1.0 is, as far as XenoNet depends on it, read
# from its own protocol buffers and constants (probe.mjs).
import json

from a2a.server.routes.jsonrpc_dispatcher import JsonRpcDispatcher
from a2a.types import a2a_pb2 as pb
from a2a.utils import constants
from a2a.utils.errors import JSON_RPC_ERROR_CODE_MAP

READ = """AgentCapabilities AgentCard AgentInterface AgentSkill Artifact CancelTaskRequest GetTaskRequest HTTPAuthSecurityScheme
ListTasksRequest ListTasksResponse Message Part SendMessageConfiguration SendMessageRequest StreamResponse SubscribeToTaskRequest
Task TaskArtifactUpdateEvent TaskStatus TaskStatusUpdateEvent""".split()

print(
    json.dumps(
        {
            "version": constants.PROTOCOL_VERSION_CURRENT,
            "versionHeader": constants.VERSION_HEADER,
            "cardPath": constants.AGENT_CARD_WELL_KNOWN_PATH,
            "methods": sorted(JsonRpcDispatcher.METHOD_TO_MODEL),
            "taskStates": sorted(pb.TaskState.keys()),
            "roles": sorted(pb.Role.keys()),
            "errors": {k.__name__: v for k, v in sorted(JSON_RPC_ERROR_CODE_MAP.items(), key=lambda e: -e[1])},
            "fields": {m: sorted(f.json_name for f in getattr(pb, m).DESCRIPTOR.fields) for m in READ},
        }
    )
)
