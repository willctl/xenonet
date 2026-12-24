import { execFile } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve, sep } from "node:path";

/** A side effect the host offers. `key` is the script's idempotency key, passed on as it came. */
export type Act = (input: any, how: { key?: string; signal: AbortSignal }) => unknown;

const inside = (dir: string, file: string): string => {
  const path = resolve(dir, file);
  if (!path.startsWith(resolve(dir) + sep)) throw new Error(`${file} is outside ${dir}`);
  return path;
};

/** What `xeno run` offers. The service would have its own, with its own checks. */
export const acts: Record<string, Act> = {
  // Runs a program without a shell. A non-zero exit is an answer, not an error.
  exec: ({ cwd, command }: { cwd: string; command: string[] }, { signal }) => {
    const env = { ...process.env };
    // Under `node --test` a nested `node --test` reports to the outer one instead of printing.
    delete env.NODE_TEST_CONTEXT;
    return new Promise((done, fail) => {
      execFile(command[0], command.slice(1), { cwd, env, signal, timeout: 120_000, maxBuffer: 1 << 26 }, (e, out, err) => {
        if (e && typeof e.code !== "number") fail(e);
        else done({ code: e ? e.code : 0, output: (out + err).slice(-8000) });
      });
    });
  },
  // Writes files under `dir`, or under a new temp folder without one. Returns the folder.
  write_files: ({ dir, files }: { dir?: string; files: Record<string, string> }) => {
    const root = dir ?? mkdtempSync(join(tmpdir(), "xeno-"));
    for (const [name, text] of Object.entries(files)) {
      const path = inside(root, name);
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, text);
    }
    return { dir: root };
  },
  read_files: ({ dir, files }: { dir: string; files: string[] }) => Object.fromEntries(files.map((f) => [f, readFileSync(inside(dir, f), "utf8")])),
};
