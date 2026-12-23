// XenoNet's error log: what went wrong in each part of XenoNet, kept where you
// can find it (docs/guide/troubleshooting.md). Each part writes its own
// file of JSON lines, log/entry/v1, under <state>/logs:
//
//   service.ndjson   the background service
//   desktop.ndjson   the desktop app, and the page in it
//   cli.ndjson       the xenonet command, its hooks and MCP servers
//
// An entry has a code that says what it is (service.port-in-use,
// doctor.claude.auth, page.uncaught), XenoNet's words, the fix when there's
// one, and a stack for what XenoNet didn't expect. Everything is scrubbed as
// it's written: the home folder becomes ~ and anything that looks like a
// key is taken out, so the log is safe to read out to an agent or to
// copy into an issue. A file over 1 MB moves aside, and two are kept; the
// same code with the same words is written at most every ten seconds,
// with how many times it happened meanwhile.
//
// xenonet logs reads them, with XenoNet running or not (crates/xenonet-cli/src/commands/logs.rs),
// and so do GET /api/logs, the doctor's Recent errors and xenonet diagnose.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { tilde } from "./paths.js";

const MAX_BYTES = 1 << 20;
const KEEP = 2;
const AGAIN_MS = 10e3;
const MESSAGE_MAX = 2000;
const STACK_MAX = 4000;

// Words that start the way keys and tokens do, bearer tokens and JWTs:
// taken out wherever they turn up.
const SECRETS = /(?:sk-|sk_|pk_|rk_|ghp_|gho_|ghu_|ghs_|ghr_|github_pat_|glpat-|xox[abprs]-|AKIA|ASIA|AIza|npm_|pypi-|hf_|xenonet_actor_|xenonet_gateway_)[A-Za-z0-9_-]{6,}|\bBearer\s+[A-Za-z0-9._~+/=-]{8,}|\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{4,}|-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----/g;

// Text as the log keeps it: the home folder as ~ (in its path forms, and
// as Claude Code writes it into folder names, C--Users-nova), keys out,
// control characters but line breaks out.
export function scrub(text, home = os.homedir()) {
  if (text == null) return text;
  let out = tilde(String(text), home);
  const h = String(home ?? "").replace(/[\\/]+$/, "");
  if (h.length > 2) out = out.replace(new RegExp(h.replace(/[\\/.:]/g, "-").replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + "(?![\\w.])", "gi"), "~");
  return out.replace(SECRETS, "[key]").replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f]/g, "");
}

const scrubAll = (v, home, depth = 0) => {
  if (typeof v === "string") return scrub(v, home).slice(0, 500);
  if (Array.isArray(v)) return depth > 3 ? [] : v.slice(0, 20).map((x) => scrubAll(x, home, depth + 1));
  if (v && typeof v === "object") return depth > 3 ? {} : Object.fromEntries(Object.entries(v).slice(0, 30).map(([k, x]) => [k, scrubAll(x, home, depth + 1)]));
  return v;
};

export const logDir = (stateDir) => path.join(stateDir, "logs");
const fileOf = (dir, component) => path.join(dir, `${component}.ndjson`);

// A log for one part of XenoNet. `dir` is <state>/logs; null logs nothing,
// as in the demo. Never throws: a log that can't be written is let go.
export function createLog({ dir, component, instance = null, version = null, home = os.homedir(), now = Date.now, maxBytes = MAX_BYTES, mirror = null }) {
  const seen = new Map(); // code|message → { at, repeats }
  let ready = false;
  function write(level, code, message, { err = null, fix = null, ctx = null } = {}) {
    const text = scrub(String(message ?? err?.message ?? code), home).slice(0, MESSAGE_MAX);
    const key = `${code}|${text}`;
    const t = now();
    const had = seen.get(key);
    if (had && t - had.at < AGAIN_MS) {
      had.repeats++;
      return null;
    }
    seen.set(key, { at: t, repeats: 0 });
    if (seen.size > 500) seen.delete(seen.keys().next().value);
    const entry = {
      schema: "log/entry/v1",
      at: t,
      component,
      ...(instance ? { instance } : {}),
      ...(version ? { version } : {}),
      pid: process.pid,
      level,
      code: String(code),
      message: text,
      ...(had?.repeats ? { repeats: had.repeats } : {}),
      ...(fix ? { fix: scrub(fix, home).slice(0, 500) } : {}),
      ...(err?.stack && level === "error" ? { stack: scrub(err.stack, home).slice(0, STACK_MAX) } : {}),
      ...(err?.code && typeof err.code === "string" ? { errno: err.code } : {}),
      ...(ctx ? { ctx: scrubAll(ctx, home) } : {}),
    };
    mirror?.(entry);
    if (!dir) return entry;
    try {
      if (!ready) fs.mkdirSync(dir, { recursive: true, mode: 0o700 }), (ready = true);
      const file = fileOf(dir, component);
      let size = 0;
      try {
        size = fs.statSync(file).size;
      } catch {}
      if (size > maxBytes) rotate(file);
      fs.appendFileSync(file, `${JSON.stringify(entry)}\n`, { mode: 0o600 });
    } catch {}
    return entry;
  }
  return {
    error: (code, message, opts) => write("error", code, message, opts),
    warn: (code, message, opts) => write("warn", code, message, opts),
    info: (code, message, opts) => write("info", code, message, opts),
    file: dir ? fileOf(dir, component) : null,
  };
}

function rotate(file) {
  for (let i = KEEP; i >= 1; i--) {
    const from = i === 1 ? file : file.replace(/\.ndjson$/, `.${i - 1}.ndjson`);
    const to = file.replace(/\.ndjson$/, `.${i}.ndjson`);
    try {
      fs.renameSync(from, to);
    } catch {}
  }
}
