"""Reads the part of Hermes Agent's source XenoNet depends on, without running
any of it (probe.mjs calls this): argv[1] is a checkout, stdout the snapshots."""
import ast
import json
import os
import re
import sys

ROOT = sys.argv[1]

# What the plugin registers for, and the file that calls each hook.
HOOKS = {
    "on_session_start": "agent/conversation_loop.py",
    "on_session_end": "agent/turn_finalizer.py",
    "on_session_finalize": None,  # through lifecycle.finalize_session
    "pre_llm_call": "agent/turn_context.py",
    "post_llm_call": "agent/turn_finalizer.py",
    "post_gateway_admission": None,
    "pre_tool_call": None,
    "post_tool_call": "tools/calls.py",
    "subagent_start": None,
    "subagent_stop": "agent/subagents/results.py",
}
# The columns adapters/hermes/src/files.rs reads.
COLUMNS = {
    "schema_version": ["version"],
    "sessions": ["id", "source", "parent_session_id", "started_at", "ended_at", "end_reason", "cwd", "git_repo_root",
                 "last_activity_at", "last_activity_description", "archived", "hidden", "model", "billing_provider",
                 "billing_mode", "input_tokens", "output_tokens", "cache_read_tokens", "cache_write_tokens",
                 "reasoning_tokens", "estimated_cost_usd", "actual_cost_usd", "cost_status", "cost_source"],
    "messages": ["id", "session_id", "role", "tool_name", "tool_calls", "timestamp", "active"],
    "session_model_usage": ["session_id", "model", "billing_provider", "billing_mode", "input_tokens", "output_tokens",
                            "cache_read_tokens", "cache_write_tokens", "reasoning_tokens", "estimated_cost_usd",
                            "actual_cost_usd", "cost_status"],
    "gateway_heartbeats": ["pid", "started_at", "last_heartbeat", "profile"],
}
# The tools the observer has words or a kind for.
TOOLS = ["computer_use", "cronjob_manage", "delegate_task", "execute_code", "patch", "process_manage", "read_file",
         "search_files", "terminal", "write_file"]


def text(path):
    with open(os.path.join(ROOT, path), encoding="utf-8") as f:
        return f.read()


def tree(path):
    return ast.parse(text(path))


def functions(path):
    return {n.name: n for n in ast.walk(tree(path)) if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))}


def params(fn):
    a = fn.args
    return [x.arg for x in a.posonlyargs + a.args if x.arg != "self"] + [x.arg for x in a.kwonlyargs]


def strings(node):
    return {n.value for n in ast.walk(node) if isinstance(n, ast.Constant) and isinstance(n.value, str)}


def assigned(path, name):
    for n in ast.walk(tree(path)):
        targets = n.targets if isinstance(n, ast.Assign) else [n.target] if isinstance(n, ast.AnnAssign) else []
        if any(isinstance(t, ast.Name) and t.id == name for t in targets):
            return n.value
    raise SystemExit(f"{path} has no {name}")


def passed(path, hook):
    """The names a hook's caller passes it."""
    for n in ast.walk(tree(path)):
        if isinstance(n, ast.Call) and n.args and isinstance(n.args[0], ast.Constant) and n.args[0].value == hook:
            return sorted(k.arg for k in n.keywords if k.arg)
    raise SystemExit(f"{path} calls no {hook}")


def python_files(folder):
    for at, _, names in os.walk(os.path.join(ROOT, folder)):
        for n in sorted(names):
            if n.endswith(".py"):
                yield os.path.relpath(os.path.join(at, n), ROOT)


def plugin():
    valid = strings(assigned("hermes_cli/plugins.py", "VALID_HOOKS"))
    ctx = functions("hermes_cli/plugins_context.py")
    helper = functions("hermes_cli/plugin_session.py")
    return {
        "hooks": {h: (passed(at, h) if at else "registered") if h in valid else None for h, at in HOOKS.items()},
        "context": {n: params(ctx[n]) if n in ctx else None for n in ("inject_message", "register_hook", "register_tool", "session_cwd")},
        "session_key_helper": "session_key" in helper,
        "injection_setting": "allow_gateway_injection" in strings(ctx["_gateway_injection_allowed"]),
        "tool_statuses": sorted(
            s for s in ("ok", "error", "blocked", "cancelled", "timeout")
            if any(re.search(rf'status ?= ?"{s}"|"status": "{s}"|return "{s}"|"{s}",', text(p)) for p in ("agent/tool_executor.py", "agent/tool_dispatch_helpers.py", "tools/calls.py"))
        ),
    }


def state_db():
    ddl = text("persistence/sqlite/_schema_ddl.py")
    tables = {}
    for table, wanted in COLUMNS.items():
        body = re.search(rf"CREATE TABLE IF NOT EXISTS {table} \((.*?)\n\);", ddl, re.S)
        has = dict(re.findall(r"^\s+(\w+) (TEXT|INTEGER|REAL|BLOB)\b", body[1], re.M)) if body else {}
        tables[table] = {c: has.get(c) for c in wanted}
    return {"schema_version": ast.literal_eval(assigned("persistence/sqlite/_schema_ddl.py", "SCHEMA_VERSION")), "tables": tables}


def dataclass_fields(path, name):
    for n in ast.walk(tree(path)):
        if isinstance(n, ast.ClassDef) and n.name == name:
            return {x.target.id for x in n.body if isinstance(x, ast.AnnAssign)}
    raise SystemExit(f"{path} has no {name}")


def files():
    status, jobs = "gateway/status.py", "cron/jobs.py"
    ledger = dataclass_fields("hermes_cli/process_identity.py", "LedgerEntry")
    checkpoint = strings(tree("terminal_backends/process_registry_checkpoint.py")) | strings(tree("terminal_backends/process_registry.py"))
    said = strings(tree(status))
    cron = set().union(*(strings(tree(p)) for p in python_files("cron")))
    births = ast.get_docstring(functions(status)["_get_process_start_time"]) or ""
    pick = lambda names, has: {n: n in has for n in names}
    return {
        "spawn-ledger.json": pick(["create_time", "hermes_home", "pid", "port", "profile", "purpose", "spawner_pid"], ledger),
        "gateway_state.json": pick(["active_agents", "code_version", "gateway_state", "pid", "platforms", "start_time", "updated_at"], said | set(params(functions(status)["write_runtime_status"]))),
        "processes.json": pick(["cwd", "host_start_time", "parent_session_id", "pid", "pid_scope", "started_at"], checkpoint),
        "cron/jobs.json": pick(["enabled", "id", "last_run_at", "last_status", "next_run_at", "state", "workdir"], cron),
        "cron last_status": pick(["blocked_config", "cancelled", "delivery_failed", "delivery_queued", "error", "ok"], cron),
        "cron/ticker": pick(["ticker_heartbeat", "ticker_last_success"], strings(tree(jobs))),
        "linux_start_time_is_ticks_since_boot": "ticks since boot" in " ".join(births.split()),
        "stamp_schema": ast.literal_eval(assigned("scripts/write_install_stamp.py", "STAMP_SCHEMA_VERSION")),
    }


def tools():
    names = set()
    for p in python_files("tools"):
        names |= set(re.findall(r'"name": "([a-z_]+)"|\bname="([a-z_]+)"', text(p)) and [a or b for a, b in re.findall(r'"name": "([a-z_]+)"|\bname="([a-z_]+)"', text(p))])
    return {t: t in names for t in TOOLS}


print(json.dumps({"contract/plugin.json": plugin(), "contract/state-db.json": state_db(), "contract/state-files.json": files(), "contract/tools.json": tools()}))
