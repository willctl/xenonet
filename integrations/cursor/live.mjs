// Runs one turn of Cursor's real local agent (@cursor/sdk) with no account:
//   node live.mjs <sdk folder> <project folder>
// Cursor's service is a small stand-in on 127.0.0.1, which has the agent
// write a file, run a subagent that writes another, and run the hooks for a
// subagent's end. What Cursor's own code hands the hooks in
// ~/.cursor/hooks.json is then the real thing; only what the service would
// have decided (the files, and the subagentStop's values) is made up.
//
// The service speaks protobuf. The few messages it needs are written by
// hand below; their field numbers are in the package's own tables, such as
// "ExecServerMessage|1 id 13|15 exec_id 9|...|3 write_args #1 message".
import http from "node:http";
import path from "node:path";
import { pathToFileURL } from "node:url";

const [sdk, project] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// ---------- protobuf, and Connect's envelopes around it ----------
const varint = (n) => {
  const out = [];
  do {
    const b = n % 128;
    n = Math.floor(n / 128);
    out.push(n ? b | 128 : b);
  } while (n);
  return Buffer.from(out);
};
const field = ([n, v]) => {
  if (typeof v === "number") return Buffer.concat([varint(n * 8), varint(v)]);
  const b = Buffer.from(v);
  return Buffer.concat([varint(n * 8 + 2), varint(b.length), b]);
};
const message = (...fields) => Buffer.concat(fields.map(field));
const envelope = (b, flags = 0) => {
  const head = Buffer.alloc(5);
  head[0] = flags;
  head.writeUInt32BE(b.length, 1);
  return Buffer.concat([head, b]);
};

const MODEL = "composer-2";
const exec = (id, n, args) => envelope(message([2, message([1, id], [15, `e${id}`], [n, args])]));
const write = (id, name, call) => exec(id, 3, message([1, path.join(project, name)], [2, "made up\n"], [3, call]));
// The agent holds a tool call until a checkpoint names it.
const calls = JSON.stringify({ role: "assistant", content: ["t1", "t2", "t3"].map((toolCallId) => ({ type: "tool-call", toolCallId })) });
const checkpoint = envelope(message([3, message([4, calls])]));
const subagent = exec(2, 28, message([1, "t2"], [2, "generalPurpose"], [3, MODEL], [4, "Write child.txt"]));
const subagentStop = (parent, child) =>
  exec(4, 27, message([1, message([3, message([1, "t2"], [2, "generalPurpose"], [3, "completed"], [4, 10], [6, parent], [12, parent], [13, parent], [14, MODEL], [20, child])])]));
const turnEnd = Buffer.concat([envelope(message([1, message([1, message([1, "Done"])])])), envelope(message([1, message([14, message([1, 1], [2, 1])])]))]);

// ---------- the service ----------
const conversations = [];
const until = async (ok, what) => {
  for (let i = 0; i < 400; i++) {
    if (ok()) return;
    await sleep(50);
  }
  throw new Error(`waited 20 s for ${what}`);
};
let runs = 0;
let childDone = false;

async function run(res) {
  const n = runs++;
  await until(() => conversations.length > n, "the run's first message");
  if (n === 0) {
    res.write(write(1, "parent.txt", "t1"));
    res.write(checkpoint);
    await sleep(1500);
    res.write(subagent);
    res.write(checkpoint);
    await until(() => childDone, "the subagent");
    res.write(subagentStop(conversations[0], conversations[1]));
    await sleep(1500);
  } else {
    res.write(write(3, "child.txt", "t3"));
    res.write(checkpoint);
    await sleep(1500);
  }
  res.write(turnEnd);
  await sleep(500);
  res.end(envelope(Buffer.from("{}"), 2));
  if (n === 1) {
    await sleep(1000);
    childDone = true;
  }
}

const server = http.createServer((req, res) => {
  const chunks = [];
  req.on("data", (c) => chunks.push(c));
  if (req.url.endsWith("/RunSSE")) {
    res.writeHead(200, { "content-type": "application/connect+proto" });
    run(res).catch((err) => {
      console.error(err.message);
      process.exit(1);
    });
    return;
  }
  req.on("end", () => {
    const body = Buffer.concat(chunks).toString("latin1");
    if (req.url.endsWith("/BidiAppend")) {
      // A run's first message names its conversation, in hex. A
      // subagent's names its own first, then its parent's.
      const said = Buffer.from(body.match(/[0-9a-f]{200,}/)?.[0] ?? "", "hex").toString("latin1");
      const id = said.match(/(agent-)?[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}/)?.[0];
      if (id && !conversations.includes(id)) conversations.push(id);
    }
    if (req.url.includes("/auth/")) {
      const token = `e30.${Buffer.from(JSON.stringify({ sub: "auth0|x", exp: 4e9 })).toString("base64url")}.x`;
      res.writeHead(200, { "content-type": "application/json" });
      return res.end(JSON.stringify({ accessToken: token, refreshToken: token }));
    }
    const proto = (req.headers["content-type"] ?? "").includes("proto");
    res.writeHead(200, { "content-type": proto ? "application/proto" : "application/json" });
    res.end(proto ? "" : "{}");
  });
});
await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
const url = `http://127.0.0.1:${server.address().port}`;
Object.assign(process.env, { CURSOR_BACKEND_URL: url, CURSOR_API_BASE_URL: url, CURSOR_WEBSITE_URL: url });

// ---------- the agent ----------
const { Agent } = await import(pathToFileURL(path.join(sdk, "dist/esm/index.js")).href);
const agent = await Agent.create({ apiKey: "crsr_made_up", model: { id: MODEL }, local: { cwd: project, settingSources: ["user", "project"] } });
const sent = await agent.send("Write parent.txt");
const result = await sent.wait();
await sleep(500);
console.log(JSON.stringify({ status: result.status, conversations }));
process.exit(result.status === "finished" && conversations.length === 2 ? 0 : 1);
