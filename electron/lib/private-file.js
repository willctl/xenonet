// Private files use Unix modes or Windows ACLs, never Windows mode bits.
import { execFileSync } from "node:child_process";
import fs from "node:fs";

// Endpoint inspection can delay even whoami on a busy Windows workstation.
// Keep a bounded wait and propagate failures before touching private files.
export function runPrivateCommand(file, args, { exec = execFileSync } = {}) {
  return exec(file, args, { encoding: "utf8", windowsHide: true, timeout: 60000 });
}
const runSync = runPrivateCommand;

// Your account's SID, from whoami /user: the last field of its CSV line.
export function userSid({ run = runSync } = {}) {
  const sid = /"(S-1-[0-9-]+)"\s*$/m.exec(String(run("whoami", ["/user", "/fo", "csv", "/nh"])))?.[1];
  if (!sid) throw new Error("whoami didn't say which account this is");
  return sid;
}

export function protectFile(file, { platform = process.platform, run = runSync } = {}) {
  if (platform === "win32") run("icacls", [file, "/inheritance:r", "/grant:r", `*${userSid({ run })}:F`, "/q"]);
  else fs.chmodSync(file, 0o600);
}
