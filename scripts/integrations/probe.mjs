// Runs an integration's probe.mjs, which installs or reads the real thing
// and returns the contract as it is now, and holds that against the
// snapshots in integrations/<id>/contract/.
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { closed } from "./closed.mjs";
import { diff, textOf } from "./diff.mjs";

const RUN_MS = 120_000;
const PROBE_MS = 10 * 60_000;
const OUTPUT_MAX = 64 * 1024 * 1024;

// What a probe runs is someone else's program, just downloaded. It never
// gets this environment's credentials, nor the files a GitHub job reads
// its next steps' settings from.
const SECRET = /TOKEN|SECRET|PASSW|CREDENTIAL|API_?KEY|PRIVATE_KEY|^(GITHUB|ACTIONS|RUNNER|ANTHROPIC|CLAUDE|OPENAI|CODEX|AWS|XENONET|SSH)_/i;
export const withoutSecrets = (env) => Object.fromEntries(Object.entries(env).filter(([k]) => !SECRET.test(k)));

// Windows starts nearly nothing without these.
const SYSTEM = ["PATH", "Path", "SystemRoot", "SYSTEMROOT", "ComSpec", "PATHEXT", "WINDIR"];

// Keys no provider ever gave out. A harness that has one uses it before it
// looks for a sign-in on this computer, so what it sends the probe's
// made-up API is this and not a person's.
const MADE_UP = { ANTHROPIC_API_KEY: "sk-ant-made-up", OPENAI_API_KEY: "sk-made-up" };

function cleanEnv(home) {
  const env = { ...MADE_UP, HOME: home, USERPROFILE: home, USER: "nova", LOGNAME: "nova", SHELL: "/bin/bash", TERM: "xterm-256color", LANG: "C.UTF-8", TMPDIR: os.tmpdir(), TEMP: os.tmpdir(), TMP: os.tmpdir() };
  for (const k of SYSTEM) if (process.env[k]) env[k] = process.env[k];
  return env;
}

// The `run` a probe is given: a program and its arguments, never a shell
// line. `clean` runs it with a home of its own, nothing of this
// environment but made-up keys, and a network with only this computer in it
// (closed.mjs), where the ports the probe listens on answer. Answers
// { code, stdout, stderr }, and `timedOut` when it was stopped for taking
// too long; only a program that can't start throws.
export function runner(dir) {
  return async function run(cmd, args = [], { env = {}, cwd = dir, home = path.join(dir, "home"), timeout = RUN_MS, clean = false, input } = {}) {
    if (clean) {
      const at = path.resolve(home);
      if (at === path.resolve(os.homedir()) || at === path.parse(at).root) throw new Error("a clean run needs a home of its own");
      fs.mkdirSync(at, { recursive: true });
    }
    const start = clean ? await closed(cmd, args) : { cmd, args, done() {} };
    return new Promise((resolve, reject) => {
      const own = process.platform !== "win32";
      const child = spawn(start.cmd, start.args, { cwd, env: { ...(clean ? cleanEnv(path.resolve(home)) : withoutSecrets(process.env)), ...env }, stdio: [input === undefined ? "ignore" : "pipe", "pipe", "pipe"], detached: own, windowsHide: true });
      const out = { stdout: [], stderr: [] };
      let size = 0;
      let timedOut = false;
      // The whole group: a program that starts others leaves none behind.
      const stop = () => {
        try {
          if (own) process.kill(-child.pid, "SIGKILL");
          else child.kill("SIGKILL");
        } catch {
          // Already gone.
        }
      };
      const timer = setTimeout(() => {
        timedOut = true;
        stop();
      }, timeout);
      for (const k of ["stdout", "stderr"]) {
        child[k].on("data", (d) => {
          size += d.length;
          if (size > OUTPUT_MAX) stop();
          else out[k].push(d);
        });
      }
      child.on("error", (e) => {
        clearTimeout(timer);
        start.done();
        reject(new Error(`${cmd} couldn't start: ${e.code ?? e.message}`));
      });
      child.on("exit", () => own && stop());
      child.on("close", (code, signal) => {
        clearTimeout(timer);
        start.done();
        const text = (k) => Buffer.concat(out[k]).toString("utf8");
        resolve({ code: code ?? (signal ? 128 : 1), stdout: text("stdout"), stderr: text("stderr"), ...(timedOut && { timedOut }) });
      });
      if (input !== undefined) {
        child.stdin.on("error", () => {});
        child.stdin.end(input);
      }
    });
  };
}

export const hasProbe = (dir) => fs.existsSync(path.join(dir, "probe.mjs"));

// Runs one probe at `versions` ({ "<upstream name>": "<version>" }).
// Answers { id, versions, notes, files: [{ file, content, changes, surfaces }],
// unread }: `changes` what differs in each contract file, `surfaces` those of
// the record it stands for, `unread` the snapshots the probe doesn't make.
export async function probe({ id, dir, record }, versions, { keep = false } = {}) {
  const scratch = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), `probe-${id}-`)));
  let timer;
  try {
    const mod = await import(pathToFileURL(path.join(dir, "probe.mjs")).href);
    if (typeof mod.probe !== "function") throw new Error("probe.mjs exports no probe()");
    const late = new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error(`the probe took longer than ${PROBE_MS / 60_000} minutes`)), PROBE_MS);
    });
    const got = await Promise.race([mod.probe({ dir: scratch, versions: { ...versions }, run: runner(scratch) }), late]);
    if (!got || typeof got.files !== "object" || got.files === null || !Object.keys(got.files).length) throw new Error("the probe returned no files");
    const files = Object.entries(got.files).map(([file, content]) => {
      const at = path.resolve(dir, file);
      if (!at.startsWith(path.join(dir, "contract") + path.sep)) throw new Error(`the probe returned ${file}, which isn't under contract/`);
      if (content === undefined || content === null) throw new Error(`the probe returned nothing for ${file}`);
      const before = fs.existsSync(at) ? fs.readFileSync(at, "utf8") : null;
      return { file, content, changes: diff(file, before, content), surfaces: record.surfaces.filter((s) => s.snapshot === file) };
    });
    const unread = record.surfaces.map((s) => s.snapshot).filter((s) => s && !Object.hasOwn(got.files, s));
    return { id, versions, notes: (got.notes ?? []).map(String), files, unread: [...new Set(unread)], ...(keep && { scratch }) };
  } catch (e) {
    // The folder has another name every run, and the weekly issue tells a
    // failure it has shown before by its words.
    throw new Error(String(e?.message ?? e).replaceAll(scratch, "<dir>"), { cause: e });
  } finally {
    clearTimeout(timer);
    if (!keep) fs.rmSync(scratch, { recursive: true, force: true, maxRetries: 3 });
  }
}

// Records what a probe read: the snapshots, and the versions and day in
// integration.json. A surface's version moves with the upstream it was
// checked at.
export function write({ dir, record }, result, today = new Date().toISOString().slice(0, 10)) {
  for (const { file, content, changes } of result.files) {
    const at = path.join(dir, file);
    fs.mkdirSync(path.dirname(at), { recursive: true });
    if (changes.length || !fs.existsSync(at)) fs.writeFileSync(at, textOf(content));
  }
  verify({ dir, record }, result.versions, result.files.flatMap((f) => f.surfaces.map((s) => s.name)), today);
}

// Writes the versions `versions` names as verified today, on the record and
// on those of its surfaces that were checked.
export function verify({ dir, record }, versions, surfaces, today = new Date().toISOString().slice(0, 10)) {
  const next = structuredClone(record);
  for (const u of next.upstream) {
    const to = versions[u.name];
    if (!to) continue;
    const only = next.upstream.length === 1;
    // By what the record said before: a surface moved with one upstream may
    // now be at the version another is moving from.
    for (const [i, s] of next.surfaces.entries()) if (surfaces.includes(s.name) && (only || record.surfaces[i].verified === u.verified)) s.verified = to;
    if (u.verified === to && u.checked === today) continue;
    u.verified = to;
    u.checked = today;
  }
  const text = `${JSON.stringify(next, null, 2)}\n`;
  if (JSON.stringify(next) !== JSON.stringify(record)) fs.writeFileSync(path.join(dir, "integration.json"), text);
}
