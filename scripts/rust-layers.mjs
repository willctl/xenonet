// The Rust core's layering (docs/design/direction.md, "The target shape";
// docs/design/rust-core.md, "The layering"). Every crate in crates/ is in
// one class, and each class has its rules:
//
// - Base crates (BASE): xenonet-text, xenonet-os and xenonet-model, the
//   formats, the machine and the shared vocabulary every crate uses. They
//   count toward no limit.
// - Core library crates: every crate in crates/ not classed below, a new
//   one included. Each has at most three internal dependencies besides the
//   base crates.
// - Composition crates (COMPOSITION): each holds a domain's runtime and
//   wires several domains together. Each has a ceiling at its count when
//   the ceilings were set, tagged with the phase of docs/design/
//   direction.md's order of work it's to come down in and why it needs
//   that many: the check fails when it goes over, and when it drops below
//   without its ceiling being lowered here, so a ceiling only ever comes
//   down.
// - Surfaces (SURFACES): xenonet-http, xenonet-mcp and xenonet-console
//   import xenonet-api and the base crates and nothing else. What else a
//   surface needs, the root gives it (a trait or the data it reads), or it
//   asks the xenonet binary.
// - The composition root (ROOT): xenonet-service (compose/, with the
//   engine's runtime, remote actors' cores and the integrations; serve.rs,
//   the actor gateway, A2A and the other servers) and xenonet-cli (the binary,
//   whose `serve()` composes). No limit, and no other crate depends on
//   either.
//
// And for every crate but the surfaces and the root: it never depends on a
// surface crate or an adapter crate, and never holds a registry id literal
// (an app's or an actor product's id), since what it knows of a platform
// comes through the adapter registry. The demo's made-up world
// (xenonet-demo) is wired in by the surfaces, the root and the map's demo
// driver alone. Dependencies count as Cargo.toml lists them, a target's
// included and dev-dependencies left out.
//
//   node scripts/rust-layers.mjs            fails on a breach
//   node scripts/rust-layers.mjs --report   lists every breach and each
//                                           crate's count, without failing
//
// xenonet-adapter is the registry itself, and adapters (adapters/*) may
// name their own platform; the demo names the apps it makes sessions for.
// xenonet-harness is a library of the programs themselves, a module each,
// which Xenolith takes without the registry.
// A generic adapter (GENERIC: one protocol, for whichever apps the
// registry names, as xenonet-acp, xenonet-a2a and xenonet-mcp-catalog
// are) may not: it's held
// to the core's rule on literals, and depends on no platform's adapter,
// surface or root.
// Nor does a core or a composition crate hold a vendor's address: a URL to
// anywhere but XenoNet's own and the formats it writes (ADDRESSES), or the
// few still there, each with why (NOT_MOVED_YET). An app's or a provider's
// endpoint is its adapter's, behind the Platform trait, so what changes
// with a vendor changes in one place.
//
// Test code is left out: what follows a `#[cfg(test)]`, files a test
// module includes (`#[cfg(test)] #[path = "…"] mod …;`), tests/, and
// dev-dependencies. So are attribute lines (`#[serde(…)]`,
// `#[schemars(…)]`) and the model's schema macros (`open!`, `tag!`,
// `constant!`, `pattern!`): there an id is a document's wire name, written
// into its schema, not a branch on a platform.
//
// Xenolith (XENOLITH: xenolith/rust, its own workspace) takes XenoNet's
// libraries, never its app: its crates, and its workspace's dependency
// table, name no XenoNet crate but xenonet-id, -log, -authz, -net and -harness
// and the base crates. No crate of XenoNet's depends on a crate of Xenolith's.
import fs from "node:fs";
import path from "node:path";
import { workspaceBreaches } from "./throwaway-rule.mjs";

const root = path.resolve(new URL("..", import.meta.url).pathname);
const report = process.argv.includes("--report");
const BASE = new Set(["xenonet-text", "xenonet-os", "xenonet-model"]);
// The composition crates' ceilings, the phase each is to come down in, and
// why it needs that many now.
const COMPOSITION = {
  "xenonet-state": { ceiling: 7, phase: 7, why: "the map's runtime drives the readers, the store, the saved state, the blocks, the components and the demo's world beside the map's data" },
  "xenonet-doctor": { ceiling: 4, phase: 7, why: "its verdicts read the components, the drift log and the registry's checks, through the cores' traits" },
};
// The surfaces: xenonet-api and the base crates alone.
const SURFACES = {
  "xenonet-http": { only: ["xenonet-api"] },
  "xenonet-mcp": { only: ["xenonet-api"] },
  "xenonet-console": { only: ["xenonet-api"] },
};
const ROOT = new Set(["xenonet-service", "xenonet-cli"]);
// What may depend on the demo besides the surfaces and the root: the map's
// demo driver.
const DEMO_USERS = new Set([...Object.keys(SURFACES), ...ROOT, "xenonet-state"]);
// Crates whose literals aren't the core's: the registry, the demo, and the
// library that runs the agent programs.
const NAMING = new Set(["xenonet-adapter", "xenonet-demo", "xenonet-harness"]);
// The generic adapters, by package name.
const GENERIC = new Set(["xenonet-acp", "xenonet-a2a", "xenonet-mcp-catalog"]);
// What Xenolith may take of XenoNet's: the libraries, and the base crates
// they bring.
const XENOLITH = { dir: "xenolith/rust", may: new Set(["xenonet-id", "xenonet-log", "xenonet-authz", "xenonet-net", "xenonet-harness", ...BASE]) };

// Words that are an app's id and also something else: a literal the check
// would count, kept because there it isn't an app. Each entry is a file, the
// exact text on the line, and why. Add one only where the word means
// something other than the app; never for a branch on the app.
const NOT_AN_APP = [
  { file: "crates/xenonet-net/src/svc2.rs", text: `"cursor" => (1..=200)`, why: "a transcript page's cursor parameter in a window read" },
  { file: "adapters/mcp-catalog/src/info.rs", text: `"cursor": self.state.get("cursor")`, why: "the MCP status listing's page cursor" },
  { file: "adapters/mcp-catalog/src/info.rs", text: `c.state.insert("cursor".into(), Value::Null);`, why: "the MCP status listing's page cursor" },
  { file: "adapters/mcp-catalog/src/info.rs", text: `let cursor = c.state.get("cursor").cloned();`, why: "the MCP status listing's page cursor" },
  { file: "adapters/mcp-catalog/src/info.rs", text: `c.state.insert("cursor".into(), next_cursor`, why: "the MCP status listing's page cursor" },
  { file: "adapters/mcp-catalog/src/catalog.rs", text: `json!({ "cursor": c })`, why: "an MCP list request's page cursor" },
  { file: "crates/xenonet-actors/src/assistant/service.rs", text: `self.args.get("cursor")`, why: "a read's page cursor argument" },
  { file: "crates/xenonet-state/src/state.rs", text: `"rules": list, "codex": codex })`, why: "the project detection answer's field for the sorter's picks, a wire name the HTTP goldens pin" },
];

// The addresses that are no vendor's: XenoNet's own, and the names of the
// formats its files are in.
const ADDRESSES = [/^https:\/\/github\\?\.com\/willctl\//, /^https:\/\/xenonet\.dev\//, /^https:\/\/json-schema\.org\//, /^http:\/\/www\.apple\.com\/DTDs\//, /^http:\/\/schemas\.microsoft\.com\//, /^http:\/\/www\.freedesktop\.org\/standards\//, /^https?:\/\/(127\.0\.0\.1|localhost)\b/];
// The vendors' addresses a core crate still holds, by file, and why. One
// that's gone comes out of here, so the list only gets shorter.
const NOT_MOVED_YET = {
  "crates/xenonet-actors/src/assistant/tunnel_client.rs": "OpenAI's tunnel-client, which the cloud assistants' tunnels run",
  "crates/xenonet-actors/src/assistant/tunnels.rs": "OpenAI's guide to those tunnels",
  "crates/xenonet-sources/src/openrouter_usage.rs": "OpenRouter's use, by the key the sorter's decisions use",
  "crates/xenonet-state/src/decide.rs": "OpenRouter's decisions, which the sorter asks for",
};

const apps = JSON.parse(fs.readFileSync(path.join(root, "crates/xenonet-adapter/src/apps.json"), "utf8"));
const ids = apps.map((a) => a.id);
const products = ["hermes-agent", "grok-bot", "muse", "dots"];
const literals = new RegExp(`"(${[...ids, ...products].map((s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|")})"`, "g");

function crates(dir) {
  const at = path.join(root, dir);
  if (!fs.existsSync(at)) return [];
  return fs.readdirSync(at).filter((n) => fs.existsSync(path.join(at, n, "Cargo.toml"))).map((n) => ({ name: n, dir: path.join(at, n) }));
}

// A crate's dependencies on XenoNet's own crates (or, with prefix
// "xenolith", Xenolith's), dev-dependencies left out unless `dev`.
function deps(cargoToml, { prefix = "xenonet", dev = false } = {}) {
  const text = fs.readFileSync(cargoToml, "utf8");
  const out = new Set();
  let section = "";
  for (const line of text.split("\n")) {
    const t = line.trim();
    const head = /^\[(.+)\]$/.exec(t);
    if (head) section = head[1];
    if (!/(^|\.)dependencies$/.test(section) || (!dev && /dev-dependencies$/.test(section))) continue;
    const m = new RegExp(`^(${prefix}-[a-z-]+)\\s*(\\.workspace|=)`).exec(t);
    if (m) out.add(m[1]);
  }
  return out;
}

const packageName = (dir) => /^name\s*=\s*"([^"]+)"/m.exec(fs.readFileSync(path.join(dir, "Cargo.toml"), "utf8"))?.[1] ?? path.basename(dir);
const ADAPTERS = new Set(crates("adapters").map((c) => packageName(c.dir)));

function* rustFiles(dir) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) yield* rustFiles(p);
    else if (e.name.endsWith(".rs")) yield p;
  }
}

// The files a crate's test modules are in: test code too.
function testFiles(src) {
  const out = new Set();
  for (const f of rustFiles(src)) {
    const text = fs.readFileSync(f, "utf8");
    for (const m of text.matchAll(/#\[cfg\(test\)\]\s*(?:#\[[^\]]*\]\s*)*#\[path\s*=\s*"([^"]+)"\]/g)) {
      out.add(path.resolve(path.dirname(f), m[1]));
    }
    // One in a file of its own, by its name: beside mod.rs, or in the
    // folder of the module it's under.
    const own = path.basename(f, ".rs");
    const under = ["lib", "main", "mod"].includes(own) ? path.dirname(f) : path.join(path.dirname(f), own);
    for (const m of text.matchAll(/#\[cfg\(test\)\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+);/g)) {
      out.add(path.join(under, `${m[1]}.rs`)).add(path.join(under, m[1], "mod.rs"));
    }
  }
  return out;
}

const breaches = [];
const counts = [];
// The files of NOT_MOVED_YET that do hold one.
const addressed = new Set();
const names = new Set(crates("crates").map((c) => c.name));
for (const n of [...BASE, ...Object.keys(COMPOSITION), ...Object.keys(SURFACES), ...ROOT]) {
  if (!names.has(n)) breaches.push(`${n} is classed in scripts/rust-layers.mjs, and there's no such crate: take it out`);
}
for (const c of crates("crates")) {
  const all = deps(path.join(c.dir, "Cargo.toml"));
  const counted = [...all].filter((d) => !BASE.has(d)).sort();
  const n = counted.length;
  if (ROOT.has(c.name)) {
    counts.push(`${c.name}: ${n} (the root, no limit)`);
    continue;
  }
  for (const d of all) {
    if (ROOT.has(d)) breaches.push(`${c.name} depends on the composition root's ${d}`);
  }
  const surface = SURFACES[c.name];
  const kept = surface ?? COMPOSITION[c.name];
  if (surface?.only) {
    const others = counted.filter((d) => !surface.only.includes(d));
    if (others.length) breaches.push(`${c.name} is a surface on ${surface.only.join(", ")} and the base crates alone, and depends on ${others.join(", ")}`);
    counts.push(`${c.name}: ${n} (surface: ${surface.only.join(", ")} and the base crates only)`);
  } else if (kept) {
    const kind = surface ? "surface" : "composition";
    if (n > kept.ceiling) breaches.push(`${c.name} has ${n} internal dependencies besides the base crates, over its ceiling of ${kept.ceiling} (${counted.join(", ")})`);
    if (n < kept.ceiling) breaches.push(`${c.name} has ${n} internal dependencies besides the base crates, under its ceiling of ${kept.ceiling}: lower the ceiling to ${n} in scripts/rust-layers.mjs`);
    counts.push(`${c.name}: ${n} (${kind}, ceiling ${kept.ceiling} until phase ${kept.phase}: ${kept.why})`);
  } else if (BASE.has(c.name)) {
    counts.push(`${c.name}: ${n} (base)`);
  } else {
    if (n > 3) breaches.push(`${c.name} has ${n} internal dependencies besides the base crates, and a core crate has at most 3 (${counted.join(", ")})`);
    counts.push(`${c.name}: ${n} (core, at most 3)`);
  }
  if (surface) continue;
  for (const d of all) {
    if (SURFACES[d]) breaches.push(`${c.name} depends on the surface crate ${d}`);
    if (ADAPTERS.has(d) && c.name !== "xenonet-adapter") breaches.push(`${c.name} depends on the adapter crate ${d}`);
    if (d === "xenonet-demo" && !DEMO_USERS.has(c.name)) breaches.push(`${c.name} depends on the demo's world (xenonet-demo)`);
  }
  if (NAMING.has(c.name)) continue;
  literalBreaches(c.dir);
  addressBreaches(c.dir);
}
for (const f of Object.keys(NOT_MOVED_YET)) {
  if (!addressed.has(f)) breaches.push(`${f} holds no vendor's address now: take it out of NOT_MOVED_YET in scripts/rust-layers.mjs`);
}

for (const n of GENERIC) {
  if (!ADAPTERS.has(n)) breaches.push(`${n} is classed as a generic adapter in scripts/rust-layers.mjs, and there's no such crate: take it out`);
}
for (const c of crates("adapters")) {
  const name = packageName(c.dir);
  if (!GENERIC.has(name)) continue;
  for (const d of deps(path.join(c.dir, "Cargo.toml"))) {
    if (ADAPTERS.has(d)) breaches.push(`${name} is a generic adapter, and depends on the adapter crate ${d}`);
    if (SURFACES[d] || ROOT.has(d)) breaches.push(`${name} is a generic adapter, and depends on ${d}`);
  }
  literalBreaches(c.dir);
}

// Xenolith: the libraries and the base crates, never the app, and nothing
// of XenoNet's depends on it. Its dev-dependencies count too: a test that
// links the service links the app.
{
  const may = [...XENOLITH.may].join(", ");
  const manifests = [{ name: `${XENOLITH.dir}'s workspace`, file: path.join(root, XENOLITH.dir, "Cargo.toml") }, ...crates(`${XENOLITH.dir}/crates`).map((c) => ({ name: packageName(c.dir), file: path.join(c.dir, "Cargo.toml") }))];
  for (const m of manifests) {
    const all = deps(m.file, { dev: true });
    const others = [...all].filter((d) => !XENOLITH.may.has(d)).sort();
    if (others.length) breaches.push(`${m.name} is Xenolith's, which takes ${may} alone of XenoNet's, and depends on ${others.join(", ")}`);
    if (!m.name.endsWith("workspace")) counts.push(`${m.name}: ${[...all].filter((d) => !BASE.has(d)).length} (Xenolith: ${may} only)`);
  }
  for (const c of [...crates("crates"), ...crates("adapters")]) {
    const theirs = [...deps(path.join(c.dir, "Cargo.toml"), { prefix: "xenolith", dev: true })];
    if (theirs.length) breaches.push(`${packageName(c.dir)} depends on Xenolith's ${theirs.join(", ")}: Xenolith takes XenoNet's libraries, never the other way`);
  }
}

// Adytum (github.com/willctl/adytum) makes the cells XenoNet confines work
// in. It is one crate, `adytum`. With no features (its types, wall rules
// and process runner) it is a library any crate may use; its features
// (lima and openshell, the drivers that make VMs and sandboxes; doctor;
// testing, the fakes) run only in the composition root and the doctor, so
// the engine reaches a cell through a trait. So the workspace lists it with
// `default-features = false` and no features, a crate takes it from there,
// and only those crates add features, `testing` in dev-dependencies alone.
// Eidolon only in the root. Adytum takes nothing of XenoNet's, which its own
// repository checks.
{
  const RUNTIME_USERS = new Set([...ROOT, "xenonet-doctor"]);
  // Each line of a manifest that names the adytum crate, with its section.
  const adytumLines = (file) => {
    const out = [];
    let section = "";
    for (const line of fs.readFileSync(file, "utf8").split("\n")) {
      const t = line.trim();
      const head = /^\[(.+)\]$/.exec(t);
      if (head) section = head[1];
      if (/(^|\.)dependencies\.adytum$/.test(section) && head) out.push({ section, text: t, table: true });
      else if (/(^|\.)dependencies$/.test(section) && /^adytum\s*(\.workspace|=)/.test(t)) out.push({ section, text: t });
    }
    return out;
  };
  const listed = adytumLines(path.join(root, "Cargo.toml")).find((l) => l.section === "workspace.dependencies");
  if (listed && !(/default-features\s*=\s*false/.test(listed.text) && !/\bfeatures\s*=/.test(listed.text.replace(/default-features/, "")))) {
    breaches.push(`the workspace lists adytum with features (${listed.text}): list it with default-features = false and no features, and let the crates that may add them do so`);
  }
  for (const c of [...crates("crates"), ...crates("adapters")]) {
    const name = packageName(c.dir);
    const file = path.join(c.dir, "Cargo.toml");
    for (const d of deps(file, { prefix: "adytum", dev: true })) breaches.push(`${name} depends on ${d}: Adytum is one crate, adytum, now`);
    for (const l of adytumLines(file)) {
      const dev = /dev-dependencies$/.test(l.section);
      const features = /\bfeatures\s*=/.test(l.text.replace(/default-features/, ""));
      if (l.table || !/workspace\s*=\s*true|^adytum\.workspace/.test(l.text)) breaches.push(`${name} takes adytum other than from the workspace, as adytum.workspace = true or { workspace = true, features = [...] } (${l.text})`);
      else if (features && !RUNTIME_USERS.has(name)) breaches.push(`${name} turns on Adytum's features (${l.text}): only ${[...RUNTIME_USERS].join(", ")} may; the others take adytum with none`);
      else if (!dev && /"testing"/.test(l.text)) breaches.push(`${name} turns on Adytum's testing feature outside its dev-dependencies (${l.text})`);
    }
    for (const d of deps(file, { prefix: "eidolon" })) {
      if (!ROOT.has(name)) breaches.push(`${name} depends on Eidolon's ${d}, which only ${[...ROOT].join(", ")} may use`);
    }
  }
}

// The throwaway mode's feature and the keys' testing feature
// (scripts/throwaway-rule.mjs): a whitelist over what cargo metadata says.
breaches.push(...workspaceBreaches(root));

// Each file of a crate outside its tests, as its path from the root and
// its lines that aren't comments.
function* codeOf(dir) {
  const src = path.join(dir, "src");
  if (!fs.existsSync(src)) return;
  const tests = testFiles(src);
  for (const f of rustFiles(src)) {
    if (tests.has(f)) continue;
    const code = fs.readFileSync(f, "utf8").split(/^#\[cfg\(test\)\]/m)[0];
    yield { rel: path.relative(root, f).split(path.sep).join("/"), lines: code.split("\n").filter((l) => !l.trim().startsWith("//")) };
  }
}

// A crate's vendor addresses outside its tests, as breaches.
function addressBreaches(dir) {
  for (const { rel, lines } of codeOf(dir)) {
    const found = lines.flatMap((l) => l.match(/https?:\/\/[A-Za-z0-9][^\s"'<>)]*/g) ?? []).filter((u) => !ADDRESSES.some((a) => a.test(u)));
    if (!found.length) continue;
    if (NOT_MOVED_YET[rel]) addressed.add(rel);
    else breaches.push(`${rel} holds a vendor's address (${found.join(", ")}): it belongs to the adapter that knows the vendor, behind the Platform trait`);
  }
}

// A crate's registry id literals outside its tests, as breaches.
function literalBreaches(dir) {
  for (const { rel, lines } of codeOf(dir)) {
    let n = 0;
    for (const line of lines) {
      const t = line.trim();
      if (/^#\[(serde|schemars)\(/.test(t) || /^(crate::)?(open|tag|constant|pattern)!\(/.test(t)) continue;
      if (NOT_AN_APP.some((a) => a.file === rel && line.includes(a.text))) continue;
      n += (line.match(literals) || []).length;
    }
    if (n) breaches.push(`${rel}: ${n} registry id literal${n === 1 ? "" : "s"}`);
  }
}

if (report) process.stderr.write(`Internal dependencies besides the base crates:\n  ${counts.join("\n  ")}\n`);
if (breaches.length) {
  process.stderr.write(`${breaches.length} layering breach${breaches.length === 1 ? "" : "es"}:\n  ${breaches.join("\n  ")}\n`);
  if (!report) process.exit(1);
} else {
  process.stderr.write("Every crate keeps to its class: the core depends on no surface and names no platform, and no crate is over its limit.\n");
}
