// Where XenoNet keeps its own files, and where ffmpeg is. The scripts and the
// tests import this too, so it has no side effects.
import os from "node:os";
import path from "node:path";
import { onPath } from "./paths.js";

const home = os.homedir();

// XenoNet's own files follow the XDG base directories when they're set,
// otherwise the platform's standard places; it never adds a dot dir to ~.
//   state (layout, dismissed alerts)  cache (search index, rebuildable)
//   Windows: %LOCALAPPDATA%\XenoNet  %LOCALAPPDATA%\XenoNet\Cache
//   macOS:   ~/Library/Application Support/XenoNet  ~/Library/Caches/XenoNet
//   Linux:   ~/.local/state/xenonet  ~/.cache/xenonet
// A copy running from source passes name "XenoNet Dev" for folders of its own.
export function appDir(kind, { env = process.env, platform = process.platform, homeDir = home, name = "XenoNet" } = {}) {
  const slug = name.toLowerCase().replace(/\s+/g, "-");
  const xdg = env[kind === "state" ? "XDG_STATE_HOME" : "XDG_CACHE_HOME"];
  if (xdg) return path.join(xdg, slug);
  if (platform === "win32") return path.join(env.LOCALAPPDATA ?? path.join(homeDir, "AppData", "Local"), name, ...(kind === "cache" ? ["Cache"] : []));
  if (platform === "darwin") return path.join(homeDir, "Library", kind === "state" ? "Application Support" : "Caches", name);
  return path.join(homeDir, kind === "state" ? ".local/state" : ".cache", slug);
}

// ffmpeg, which films of the day need (electron/recorder.js): on PATH, or
// where Homebrew puts it.
export const findFfmpeg = (env = process.env) => onPath("ffmpeg", { env: { ...env, PATH: [env.PATH, "/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].filter(Boolean).join(path.delimiter) } });
