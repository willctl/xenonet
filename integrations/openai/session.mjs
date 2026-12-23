// Codex's sign-in, driven end to end against a made-up OpenAI on 127.0.0.1:
// what the probe (probe.mjs) records. Run with no network but loopback and a
// home of its own, since Codex reads its sign-in from there:
//
//   node session.mjs <codex> <folder>
//
// prints one JSON object. Every token here is made up.
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { spawn } from "node:child_process";

const AUTH = "https://api.openai.com/auth";
const seconds = () => Math.floor(Date.now() / 1000);
const part = (v) => Buffer.from(JSON.stringify(v)).toString("base64url");
const jwt = (claims) => `${part({ alg: "none" })}.${part(claims)}.${Buffer.from("made-up").toString("base64url")}`;

/// A stand-in for auth.openai.com, ChatGPT's backend and the Responses API.
/// `refresh` is "ok" or the code a refresh is refused with, `model` the
/// answers to turns in order ("ok" or 401, the last one repeating), and
/// `buckets` the limits a turn's headers report.
async function openai({ refresh = "ok", model = ["ok"], buckets = ["codex"], device = true }) {
  const seen = [];
  const answers = [...model];
  let made = 0;
  const who = { chatgpt_account_id: "acct-1", chatgpt_user_id: "user-1", chatgpt_plan_type: "plus" };
  const tokens = () => ({
    id_token: jwt({ email: "nova@example.com", auth_time: seconds(), exp: seconds() + 3600, [AUTH]: who }),
    access_token: jwt({ exp: seconds() + 864000, [AUTH]: who }),
    refresh_token: `made-up-refresh-${++made}`,
  });
  const server = http.createServer((req, res) => {
    let body = "";
    req.on("data", (d) => (body += d));
    req.on("end", () => {
      const url = req.url.split("?")[0];
      seen.push({ method: req.method, url, headers: req.headers, body });
      const say = (status, v) => {
        res.writeHead(status, { "content-type": "application/json" });
        res.end(JSON.stringify(v));
      };
      if (url.endsWith("/deviceauth/usercode")) return device ? say(200, { device_auth_id: "d1", user_code: "ABCD-12345", interval: "0" }) : say(404, {});
      if (url.endsWith("/deviceauth/token")) return say(200, { authorization_code: "c", code_challenge: "x", code_verifier: "y" });
      if (url === "/oauth/revoke") return say(200, {});
      if (url === "/oauth/token") {
        const first = !body.includes("refresh_token");
        return first || refresh === "ok" ? say(200, tokens()) : say(401, { error: { code: refresh, message: "refused" } });
      }
      if (url.endsWith("/accounts/check")) return say(200, { accounts: [{ id: "acct-1", name: "Demo", workspace_backend_origin: "https://chatgpt.com", account_routing_override: "NO_CONSTRAINT" }] });
      if (url.endsWith("/responses") && req.method === "POST") {
        if ((answers.length > 1 ? answers.shift() : answers[0]) !== "ok") return say(401, { error: { message: "refused", code: "token_expired" } });
        const headers = { "content-type": "text/event-stream" };
        for (const id of buckets) {
          headers[`x-${id}-primary-used-percent`] = "41";
          headers[`x-${id}-primary-window-minutes`] = "300";
          headers[`x-${id}-primary-reset-at`] = String(seconds() + 3600);
        }
        res.writeHead(200, headers);
        const event = (type, v) => res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...v })}\n\n`);
        event("response.created", { response: { id: "r1" } });
        event("response.output_item.done", { item: { type: "message", role: "assistant", id: "m1", content: [{ type: "output_text", text: "ok" }] } });
        event("response.completed", { response: { id: "r1", usage: { input_tokens: 10, output_tokens: 2, total_tokens: 12 } } });
        return res.end();
      }
      say(404, {});
    });
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  return { port: server.address().port, seen, close: () => (server.closeAllConnections(), server.close()) };
}

const [codex, folder] = process.argv.slice(2);

/// A home of its own, signed in to nothing, with the stand-in as its OpenAI.
async function scene(name, how = {}) {
  const at = await openai(how);
  const home = path.join(folder, name);
  const auth = path.join(home, ".codex", "auth.json");
  fs.mkdirSync(path.join(home, ".codex"), { recursive: true });
  fs.mkdirSync(path.join(home, "work"));
  // A provider beside the backend's address: Codex sends a turn signed in
  // with ChatGPT to its own backend over HTTPS only.
  fs.writeFileSync(
    path.join(home, ".codex", "config.toml"),
    `chatgpt_base_url = "http://localhost:${at.port}/backend-api"
check_for_update_on_startup = false
model_provider = "made-up"
[model_providers.made-up]
name = "Made up"
base_url = "http://127.0.0.1:${at.port}/v1"
wire_api = "responses"
requires_openai_auth = true
supports_websockets = false
[features]
plugins = false
apps = false
`,
  );
  const run = (args, { env = {}, input = "" } = {}) =>
    new Promise((done) => {
      const child = spawn(codex, args, { cwd: path.join(home, "work"), env: { PATH: process.env.PATH, HOME: home, CODEX_HOME: path.join(home, ".codex"), TERM: "xterm-256color", ...env } });
      const out = { code: null, stdout: "", stderr: "" };
      const late = setTimeout(() => child.kill("SIGKILL"), 70e3);
      child.stdout.on("data", (d) => (out.stdout += d));
      child.stderr.on("data", (d) => (out.stderr += d));
      child.on("close", (code) => (clearTimeout(late), done({ ...out, code })));
      child.stdin.on("error", () => {});
      child.stdin.end(input);
    });
  const issuer = `http://127.0.0.1:${at.port}`;
  return {
    ...at,
    auth: () => JSON.parse(fs.readFileSync(auth, "utf8")),
    login: () => run(["-c", 'cli_auth_credentials_store="file"', "-c", 'forced_login_method="chatgpt"', "login", "--device-auth", "--experimental_issuer", issuer]),
    turn: async () => (await run(["exec", "--json", "--skip-git-repo-check", "say ok"])).stdout.split("\n").filter((l) => l.startsWith("{")).map((l) => JSON.parse(l)),
    run,
    issuer,
    /// The limits the last turn wrote to its rollout.
    limits: () => {
      const files = fs.readdirSync(path.join(home, ".codex", "sessions"), { recursive: true }).filter((f) => f.endsWith(".jsonl")).sort();
      const lines = fs.readFileSync(path.join(home, ".codex", "sessions", files.at(-1)), "utf8").trim().split("\n").map((l) => JSON.parse(l));
      return lines.filter((l) => l.payload?.type === "token_count").at(-1)?.payload.rate_limits;
    },
  };
}

/// The paths of an object's fields and what each holds, so a snapshot has
/// the shape and none of the values.
const shape = (v, at = "") => (v && typeof v === "object" ? Object.entries(v).flatMap(([k, x]) => shape(x, at ? `${at}.${k}` : k)) : [`${at}: ${v === null ? "null" : typeof v}`]);
const request = (r) => {
  const json = r.headers["content-type"] === "application/json";
  const fields = json ? JSON.parse(r.body) : Object.fromEntries(new URLSearchParams(r.body));
  for (const k of ["code", "code_verifier", "token", "refresh_token", "redirect_uri", "device_auth_id", "user_code"]) if (k in fields) fields[k] = "...";
  return { method: r.method, path: r.url, type: r.headers["content-type"], originator: r.headers.originator ?? null, userAgent: r.headers["user-agent"]?.replace(/\/[\d.]+ \([^)]*\).*/, "/<version> (<system>) <terminal>") ?? null, fields };
};
/// The errors a turn's lines say, and how it ended.
const said = (lines) => lines.filter((l) => ["error", "turn.failed", "turn.completed"].includes(l.type)).map((l) => (l.type === "turn.completed" ? l.type : `${l.type}: ${(l.message ?? l.error?.message).replace(/, url: .*?(?=\)?$)/, "")}`));

const one = async () => {
  const s = await scene("signs-in");
  const login = await s.login();
  const session = s.auth();
  const requests = s.seen.splice(0).map(request);
  const turn = await s.turn();
  s.seen.length = 0;
  // The access token is about to end, so the next turn refreshes first.
  const owner = session.tokens.login_owner_id;
  session.tokens.access_token = jwt({ exp: seconds() + 30, [AUTH]: { chatgpt_account_id: "acct-1", chatgpt_user_id: "user-1" } });
  fs.writeFileSync(path.join(folder, "signs-in", ".codex", "auth.json"), JSON.stringify(session));
  await s.turn();
  const refresh = s.seen.find((r) => r.url === "/oauth/token");
  const after = s.auth();
  s.seen.length = 0;
  const logout = await s.run(["logout"], { env: { CODEX_REVOKE_TOKEN_URL_OVERRIDE: `${s.issuer}/oauth/revoke` } });
  const revoke = s.seen.find((r) => r.url === "/oauth/revoke");
  s.close();
  return {
    prompt: login.stdout.replaceAll(s.issuer, "https://auth.openai.com").replace(/(v\x1b\[90m)[\d.]+/, "$1<version>"),
    login: requests,
    session: shape(session),
    turn: said(turn),
    refresh: refresh && request(refresh),
    refreshKeepsLogin: after.tokens.login_owner_id === owner && after.tokens.refresh_token !== session.tokens.refresh_token,
    logout: { code: logout.code, revoke: revoke && request(revoke) },
  };
};
const off = async () => {
  const s = await scene("device-off", { device: false });
  const { code, stderr } = await s.login();
  s.close();
  return { code, said: stderr.split("\n").find((l) => l.startsWith("Error")) };
};
/// A turn with no sign-in at all, and where Codex says so.
const nobody = async () => {
  const s = await scene("nobody");
  // On Codex's own provider: a made-up one is asked with no sign-in.
  const { code, stdout, stderr } = await s.run(["exec", "--json", "--skip-git-repo-check", "-c", 'model_provider="openai"', "say ok"]);
  s.close();
  return { code, events: said(stdout.split("\n").filter((l) => l.startsWith("{")).map((l) => JSON.parse(l))), stderr: stderr.split("\n").filter((l) => l.startsWith("Error")) };
};
const refused = async (code) => {
  const s = await scene(`refused-${code}`, { refresh: code, model: [401] });
  await s.login();
  const lines = said(await s.turn());
  s.close();
  return [code, lines];
};
const key = async () => {
  const s = await scene("key", { model: [401, "ok"] });
  const input = "sk-made-up-0123456789abcdef";
  await s.run(["login", "--with-api-key"], { input });
  const session = shape(s.auth());
  const recovers = said(await s.turn());
  s.close();
  return { session, recovers };
};
const buckets = async (name, ids) => {
  const s = await scene(`limits-${name}`, { buckets: ids });
  await s.login();
  await s.turn();
  const l = s.limits();
  s.close();
  return [name, { fields: shape(l), limit: l.limit_id, windows: ["primary", "secondary"].filter((w) => l[w]) }];
};
/// What Codex takes a sign-in file for, by its own `login status`: files
/// that hold more than one kind, or say no kind.
const kinds = async () => {
  const s = await scene("kinds");
  await s.login();
  const { tokens } = s.auth();
  const files = {
    "tokens, no auth_mode": { OPENAI_API_KEY: null, tokens },
    "tokens and a key, no auth_mode": { OPENAI_API_KEY: "sk-made-up-0123456789", tokens },
    "tokens and a key, auth_mode chatgpt": { auth_mode: "chatgpt", OPENAI_API_KEY: "sk-made-up-0123456789", tokens },
    "tokens and a key, auth_mode apikey": { auth_mode: "apikey", OPENAI_API_KEY: "sk-made-up-0123456789", tokens },
  };
  const out = {};
  for (const [name, file] of Object.entries(files)) {
    fs.writeFileSync(path.join(folder, "kinds", ".codex", "auth.json"), JSON.stringify(file));
    const { stdout, stderr } = await s.run(["login", "status"]);
    const words = stdout + stderr;
    out[name] = words.includes("Logged in using ChatGPT") ? "chatgpt" : words.includes("API key configured") ? "apikey" : words.trim();
  }
  s.close();
  return out;
};

const [signIn, deviceOff, notSignedIn, apiKey, kind, ...rest] = await Promise.all([
  one(),
  off(),
  nobody(),
  key(),
  kinds(),
  ...["refresh_token_expired", "refresh_token_invalidated", "refresh_token_reused", "something_else"].map(refused),
  buckets("plan", ["codex"]),
  buckets("another-limit-too", ["codex", "codex-other"]),
  buckets("none", []),
]);
const of = (n) => Object.fromEntries(rest.slice(...n));
console.log(JSON.stringify({ signIn, deviceOff, notSignedIn, apiKey, kinds: kind, refreshRefused: of([0, 4]), limits: of([4, 7]) }));
process.exit(0);
