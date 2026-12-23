import fs from "node:fs";
import path from "node:path";

// Paths read from another machine keep that machine's syntax. Inferring it
// from an absolute path also keeps fixture data independent of the test OS.
export function pathStyle(p) {
  const s = String(p ?? "");
  if (/^[A-Za-z]:|^\\\\/.test(s) || s.includes("\\")) return path.win32;
  return s.startsWith("/") ? path.posix : path;
}

// Path keys are compared case-insensitively with forward slashes, because the
// apps report the same Windows folder as `C:\x`, `c:/x` or `\\?\C:\x`. On
// macOS, /tmp, /var and /etc are links into /private, and tools report either
// form (os.tmpdir() says /var/folders/…, realpath says /private/var/folders/…).
export function pathKey(p) {
  if (!p) return null;
  let s = String(p).replace(/^\\\\\?\\/, "").replace(/\\/g, "/");
  s = s.replace(/^\/private\/(var|tmp|etc)(?=\/|$)/, "/$1");
  s = s.replace(/\/+$/, "");
  return s.toLowerCase();
}

export function isUnder(childKey, parentKey) {
  if (!childKey || !parentKey) return false;
  return childKey === parentKey || childKey.startsWith(parentKey + "/");
}

// Writes paths under the home folder as "~", so activity details, summaries
// and screenshots don't carry the user name.
export function tilde(text, home) {
  if (!text || !home) return text;
  const h = String(home).replace(/[\\/]+$/, "");
  let out = String(text);
  for (const form of new Set([h, h.replace(/\\/g, "/"), h.replace(/\//g, "\\")])) {
    const re = new RegExp(form.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + "(?![\\w.-])", "gi");
    out = out.replace(re, "~");
  }
  return out;
}

// The first `cmd` on PATH, or null.
export function onPath(cmd, { env = process.env, platform = process.platform, canRun = (f) => fs.accessSync(f, fs.constants.X_OK) } = {}) {
  const exts = platform === "win32" ? (env.PATHEXT ?? ".EXE;.CMD;.BAT").split(";") : [""];
  for (const dir of String(env.PATH ?? "").split(path.delimiter).filter(Boolean)) {
    for (const ext of exts) {
      const file = path.join(dir, cmd + ext);
      try {
        canRun(file);
        return file;
      } catch {}
    }
  }
  return null;
}
