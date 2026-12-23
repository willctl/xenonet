// The integrations' records (integrations/, scripts/integrations.mjs):
// every record holds, and the tool says plainly what doesn't, what moved
// and which code that touches.
import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { APPS } from "../src/shared/apps.js";
import { withVersions } from "../scripts/apps.mjs";
import { fitter, ROOT, survey } from "../scripts/integrations.mjs";
import { checkRecords, readPins, readRecords } from "../scripts/integrations/records.mjs";
import { diff } from "../scripts/integrations/diff.mjs";
import { probe, runner, withoutSecrets, write } from "../scripts/integrations/probe.mjs";
import { compare, latestOf, newest, standing } from "../scripts/integrations/versions.mjs";

const fits = await fitter();

function scratch(t) {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "integrations-")));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function put(root, files) {
  for (const [name, content] of Object.entries(files)) {
    const at = path.join(root, name);
    fs.mkdirSync(path.dirname(at), { recursive: true });
    fs.writeFileSync(at, typeof content === "string" ? content : JSON.stringify(content));
  }
}

const RECORD = {
  schema: "integration/v1",
  id: "nova",
  name: "Nova",
  kind: "harness",
  owner: ["adapters/nova"],
  upstream: [{ name: "@nova/cli", registry: "npm", channel: "latest", verified: "1.2.0", checked: "2026-01-02" }],
  surfaces: [{ name: "events", how: "live", used: ["adapters/nova/src/events.rs"], snapshot: "contract/events.json", source: "nova --events", verified: "1.2.0" }],
  minimum: null,
  unverified: [],
  notes: "",
};

// A made-up repository with one adapter and its record, changed as told.
function repo(t, change = {}, files = {}) {
  const root = scratch(t);
  put(root, {
    "adapters/nova/Cargo.toml": '[package]\nname = "xenonet-nova"\n',
    "adapters/nova/src/events.rs": "",
    "integrations/nova/integration.json": { ...RECORD, ...change },
    "integrations/nova/contract/events.json": { events: ["start", "stop"] },
    ...files,
  });
  return root;
}
const checked = (root, apps = []) => checkRecords({ root, records: readRecords(root), apps, fits, today: "2026-02-01" });

test("the repository's records hold: npm run integrations -- check says what doesn't", () => {
  const { problems } = checkRecords({ root: ROOT, records: readRecords(ROOT), apps: APPS, fits });
  assert.deepEqual(problems, []);
});

test("a record that holds has nothing to fix", (t) => {
  assert.deepEqual(checked(repo(t), [{ id: "nova", name: "Nova", numbat: ["nova"], has: ["native"] }]), { problems: [], notes: [] });
});

test("a missing path, snapshot or record is named", (t) => {
  const root = repo(t, { surfaces: [{ ...RECORD.surfaces[0], used: ["adapters/nova/src/gone.rs", "../elsewhere"], snapshot: "contract/gone.json" }] }, { "adapters/orion/Cargo.toml": "", "adapters/all/Cargo.toml": "" });
  const { problems, notes } = checked(root, [
    { id: "o", name: "Orion", products: ["acme/orion"], has: ["native"] },
    { id: "seen", name: "Only seen", numbat: ["seen"] },
  ]);
  assert.deepEqual(problems, [
    'integrations/nova: surface "events": used path adapters/nova/src/gone.rs doesn\'t exist',
    'integrations/nova: surface "events": used path ../elsewhere doesn\'t exist',
    'integrations/nova: surface "events": its snapshot contract/gone.json doesn\'t exist',
    'adapters/orion: no integration\'s "owner" names it',
    "src/shared/apps.js: o has no record: integrations/orion/integration.json is missing",
  ]);
  assert.deepEqual(notes, ["integrations/nova: no surface names contract/events.json"]);
});

test("a record that doesn't fit the schema says where", (t) => {
  const { problems } = checked(repo(t, { kind: "gadget", upstream: [{ name: "x", registry: "npm", verified: "1.0.0" }] }));
  assert.ok(problems.some((p) => p.includes("/kind")), problems.join("\n"));
  assert.ok(problems.some((p) => p.includes("/upstream/0") && p.includes("checked")), problems.join("\n"));
  const unread = checked(repo(t, {}, { "integrations/nova/integration.json": "{", "integrations/vega/notes.txt": "" })).problems;
  assert.match(unread[0], /^integrations\/nova: integration.json can't be read/);
  assert.equal(unread[1], "integrations/vega: integration.json is missing");
});

test("a version nobody verified needs the reason, and one that was needs its day", (t) => {
  const { problems } = checked(repo(t, { upstream: [{ name: "Nova", registry: "manual", verified: null, checked: null }, { name: "b", registry: "npm", verified: "1.0.0", checked: null }] }));
  assert.equal(problems.length, 3);
  assert.match(problems[0], /needs the page/);
  assert.match(problems[1], /"unverified" must say/);
  assert.match(problems[2], /no day it was checked/);
});

test("a pinned dependency's record says the version the lockfile has", (t) => {
  const files = {
    "Cargo.toml": '[workspace.dependencies]\nacp = "=5.2.0"\nrmcp = { version = "3.9", default-features = false }\ncells = { git = "https://github.com/acme/cells", rev = "0ff5a515eac4b99fe1e5ffb50d2c91e81dea2569" }\n\n[profile.release]\n',
    "Cargo.lock": '[[package]]\nname = "acp"\nversion = "5.2.0"\n\n[[package]]\nname = "rmcp"\nversion = "2.0.0"\n\n[[package]]\nname = "rmcp"\nversion = "3.9.4"\n\n[[package]]\nname = "cells"\nversion = "0.3.0"\n',
    "package.json": { devDependencies: { three: "^0.180.0" } },
    "package-lock.json": { packages: { "node_modules/three": { version: "0.180.2" } } },
    "rust-toolchain.toml": '[toolchain]\nchannel = "1.99.1"\n',
  };
  const up = (name, registry, verified) => ({ name, registry, verified, checked: "2026-01-02" });
  const good = [up("acp", "crates", "5.2.0"), up("rmcp", "crates", "3.9.4"), up("three", "npm", "0.180.2"), up("rust-lang/rust", "github", "1.99.1"), up("acme/cells", "github", "0ff5a51"), up("https://github.com/acme/cells", "git", "0.3.0"), up("elsewhere", "npm", "9.9.9")];
  assert.deepEqual(checked(repo(t, { upstream: good }, files)).problems, []);
  const bad = [up("acp", "crates", "5.3.0"), up("rmcp", "crates", "2.0.0"), up("three", "npm", "0.180.0"), up("rust-lang/rust", "github", "1.98.0"), up("acme/cells", "github", "1ff5a51")];
  const { problems } = checked(repo(t, { upstream: bad }, files));
  assert.deepEqual(problems.map((p) => p.replace(/^.*verified with /, "")), [
    "5.3.0, but Cargo.lock has 5.2.0",
    "2.0.0, but Cargo.lock has 3.9.4",
    "0.180.0, but package-lock.json has 0.180.2",
    "1.98.0, but rust-toolchain.toml has 1.99.1",
    "1ff5a51, but Cargo.toml has 0ff5a515eac4b99fe1e5ffb50d2c91e81dea2569 and 0.3.0",
  ]);
});

test("this repository's pins are read from its manifests", () => {
  const pin = readPins(ROOT);
  assert.equal(pin({ name: "rmcp", registry: "crates" }).where, "Cargo.lock");
  assert.equal(pin({ name: "electron", registry: "npm" }).where, "package-lock.json");
  assert.equal(pin({ name: "rust-lang/rust", registry: "github" }).where, "rust-toolchain.toml");
  assert.equal(pin({ name: "https://github.com/willctl/adytum", registry: "git" }).where, "Cargo.toml");
  assert.equal(pin({ name: "xenonet-model", registry: "crates" }), null, "XenoNet's own crates are no upstream");
});

test("versions compare by their numbers, and a prerelease comes before its release", () => {
  assert.ok(compare("2.1.357", "2.1.99") > 0);
  assert.equal(compare("v1.2", "1.2.0"), 0);
  assert.ok(compare("1.2.0-beta.2", "1.2.0") < 0);
  assert.ok(compare("1.2.0-beta.10", "1.2.0-beta.2") > 0);
  assert.equal(compare("latest", "1.0.0"), null);
  assert.equal(newest(["1.9.0", "2.0.0-rc.1", "v1.10.1", "nightly"]), "v1.10.1");
  assert.equal(newest(["5.1.0", "5.4.0", "6.0.0"], "5.x"), "5.4.0");
  assert.deepEqual(
    [["1.0.0", "1.0.1"], ["1.0.1", "1.0.0"], ["1.0.0", "1.0.0"], [null, "1.0.0"], ["1.0.0", null], ["0ff5a51", "0ff5a515eac4b99fe1e5ffb50d2c91e81dea2569"], ["0ff5a51", "6615f00bfa89"]].map(([a, b]) => standing(a, b)),
    ["behind", "ahead", "current", "unverified", "unknown", "current", "behind"],
  );
});

test("the newest version comes from the registry's channel, and what can't be asked says so", async (t) => {
  const real = globalThis.fetch;
  t.after(() => (globalThis.fetch = real));
  const answers = {
    "https://registry.npmjs.org/@nova%2fcli": { "dist-tags": { latest: "1.3.0", next: "2.0.0-rc.1" }, versions: { "1.2.9": {}, "1.3.0": {} } },
    "https://pypi.org/pypi/nova/json": { info: { version: "0.9.0rc1" }, releases: { "0.8.0": [{ yanked: false }], "0.8.1": [{ yanked: true }], "0.9.0rc1": [{ yanked: false }] } },
    "https://crates.io/api/v1/crates/nova": { crate: { max_stable_version: "4.0.0" }, versions: [{ num: "3.1.0" }, { num: "3.2.0", yanked: true }, { num: "4.0.0" }] },
    "https://registry.npmjs.org/odd": { "dist-tags": { latest: "1.0.0; rm -rf ~" } },
  };
  globalThis.fetch = async (url) => {
    if (!answers[url]) throw Object.assign(new TypeError("fetch failed"), { cause: { code: "ENOTFOUND" } });
    return { ok: true, json: async () => answers[url] };
  };
  assert.deepEqual(await latestOf({ name: "@nova/cli", registry: "npm" }), { latest: "1.3.0" });
  assert.deepEqual(await latestOf({ name: "@nova/cli", registry: "npm", channel: "next" }), { latest: "2.0.0-rc.1" });
  assert.deepEqual(await latestOf({ name: "@nova/cli", registry: "npm", channel: "1.2.x" }), { latest: "1.2.9" });
  assert.deepEqual(await latestOf({ name: "nova", registry: "pypi" }), { latest: "0.8.0" });
  assert.deepEqual(await latestOf({ name: "nova", registry: "crates", channel: "3" }), { latest: "3.1.0" });
  assert.deepEqual(await latestOf({ name: "odd", registry: "npm" }), { error: "its newest version isn't one" }, "a registry's answer is never taken for more than a version");
  assert.deepEqual(await latestOf({ name: "gone", registry: "npm" }), { error: "couldn't reach registry.npmjs.org (ENOTFOUND)" });
  assert.deepEqual(await latestOf({ name: "ext::sh -c id", registry: "git" }), { error: "only an https:// git address is read" });
  const [row] = await survey([{ id: "nova", record: { ...RECORD, upstream: [{ ...RECORD.upstream[0], held: "1.3 drops the event we read" }] } }]);
  assert.deepEqual([row.verified, row.latest, row.state], ["1.2.0", "1.3.0", "held"]);
});

test("a contract's diff names what came and went, whatever order it's written in", () => {
  const was = JSON.stringify({ methods: ["start", "stop"], items: [{ type: "a", fields: ["x"] }, { type: "b", fields: [] }], n: 1 });
  assert.deepEqual(diff("contract/c.json", was, { n: 1, items: [{ type: "b", fields: ["y"] }, { fields: ["x"], type: "a" }], methods: ["stop", "fork"] }), ["+ items.b.fields: y", "- methods: start", "+ methods: fork"]);
  assert.deepEqual(diff("contract/c.json", was, { items: JSON.parse(was).items, methods: ["start", "stop"], n: 2, more: {} }), ["+ more", "~ n: 1 -> 2"]);
  assert.deepEqual(diff("contract/c.json", was, JSON.parse(was)), []);
  assert.deepEqual(diff("contract/flags.txt", "--a\n--b\n", "--b\n--c"), ["- --a", "+ --c"]);
  assert.deepEqual(diff("contract/flags.txt", null, "--b"), ["+ (a new snapshot)"]);
});

test("a probe is held against the snapshots, and writing records the snapshot and its version", async (t) => {
  const root = repo(t, {}, {
    "integrations/nova/probe.mjs": `export async function probe({ dir, versions, run }) {
      const r = await run(process.execPath, ["-p", "JSON.stringify([process.env.HOME, process.env.SECRET_TOKEN ?? null])"], { clean: true });
      const [home, token] = JSON.parse(r.stdout);
      return { files: { "contract/events.json": { events: ["start", "fork"] } }, notes: [versions["@nova/cli"], String(home.startsWith(dir)), String(token)] };
    }`,
  });
  process.env.SECRET_TOKEN = "made-up";
  t.after(() => delete process.env.SECRET_TOKEN);
  const [it] = readRecords(root);
  const result = await probe(it, { "@nova/cli": "1.3.0" });
  assert.deepEqual(result.notes, ["1.3.0", "true", "null"], "its version, a home of its own and no credentials");
  assert.deepEqual(result.files[0].changes, ["- events: stop", "+ events: fork"]);
  assert.deepEqual(result.files[0].surfaces[0].used, ["adapters/nova/src/events.rs"]);
  write(it, result, "2026-02-01");
  const [after] = readRecords(root);
  assert.deepEqual(after.record.upstream[0], { ...RECORD.upstream[0], verified: "1.3.0", checked: "2026-02-01" });
  assert.equal(after.record.surfaces[0].verified, "1.3.0");
  assert.deepEqual((await probe(after, { "@nova/cli": "1.3.0" })).files[0].changes, []);
});

test("a probe can't write outside its contract, and what it runs has no credentials and is stopped in time", async (t) => {
  const root = repo(t, {}, { "integrations/nova/probe.mjs": 'export const probe = async () => ({ files: { "contract/../../../x": "" } });' });
  await assert.rejects(probe(readRecords(root)[0], {}), /isn't under contract/);
  assert.deepEqual(withoutSecrets({ PATH: "/bin", GITHUB_TOKEN: "a", GITHUB_ENV: "b", MY_API_KEY: "c", ANTHROPIC_BASE_URL: "d", NODE_EXTRA_CA_CERTS: "e" }), { PATH: "/bin", NODE_EXTRA_CA_CERTS: "e" });
  const run = runner(scratch(t));
  await assert.rejects(async () => run("true", [], { clean: true, home: os.homedir() }), /a home of its own/);
  const r = await run(process.execPath, ["-e", "setInterval(() => {}, 1000)"], { timeout: 200 });
  assert.equal(r.timedOut, true);
  await assert.rejects(run("no-such-program-here"), /couldn't start: ENOENT/);
});

test("the doctor's version of an app is its record's", () => {
  const apps = [{ id: "n", products: ["acme/nova"], checked: "1.0.0" }, { id: "c", products: ["acme/comet"], checked: "2.0.0" }, { id: "vega", has: ["native"] }];
  const records = [{ id: "nova", record: RECORD }, { id: "vega", record: { ...RECORD, upstream: [{ ...RECORD.upstream[0], verified: null }] } }];
  assert.deepEqual(withVersions(apps, records).map((a) => a.checked), ["1.2.0", "2.0.0", undefined]);
});
