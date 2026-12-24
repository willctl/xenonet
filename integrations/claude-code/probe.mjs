// What XenoNet depends on of Claude Code, asked of the real CLI: the flags
// and permission modes it takes, the hook events it knows and what they
// carry, the settings keys XenoNet writes, and the transcript it leaves.
//
// The turns run against a made-up Messages API on 127.0.0.1 with a made-up
// key. Both are always set: Claude Code can find a sign-in outside its home
// and its environment, and with these it neither uses one nor leaves this
// machine.
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const CLI = "@anthropic-ai/claude-code";
const KEY = "sk-ant-made-up";
const SESSION = "11111111-1111-4111-8111-111111111111";
const COPY = "22222222-2222-4222-8222-222222222222";

// The flags XenoNet passes (adapters/claude-code/src/{lib,sandbox,asked}.rs).
const FLAGS = [
  "--add-dir", "--dangerously-load-development-channels", "--disable-slash-commands", "--disallowedTools", "--fork-session", "--mcp-config", "--model",
  "--output-format", "--permission-mode", "--permission-prompt-tool", "--resume", "--session-id", "--setting-sources", "--settings", "--strict-mcp-config", "--verbose", "--version", "-p",
];

// The settings XenoNet writes, each with a value of the wrong type: Claude
// Code complains of the ones it knows, and passes over the ones it doesn't.
const WRONG = {
  enabledPlugins: "x",
  env: "x",
  hooks: { Nope: [] },
  permissions: { allow: "x", deny: "x", blockReadsOutsideWorkingDirectories: "x", blockWritesOutsideWorkingDirectories: "x" },
  sandbox: {
    enabled: "x", failIfUnavailable: "x", allowUnsandboxedCommands: "x", autoAllowBashIfSandboxed: "x",
    credentials: { envVars: [{ name: 1, mode: "x" }] },
    filesystem: { allowWrite: "x", denyWrite: "x", denyRead: "x", allowRead: "x" },
    network: { allowedDomains: "x", strictAllowlist: "x", allowUnixSockets: "x", allowAllUnixSockets: "x" },
  },
};

// The fields XenoNet reads of a transcript's lines, by the line's type.
const LINE_FIELDS = {
  assistant: ["effort", "isApiErrorMessage", "isSidechain", "message.content", "message.id", "message.model", "message.stop_reason", "message.usage.cache_creation", "message.usage.input_tokens", "requestSessionId", "sessionId", "timestamp", "uuid", "version"],
  user: ["isCompactSummary", "isMeta", "isSidechain", "message.content", "sessionId", "timestamp", "turnOrigin", "uuid", "version"],
};

// The fields XenoNet reads of a hook's input.
const HOOK_FIELDS = ["agent_id", "cwd", "hook_event_name", "permission_mode", "session_id", "stop_hook_active", "tool_input", "tool_name", "transcript_path"];

// A turn of the made-up model: each reply is a tool call, a text, or an error.
const TURN = [{ tool: "Bash", input: { command: "true", description: "Do nothing" } }, { text: "Done." }];

// The made-up API, and a sink for the hooks: run as a program of its own, so
// a `run` that waits for its program doesn't stop it answering.
function serve(log) {
  const say = (res, status, body) => res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(body));
  const server = http.createServer((req, res) => {
    let text = "";
    req.on("data", (d) => (text += d));
    req.on("end", () => {
      const body = JSON.parse(text || "{}");
      if (req.url === "/hook") {
        fs.appendFileSync(log, `${text}\n`);
        return say(res, 200, {});
      }
      if (req.headers["x-api-key"] !== KEY || !/^\/v1\/messages(\?|$)/.test(req.url)) return say(res, 404, { type: "error", error: { type: "not_found_error", message: "made up" } });
      const said = JSON.stringify(body.messages ?? []);
      if (said.includes("please fail")) return say(res, 400, { type: "error", error: { type: "invalid_request_error", message: "made up" } });
      const step = said.includes("take a turn") ? (TURN[said.includes("tool_result") ? 1 : 0]) : { text: "ok" };
      const block = step.tool ? { type: "tool_use", id: "toolu_1", name: step.tool, input: {} } : { type: "text", text: "" };
      const delta = step.tool ? { type: "input_json_delta", partial_json: JSON.stringify(step.input) } : { type: "text_delta", text: step.text };
      const usage = { input_tokens: 1, output_tokens: 1, cache_read_input_tokens: 0, cache_creation_input_tokens: 0, cache_creation: { ephemeral_5m_input_tokens: 0, ephemeral_1h_input_tokens: 0 } };
      res.writeHead(200, { "content-type": "text/event-stream" });
      for (const e of [
        { type: "message_start", message: { id: `msg_${step.tool ?? "text"}`, type: "message", role: "assistant", model: body.model, content: [], stop_reason: null, stop_sequence: null, usage } },
        { type: "content_block_start", index: 0, content_block: block },
        { type: "content_block_delta", index: 0, delta },
        { type: "content_block_stop", index: 0 },
        { type: "message_delta", delta: { stop_reason: step.tool ? "tool_use" : "end_turn", stop_sequence: null }, usage: { output_tokens: 1 } },
        { type: "message_stop" },
      ]) res.write(`event: ${e.type}\ndata: ${JSON.stringify(e)}\n\n`);
      res.end();
    });
  });
  server.listen(0, "127.0.0.1", () => console.log(server.address().port));
}

const lines = (file) => (fs.existsSync(file) ? fs.readFileSync(file, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l)) : []);
const at = (o, p) => p.split(".").reduce((v, k) => v?.[k], o);

export async function probe({ dir, versions, run }) {
  const got = await run("npm", ["install", "--prefix", dir, "--no-audit", "--no-fund", `${CLI}@${versions[CLI]}`], { timeout: 110_000 });
  if (got.code !== 0) throw new Error(`npm couldn't install ${CLI}: ${got.stderr}`);
  const bin = path.join(dir, "node_modules/.bin/claude");
  const home = path.join(dir, "home");
  const work = path.join(dir, "work");
  const heard = path.join(dir, "hooks.jsonl");
  for (const d of [path.join(home, ".claude"), work]) fs.mkdirSync(d, { recursive: true });

  const mock = spawn(process.execPath, [fileURLToPath(import.meta.url), "--serve", heard], { stdio: ["ignore", "pipe", "inherit"] });
  try {
    const port = await new Promise((ok, no) => {
      mock.stdout.once("data", (d) => ok(Number(d)));
      mock.once("exit", () => no(new Error("the made-up API didn't start")));
    });
    const env = { ANTHROPIC_API_KEY: KEY, ANTHROPIC_BASE_URL: `http://127.0.0.1:${port}`, CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1", PATH: process.env.PATH };
    const claude = (...args) => run(bin, args, { env, cwd: work, home, clean: true, timeout: 40_000 });
    const all = (r) => `${r.stdout}\n${r.stderr}`;

    // A flag it knows is in its help, or says its value is missing.
    const help = all(await claude("--help"));
    const flags = {};
    for (const f of FLAGS) flags[f] = new RegExp(`(^|[\\s,])${f}\\b`, "m").test(help) || !/unknown option/.test(all(await claude("-p", f)));
    // It names its modes when it's given one it hasn't. "default", which
    // XenoNet passes, isn't among them, so it's tried on its own.
    const modes = all(await claude("-p", "--permission-mode", "nonesuch", "x")).match(/Allowed choices are ([^.]*)\./)?.[1].split(/,\s*/).sort() ?? [];

    const settings = path.join(home, ".claude/settings.json");
    fs.writeFileSync(settings, JSON.stringify(WRONG));
    const doctor = all(await claude("doctor"));
    fs.rmSync(settings);
    const events = doctor.match(/Valid events: ([A-Za-z, ]+)/)?.[1].split(/,\s*/) ?? [];
    const known = [...doctor.matchAll(/settings\.json › ([\w.]+): (.*)/g)].filter(([, k]) => !k.startsWith("hooks.")).map(([, k, why]) => [k, why.replace(/, but received.*/, "")]);

    // Every event it knows, over HTTP, but the two that replace what they're
    // for (making and removing a worktree).
    const hooks = Object.fromEntries(events.filter((e) => !e.startsWith("Worktree")).map((e) => [e, [{ hooks: [{ type: "http", url: `http://127.0.0.1:${port}/hook`, timeout: 5 }] }]]));
    const own = path.join(dir, "settings.json");
    fs.writeFileSync(own, JSON.stringify({ hooks }));
    const told = await claude("-p", "--session-id", SESSION, "--output-format", "stream-json", "--verbose", "--settings", own, "--setting-sources=", "--permission-mode", "default", "--allowedTools", "Bash", "--", "take a turn");
    // A copy, made while there are replies to copy: each names the session
    // that asked for it.
    await claude("-p", "--resume", SESSION, "--fork-session", "--session-id", COPY, "--settings", own, "--", "carry on");
    // Compacted before it fails, since the failed prompt stays in the
    // conversation.
    await claude("-p", "--resume", SESSION, "--settings", own, "/compact");
    await claude("-p", "--resume", SESSION, "--settings", own, "please fail");

    const stream = told.stdout.split("\n").filter(Boolean).map((l) => JSON.parse(l));
    const heardOf = {};
    for (const h of lines(heard)) heardOf[h.hook_event_name] = HOOK_FIELDS.filter((k) => k in h || heardOf[h.hook_event_name]?.includes(k));
    const projects = path.join(home, ".claude/projects");
    const read = (id) => fs.readdirSync(projects).flatMap((p) => lines(path.join(projects, p, `${id}.jsonl`)));
    const copy = read(COPY);
    const transcript = [...read(SESSION), ...copy];
    const fields = Object.fromEntries(Object.entries(LINE_FIELDS).map(([type, ks]) => [type, ks.filter((k) => transcript.some((l) => l.type === type && at(l, k) !== undefined))]));
    const failed = transcript.find((l) => l.isApiErrorMessage);
    return {
      files: {
        "contract/cli.json": { flags, defaultMode: stream.find((e) => e.subtype === "init")?.permissionMode ?? null, permissionModes: modes },
        "contract/settings.json": Object.fromEntries(known.sort()),
        "contract/hooks.json": { events: [...events].sort(), overHttp: Object.fromEntries(Object.entries(heardOf).sort()) },
        "contract/transcript.json": {
          fields,
          copied: copy.some((l) => l.type === "assistant" && l.sessionId === COPY && l.requestSessionId === SESSION),
          apiError: failed && { model: failed.message.model, stop_reason: failed.message.stop_reason },
          result: Object.keys(stream.find((e) => e.type === "result") ?? {}).filter((k) => ["is_error", "permission_denials", "result", "session_id", "subtype", "total_cost_usd", "usage"].includes(k)).sort(),
          types: [...new Set(transcript.map((l) => l.type))].sort(),
        },
      },
      notes: [],
    };
  } finally {
    mock.kill();
  }
}

if (process.argv[2] === "--serve") serve(process.argv[3]);
