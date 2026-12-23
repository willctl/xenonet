// Versions: how two compare, and what the newest one is, as each registry
// says. No keys: npm, PyPI and crates.io answer anyone, and GitHub's tags
// are read with `git ls-remote` where its API won't answer (it allows few
// questions an hour without a token).
import { spawn } from "node:child_process";

const TIMEOUT_MS = 15_000;

// The numbers of a version, and what follows them: "v1.2.3-beta.1" is
// { n: [1, 2, 3], pre: "beta.1" }. Null for what isn't one. A tag's own
// prefix ("rust-v1.2.3") is passed over.
export function parse(text) {
  // A protocol whose versions are days ("2026-07-28").
  const day = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(text ?? "").trim());
  if (day) return { n: day.slice(1).map(Number), pre: "" };
  // Each separator is read one way only: a tag comes from outside, and a
  // choice for every "_" would take twice as long for each one more.
  const m = /^(?:[a-z][a-z0-9]*[-_/@]+)*v?(\d+(?:\.\d+)*)(?:[-.+]?([0-9a-z][0-9a-z.+-]*))?$/i.exec(String(text ?? "").trim());
  if (!m) return null;
  // Build metadata ("+abc") doesn't order a version.
  const pre = m[2] && !text.includes(`${m[1]}+`) && !/^post/i.test(m[2]) ? m[2] : "";
  return { n: m[1].split(".").map(Number), pre };
}

// Below zero when `a` is older than `b`. Null when either isn't a version.
export function compare(a, b) {
  const [x, y] = [parse(a), parse(b)];
  if (!x || !y) return null;
  for (let i = 0; i < Math.max(x.n.length, y.n.length); i++) {
    const d = (x.n[i] ?? 0) - (y.n[i] ?? 0);
    if (d) return d;
  }
  if (x.pre === y.pre) return 0;
  if (!x.pre || !y.pre) return x.pre ? -1 : 1;
  return x.pre.localeCompare(y.pre, "en", { numeric: true });
}

export const isRevision = (text) => /^[0-9a-f]{7,40}$/i.test(String(text ?? "")) && /[a-f]/i.test(text);
export const sameRevision = (a, b) => isRevision(a) && isRevision(b) && (a.startsWith(b) || b.startsWith(a));

// "5.x", "5.2" or "5": a line of versions a channel can name.
const lineOf = (channel) => /^(\d+(?:\.\d+)*)(?:\.x)?$/.exec(channel ?? "")?.[1].split(".").map(Number);

// The newest of `versions` that isn't a prerelease, inside the line of
// versions `channel` names, if it names one.
export function newest(versions, channel) {
  const line = lineOf(channel);
  let best = null;
  for (const v of versions) {
    const p = parse(v);
    if (!p || p.pre || (line && !line.every((n, i) => p.n[i] === n))) continue;
    if (best === null || compare(v, best) > 0) best = v;
  }
  return best;
}

// What `latest` makes of `verified`: current, behind, ahead, or changed
// (a git revision that moved, which has no order).
export function standing(verified, latest) {
  if (!verified) return "unverified";
  if (!latest) return "unknown";
  if (isRevision(verified) || isRevision(latest)) return sameRevision(verified, latest) ? "current" : "behind";
  const d = compare(verified, latest);
  if (d === null) return verified === latest ? "current" : "unknown";
  return d === 0 ? "current" : d < 0 ? "behind" : "ahead";
}

async function getJson(url, headers = {}) {
  let res;
  try {
    res = await fetch(url, { headers: { "user-agent": "integrations-check", accept: "application/json", ...headers }, signal: AbortSignal.timeout(TIMEOUT_MS) });
  } catch (e) {
    throw new Error(`couldn't reach ${new URL(url).host} (${e.cause?.code ?? e.name})`);
  }
  if (!res.ok) throw new Error(`${new URL(url).host} answered ${res.status}`);
  return res.json();
}

function git(args) {
  return new Promise((resolve, reject) => {
    // Never asks for a password: a repository that wants one is one we can't read.
    const child = spawn("git", args, { env: { ...process.env, GIT_TERMINAL_PROMPT: "0" }, stdio: ["ignore", "pipe", "ignore"], timeout: TIMEOUT_MS * 2, windowsHide: true });
    let out = "";
    child.stdout.on("data", (d) => (out += d));
    child.on("error", (e) => reject(new Error(`couldn't run git (${e.code})`)));
    child.on("close", (code) => (code === 0 ? resolve(out) : reject(new Error("git couldn't read the repository"))));
  });
}

async function fromGit(url, channel, verified) {
  // Only what git reads over the network: a record can't name a local
  // helper ("ext::") or an option.
  if (!/^https:\/\/[^\s]+$/.test(url)) throw new Error("only an https:// git address is read");
  const branch = channel && channel !== "latest" && !lineOf(channel) ? channel : null;
  if (branch || isRevision(verified)) {
    const out = await git(["ls-remote", "--", url, branch ? `refs/heads/${branch}` : "HEAD"]);
    const rev = /^([0-9a-f]{40})\t/m.exec(out)?.[1];
    if (rev) return rev;
    if (!branch) throw new Error("the repository has no HEAD");
  }
  const out = await git(["ls-remote", "--tags", "--refs", "--", url]);
  // A channel that is no branch is a prefix of the tags: a repository with
  // several packages tags each by its name.
  const tags = [...out.matchAll(/\trefs\/tags\/(.+)$/gm)].map((m) => m[1]).filter((t) => (branch ? t.startsWith(branch) : /^v?\d+[.-]/.test(t)));
  const tag = newest(branch ? tags.map((t) => t.slice(branch.length)) : tags, channel);
  if (!tag) throw new Error("no tag of it is a released version");
  return tag;
}

const SOURCES = {
  async npm({ name, channel = "latest" }) {
    const info = await getJson(`https://registry.npmjs.org/${name.replace("/", "%2f")}`, { accept: "application/vnd.npm.install-v1+json" });
    const v = info["dist-tags"]?.[channel] ?? (lineOf(channel) ? newest(Object.keys(info.versions ?? {}), channel) : null);
    if (!v) throw new Error(`npm has no "${channel}" of it`);
    return v;
  },
  async pypi({ name, channel = "latest" }) {
    const info = await getJson(`https://pypi.org/pypi/${encodeURIComponent(name)}/json`);
    const kept = Object.entries(info.releases ?? {}).filter(([, files]) => files.some((f) => !f.yanked)).map(([v]) => v);
    return (lineOf(channel) ? newest(kept, channel) : newest(kept)) ?? info.info.version;
  },
  async crates({ name, channel = "latest" }) {
    const info = await getJson(`https://crates.io/api/v1/crates/${encodeURIComponent(name)}`);
    if (lineOf(channel)) return newest(info.versions.filter((v) => !v.yanked).map((v) => v.num), channel);
    return info.crate.max_stable_version ?? info.crate.max_version;
  },
  async github({ name, repo: at = name, channel = "latest", verified }) {
    const repo = at.replace(/^https:\/\/github\.com\//, "").replace(/\.git$/, "");
    if (!/^[\w.-]+\/[\w.-]+$/.test(repo)) throw new Error("a GitHub upstream is named owner/repo, or says its repo");
    if (channel === "latest" && !isRevision(verified)) {
      try {
        const token = process.env.GITHUB_TOKEN;
        const release = await getJson(`https://api.github.com/repos/${repo}/releases/latest`, token ? { authorization: `Bearer ${token}` } : {});
        if (parse(release.tag_name)) return release.tag_name;
      } catch {
        // No release, no more questions this hour, or no way there: its tags say.
      }
    }
    return fromGit(`https://github.com/${repo}`, channel, verified);
  },
  git: ({ name, channel, verified }) => fromGit(name, channel, verified),
};

// The newest version of an upstream: { latest } or { error }, never thrown.
// A manual one has neither, since only a person can say.
export async function latestOf(upstream) {
  if (upstream.registry === "manual") return {};
  try {
    const given = Object.fromEntries(Object.entries(upstream).filter(([, v]) => v !== null));
    const latest = await SOURCES[upstream.registry](given);
    // What comes from outside is a version or nothing: it's printed, passed
    // to package managers and put in an issue.
    if (!/^[0-9A-Za-z][0-9A-Za-z.+_-]{0,63}$/.test(latest)) throw new Error("its newest version isn't one");
    return { latest: /^v\d/.test(latest) ? latest.slice(1) : latest };
  } catch (e) {
    return { error: e.message };
  }
}
