// The integrations' records (integrations/<id>/integration.json): reading
// them, and what `check` holds them to. Offline: everything here is in the
// repository.
import fs from "node:fs";
import path from "node:path";
import { compare, isRevision, parse, sameRevision } from "./versions.mjs";

const readJson = (file) => JSON.parse(fs.readFileSync(file, "utf8"));
const inside = (root, rel) => {
  const at = path.resolve(root, rel);
  return at.startsWith(path.resolve(root) + path.sep) ? at : null;
};

// Every record: { id, dir, record } or { id, dir, error } for one that
// can't be read, by id.
export function readRecords(root) {
  const base = path.join(root, "integrations");
  if (!fs.existsSync(base)) return [];
  return fs
    .readdirSync(base, { withFileTypes: true })
    .filter((e) => e.isDirectory())
    .map((e) => e.name)
    .sort()
    .map((id) => {
      const dir = path.join(base, id);
      try {
        return { id, dir, record: readJson(path.join(dir, "integration.json")) };
      } catch (e) {
        return { id, dir, error: e.code === "ENOENT" ? "integration.json is missing" : `integration.json can't be read: ${e.message}` };
      }
    });
}

// The integration an app of the registry is: the one named as its first
// product is ("openai/codex" is codex), or as the app itself where it has
// no product.
export const integrationOf = (app) => app.products?.[0]?.split("/")[1] ?? app.id;

// An app XenoNet does nothing with but show has only its names.
const onlyNamed = (app) => Object.keys(app).every((k) => ["id", "name", "numbat"].includes(k));

// What the repository builds with, from the manifests and lockfiles:
// pin(upstream) gives { versions, where } for one XenoNet pins, or null.
// `every` says all of them must be the one verified, not one of them.
export function readPins(root) {
  const text = (file) => (fs.existsSync(path.join(root, file)) ? fs.readFileSync(path.join(root, file), "utf8") : "");
  const deps = /\[workspace\.dependencies\]\n([\s\S]*?)(?=\n\[|$)/.exec(text("Cargo.toml"))?.[1] ?? "";
  const cargo = new Map();
  for (const [, name, spec] of deps.matchAll(/^([\w-]+)\s*=\s*(.+)$/gm)) {
    const field = (k) => new RegExp(`\\b${k}\\s*=\\s*"([^"]+)"`).exec(spec)?.[1];
    if (field("path")) continue;
    cargo.set(field("package") ?? name, { req: /^"([^"]+)"/.exec(spec)?.[1] ?? field("version"), git: field("git"), rev: field("rev") });
  }
  const locked = new Map();
  for (const block of text("Cargo.lock").split("[[package]]").slice(1)) {
    const field = (k) => new RegExp(`^${k} = "([^"]+)"`, "m").exec(block)?.[1];
    locked.set(field("name"), [...(locked.get(field("name")) ?? []), field("version")]);
  }
  const pkg = text("package.json") ? JSON.parse(text("package.json")) : {};
  const npm = { ...pkg.dependencies, ...pkg.devDependencies, ...pkg.optionalDependencies };
  const lock = text("package-lock.json") ? JSON.parse(text("package-lock.json")).packages : {};
  const toolchain = /^channel\s*=\s*"([^"]+)"/m.exec(text("rust-toolchain.toml"))?.[1];

  // The workflows' actions, each pinned by commit with its version beside it.
  // Xenolith's workflows (xenolith*.yml) are its own, moved with Xenolith.
  const flows = path.join(root, ".github/workflows");
  const actions = new Map();
  for (const file of fs.existsSync(flows) ? fs.readdirSync(flows).filter((f) => /^(?!xenolith).*\.ya?ml$/.test(f)) : []) {
    for (const [, name, version] of text(`.github/workflows/${file}`).matchAll(/\buses: ([\w.-]+\/[\w.-]+)[\w./-]*@[0-9a-f]{40} # v?(\S+)/g)) actions.set(name, new Set([...(actions.get(name) ?? []), version]));
  }

  return function pin({ name: called, repo: at, registry }) {
    const name = registry === "github" ? (at ?? called) : called;
    if (registry === "crates" && cargo.get(name)?.req) {
      const { req } = cargo.get(name);
      const versions = (locked.get(name) ?? []).filter((v) => meets(req, v));
      return { versions: versions.length ? versions : [req.replace(/^[=^~]/, "")], where: "Cargo.lock" };
    }
    if (registry === "npm" && npm[name]) {
      const v = lock[`node_modules/${name}`]?.version;
      return v ? { versions: [v], where: "package-lock.json" } : { versions: [npm[name].replace(/^[~^=]/, "")], where: "package.json" };
    }
    if ((registry === "github" || registry === "git") && toolchain && /(^|\/)rust-lang\/rust(\.git)?$/.test(name)) return { versions: [toolchain], where: "rust-toolchain.toml" };
    if (registry === "github" && actions.has(name)) return { versions: [...actions.get(name)], where: ".github/workflows", every: true };
    if (registry === "manual" && /^rust$/i.test(name) && toolchain) return { versions: [toolchain], where: "rust-toolchain.toml" };
    if (registry === "github" || registry === "git") {
      const repo = (s) => s.replace(/^https:\/\/github\.com\//, "").replace(/\.git$/, "").toLowerCase();
      for (const [crate, d] of cargo) if (d.git && repo(d.git) === repo(name)) return { versions: [d.rev, ...(locked.get(crate) ?? [])].filter(Boolean), where: "Cargo.toml" };
    }
    return null;
  };
}

// Whether a version meets a requirement as Cargo reads one: "=1.2.3"
// exactly, and "1.2" as anything compatible with it.
function meets(req, version) {
  if (req.startsWith("=")) return compare(req.slice(1).trim(), version) === 0;
  const [want, have] = [parse(req.replace(/^[\^~]/, "")), parse(version)];
  if (!want || !have) return true;
  const fixed = want.n.findIndex((n) => n > 0);
  const upto = fixed < 0 ? want.n.length : fixed + 1;
  return want.n.slice(0, upto).every((n, i) => have.n[i] === n) && compare(version, req.replace(/^[\^~]/, "")) >= 0;
}

const sameVersion = (a, b) => a === b || sameRevision(a, b) || (!isRevision(a) && !isRevision(b) && compare(a, b) === 0);

// Every contract file in an integration's folder, as contract/<path>.
export function contractFiles(dir) {
  const base = path.join(dir, "contract");
  if (!fs.existsSync(base)) return [];
  return fs
    .readdirSync(base, { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile())
    .map((e) => path.relative(dir, path.join(e.parentPath, e.name)).split(path.sep).join("/"))
    .sort();
}

const CONTRACT_MAX = 150_000;

// What's wrong with the records, a line each: `problems` fail the check,
// `notes` don't. `fits(record)` holds a record to integration/v1 and says
// { errors, undeclared }.
export function checkRecords({ root, records, apps, fits, today = new Date().toISOString().slice(0, 10) }) {
  const problems = [];
  const notes = [];
  const pin = readPins(root);
  const good = [];
  for (const { id, dir, record, error } of records) {
    const say = (what) => problems.push(`integrations/${id}: ${what}`);
    if (error) {
      say(error);
      continue;
    }
    const { errors, undeclared } = fits(record);
    if (errors.length) {
      for (const e of errors) say(`integration.json doesn't fit schemas/integration/v1.json: ${e}`);
      continue;
    }
    good.push(record);
    for (const u of undeclared) notes.push(`integrations/${id}: integration.json has a field the schema doesn't: ${u}`);
    if (record.id !== id) say(`its id is ${record.id}, and its folder ${id}`);
    for (const p of record.owner) if (!inside(root, p) || !fs.existsSync(inside(root, p))) say(`owner ${p} doesn't exist`);
    const named = new Set();
    for (const s of record.surfaces) {
      for (const p of s.used) if (!inside(root, p) || !fs.existsSync(inside(root, p))) say(`surface "${s.name}": used path ${p} doesn't exist`);
      if (!s.snapshot) continue;
      named.add(s.snapshot);
      if (!inside(dir, s.snapshot)) say(`surface "${s.name}": its snapshot ${s.snapshot} isn't in the integration's folder`);
      else if (!fs.existsSync(path.join(dir, s.snapshot))) say(`surface "${s.name}": its snapshot ${s.snapshot} doesn't exist${fs.existsSync(path.join(dir, "probe.mjs")) ? ` (npm run integrations -- probe ${id} --write records it)` : ""}`);
    }
    for (const f of contractFiles(dir)) {
      if (!named.has(f)) notes.push(`integrations/${id}: no surface names ${f}`);
      const size = fs.statSync(path.join(dir, f)).size;
      if (size > CONTRACT_MAX) say(`${f} is ${Math.round(size / 1000)} KB: keep only the part XenoNet depends on`);
    }
    for (const u of record.upstream) {
      const what = `upstream ${u.name}`;
      if (u.verified && !u.checked) say(`${what}: verified with ${u.verified}, but no day it was checked`);
      if (u.checked && u.checked > today) say(`${what}: checked on ${u.checked}, which is still to come`);
      if (u.registry === "manual" && !u.page) say(`${what}: a manual upstream needs the page a person reads`);
      if (!u.verified && !record.unverified.length) say(`${what}: no version is verified, so "unverified" must say what couldn't be checked and how to`);
      const pinned = pin(u);
      if (pinned && u.verified && !pinned.versions[pinned.every ? "every" : "some"]((v) => sameVersion(v, u.verified))) say(`${what}: verified with ${u.verified}, but ${pinned.where} has ${pinned.versions.join(" and ")}`);
    }
  }
  // An unreadable or ill-fitting record still counts as there: its own
  // problem is already on the list.
  const there = new Set(records.map((r) => r.id));
  const broken = records.length !== good.length;
  const adapters = path.join(root, "adapters");
  if (fs.existsSync(adapters)) {
    for (const e of fs.readdirSync(adapters, { withFileTypes: true })) {
      // adapters/all installs the others: it integrates with nothing.
      if (!e.isDirectory() || e.name === "all" || !fs.existsSync(path.join(adapters, e.name, "Cargo.toml"))) continue;
      const own = `adapters/${e.name}`;
      if (!good.some((r) => r.owner.some((p) => p.replace(/\/$/, "") === own || p.startsWith(`${own}/`)))) problems.push(`${own}: no integration's "owner" names it${broken ? " (of those that can be read)" : ""}`);
    }
  }
  const seen = new Map();
  for (const app of apps) {
    const id = integrationOf(app);
    if (onlyNamed(app)) continue;
    if (!there.has(id)) problems.push(`src/shared/apps.js: ${app.id} has no record: integrations/${id}/integration.json is missing`);
    if (seen.has(id)) problems.push(`src/shared/apps.js: ${app.id} and ${seen.get(id)} are both integrations/${id}`);
    seen.set(id, app.id);
    const record = good.find((r) => r.id === id);
    if (record && app.checked) {
      const says = record.upstream[0].verified;
      const line = `src/shared/apps.js: ${app.id} says checked ${app.checked}`;
      if (says === app.checked) notes.push(`${line}, as its record does: that line can go`);
      else problems.push(`${line}; its record says ${says ?? "none"} and is what's used: delete that line, then run node scripts/apps.mjs`);
    }
  }
  return { problems, notes };
}
