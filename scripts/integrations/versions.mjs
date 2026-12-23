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

// How long a version has been out before it's taken, in days. One published by
// somebody who took over a package is mostly found and pulled within the
// first days, so the ones who wait never run it.
export const MIN_AGE_DAYS = 3;
const DAY_MS = 86_400_000;

// Each gives { newest, out, gone }: the newest version in the channel, the
// day each version came out where the registry says ({} where it doesn't),
// and the versions withdrawn since. `young(day)` is whether a day is too
// recent, for the registry that says only the newest one's until asked again.
const SOURCES = {
  async npm({ name, channel = "latest" }) {
    // The short form of this has no days.
    const info = await getJson(`https://registry.npmjs.org/${name.replace("/", "%2f")}`);
    const versions = info.versions ?? {};
    const v = info["dist-tags"]?.[channel] ?? (lineOf(channel) ? newest(Object.keys(versions), channel) : null);
    if (!v) throw new Error(`npm has no "${channel}" of it`);
    return { newest: v, out: Object.fromEntries(Object.keys(versions).map((n) => [n, info.time?.[n]])), gone: Object.keys(versions).filter((n) => versions[n].deprecated) };
  },
  async pypi({ name, channel = "latest" }) {
    const info = await getJson(`https://pypi.org/pypi/${encodeURIComponent(name)}/json`);
    const kept = Object.entries(info.releases ?? {}).filter(([, files]) => files.some((f) => !f.yanked));
    const names = kept.map(([v]) => v);
    return { newest: (lineOf(channel) ? newest(names, channel) : newest(names)) ?? info.info.version, out: Object.fromEntries(kept.map(([v, files]) => [v, files.map((f) => f.upload_time_iso_8601).filter(Boolean).sort().at(-1)])) };
  },
  async crates({ name, channel = "latest" }) {
    const info = await getJson(`https://crates.io/api/v1/crates/${encodeURIComponent(name)}`);
    const kept = (info.versions ?? []).filter((v) => !v.yanked);
    const top = lineOf(channel) ? newest(kept.map((v) => v.num), channel) : (info.crate.max_stable_version ?? info.crate.max_version);
    return { newest: top, out: Object.fromEntries(kept.map((v) => [v.num, v.created_at])) };
  },
  async github({ name, repo: at = name, channel = "latest", verified }, young) {
    const repo = at.replace(/^https:\/\/github\.com\//, "").replace(/\.git$/, "");
    if (!/^[\w.-]+\/[\w.-]+$/.test(repo)) throw new Error("a GitHub upstream is named owner/repo, or says its repo");
    if (channel === "latest" && !isRevision(verified)) {
      const token = process.env.GITHUB_TOKEN;
      const ask = (rest) => getJson(`https://api.github.com/repos/${repo}/releases${rest}`, token ? { authorization: `Bearer ${token}` } : {});
      let release = null;
      try {
        release = await ask("/latest");
      } catch {
        // No release, no more questions this hour, or no way there: its tags say.
      }
      if (release && parse(release.tag_name)) {
        const out = { [release.tag_name]: release.published_at };
        if (young(release.published_at)) {
          // Without the others, the newest is only too new to take.
          const others = await ask("?per_page=50").catch(() => []);
          for (const r of others) if (!r.draft && !r.prerelease && parse(r.tag_name)) out[r.tag_name] = r.published_at;
        }
        return { newest: release.tag_name, out };
      }
    }
    return { newest: await fromGit(`https://github.com/${repo}`, channel, verified), out: {} };
  },
  git: async ({ name, channel, verified }) => ({ newest: await fromGit(name, channel, verified), out: {} }),
};

const plain = (v) => (/^v\d/.test(v) ? v.slice(1) : v);
const dayOf = (at) => (Number.isNaN(Date.parse(at ?? "")) ? null : new Date(at).toISOString());

function ask(upstream, young) {
  return SOURCES[upstream.registry](Object.fromEntries(Object.entries(upstream).filter(([, v]) => v !== null)), young);
}

// The newest version of an upstream that has been out `minAge` days, never
// thrown: { latest, published }, or { error }. A newer one that hasn't is
// `young` ({ version, published }), and `latest` is then null where the
// registry has no older one to take. `undated` says the registry has no day
// for it: a git tag has only the one its author wrote. A manual upstream has
// none of these, since only a person can say.
export async function latestOf(upstream, { minAge = MIN_AGE_DAYS, now = Date.now() } = {}) {
  if (upstream.registry === "manual") return {};
  const young = (at) => dayOf(at) !== null && now - Date.parse(at) < minAge * DAY_MS;
  try {
    const { newest: top, out, gone = [] } = await ask(upstream, young);
    // What comes from outside is a version or nothing: it's printed, passed
    // to package managers and put in an issue.
    const safe = (v) => /^[0-9A-Za-z][0-9A-Za-z.+_-]{0,63}$/.test(v);
    if (!safe(top)) throw new Error("its newest version isn't one");
    const published = dayOf(out[top]);
    if (!published) return { latest: plain(top), undated: true };
    if (!young(published)) return { latest: plain(top), published };
    const old = Object.keys(out).filter((v) => safe(v) && dayOf(out[v]) && !young(out[v]) && !gone.includes(v) && compare(v, top) < 0);
    const settled = newest(old, upstream.channel);
    return { latest: settled && plain(settled), ...(settled && { published: dayOf(out[settled]) }), young: { version: plain(top), published } };
  } catch (e) {
    return { error: e.message };
  }
}

// The day one version of an upstream came out, or null when its registry
// doesn't say.
export async function publishedOf(upstream, version) {
  if (upstream.registry === "manual") return null;
  try {
    const { out } = await ask(upstream, () => true);
    const at = Object.keys(out).find((v) => plain(v) === plain(version));
    return at ? dayOf(out[at]) : null;
  } catch {
    return null;
  }
}
