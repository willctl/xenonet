// Runs Gemini CLI once against a made-up Gemini API on 127.0.0.1, which plays
// out a fixed turn: `node mock.mjs <gemini.js> <project folder> <log> <args...>`.
// The API and the program are one process tree, so they share whatever network
// they're run in. Each request the API got is a line of <log>: the turn's
// step, and the tools Gemini CLI declared.
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";

const [bin, root, log, ...args] = process.argv.slice(2);
const call = (name, a) => ({ functionCall: { name, args: a } });

// The session writes a file, edits it, writes another by a relative path,
// fails an edit and starts a subagent, which writes one more. A prompt that
// says CONTINUE only gets a reply.
const MAIN = [
  call("write_file", { file_path: `${root}/notes.txt`, content: "one\ntwo\n" }),
  call("replace", { file_path: `${root}/notes.txt`, old_string: "two", new_string: "three", instruction: "Say three." }),
  call("write_file", { file_path: "more.txt", content: "four\n" }),
  call("replace", { file_path: `${root}/missing.txt`, old_string: "a", new_string: "b", instruction: "Fail." }),
  call("invoke_agent", { agent_name: "generalist", prompt: "SUBAGENT: write a file." }),
  { text: "Done." },
];
const SUBAGENT = [call("write_file", { file_path: `${root}/sub.txt`, content: "five\n" }), call("complete_task", { response: "Done.", result: "Done." }), { text: "Done." }];

const texts = (c) => (c.parts ?? []).map((p) => p.text ?? "").join("");

function answer(req) {
  const contents = req.contents ?? [];
  // A request for JSON (which model to use, who speaks next), for a summary
  // of the context or for the session's title: none is a turn, and none has
  // tools.
  if (req.generationConfig?.responseMimeType === "application/json") return { text: JSON.stringify({ reasoning: "", next_speaker: "user", complexity_reasoning: "", complexity_score: 1, model_choice: "flash" }) };
  if (!req.tools) return { text: req.systemInstruction ? "<state_snapshot>Files were written.</state_snapshot>" : "Write the files" };
  const last = contents.findLastIndex((c) => c.role === "user" && /MAIN:|SUBAGENT:|CONTINUE:/.test(texts(c)));
  const prompt = last < 0 ? "" : texts(contents[last]);
  if (prompt.includes("CONTINUE:")) return { text: "Done." };
  const steps = prompt.includes("SUBAGENT:") ? SUBAGENT : MAIN;
  const calls = contents.slice(last + 1).filter((c) => c.role === "model" && c.parts?.some((p) => p.functionCall)).length;
  return steps[Math.min(calls, steps.length - 1)];
}

const server = http.createServer((q, s) => {
  let body = "";
  q.setEncoding("utf8");
  q.on("data", (d) => (body += d));
  q.on("end", () => {
    let req = {};
    try {
      req = JSON.parse(body);
    } catch {
      // Not a request with a body.
    }
    const part = answer(req);
    const tools = (req.tools ?? []).flatMap((t) => t.functionDeclarations ?? []).map((t) => ({ name: t.name, args: Object.keys((t.parametersJsonSchema ?? t.parameters)?.properties ?? {}) }));
    fs.appendFileSync(log, `${JSON.stringify({ url: q.url, part, tools })}\n`);
    // Large enough that a low compression threshold is always passed.
    const usageMetadata = { promptTokenCount: 90000, candidatesTokenCount: 10, cachedContentTokenCount: 40, thoughtsTokenCount: 5, totalTokenCount: 90015 };
    const out = q.url.includes(":countTokens") ? { totalTokens: 100 } : { candidates: [{ content: { role: "model", parts: [part] }, finishReason: "STOP", index: 0 }], usageMetadata, modelVersion: "mock", responseId: "r" };
    const stream = q.url.includes(":streamGenerateContent");
    s.setHeader("content-type", stream ? "text/event-stream" : "application/json");
    s.end(stream ? `data: ${JSON.stringify(out)}\r\n\r\n` : JSON.stringify(out));
  });
});

server.listen(0, "127.0.0.1", () => {
  const env = { ...process.env, GEMINI_API_KEY: "made-up", GOOGLE_GEMINI_BASE_URL: `http://127.0.0.1:${server.address().port}` };
  const child = spawn(process.execPath, [bin, ...args], { cwd: root, env, stdio: ["ignore", "inherit", "inherit"] });
  child.on("exit", (code) => {
    server.close();
    server.closeAllConnections();
    process.exitCode = code ?? 1;
  });
});
