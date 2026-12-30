// The integrations' records (integrations/, scripts/integrations.mjs):
// every record holds, and the tool says plainly what doesn't, what moved
// and which code that touches.
import { test } from "node:test";
import assert from "node:assert/strict";
import { once } from "node:events";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { load } from "js-yaml";
import { APPS } from "../src/shared/apps.js";
import { withVersions } from "../scripts/apps.mjs";
import { current, fitter, ROOT, survey, versionsFor } from "../scripts/integrations.mjs";
import { keep, render } from "../scripts/integrations/issue.mjs";
import { checkRecords, readPins, readRecords } from "../scripts/integrations/records.mjs";
import { diff } from "../scripts/integrations/diff.mjs";
import { probe, runner, verify, withoutSecrets, write } from "../scripts/integrations/probe.mjs";
import { place, supported, TABLE_IN } from "../scripts/integrations/table.mjs";
import { compare, latestOf, newest, publishedOf, standing } from "../scripts/integrations/versions.mjs";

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

test("the guide's table of what is supported is what the records say: npm run integrations -- table", () => {
  assert.ok(current(), `${TABLE_IN}: npm run integrations -- table`);
});

test("the table has a row for each record, with what was run and what wasn't checked", () => {
  const nova = { ...RECORD, unverified: ["A | session (signed in): sign in, then look.", "Windows. Nothing was run there."] };
  const many = { ...RECORD, kind: "library", upstream: ["a", "b", "c", "d", "e"].map((name) => ({ name, registry: "npm", verified: "1.0.0" })), surfaces: [{ ...RECORD.surfaces[0], how: "recorded", verified: "0.9.0" }, { ...RECORD.surfaces[0], how: "package", verified: null }] };
  const table = supported([{ id: "nova", record: nova }, { id: "many", record: many }]);
  assert.deepEqual(table.split("\n").slice(2), [
    "| [nova](../../integrations/nova/integration.json) | harness | @nova/cli 1.2.0 | run | A \\| session; Windows |",
    "| [many](../../integrations/many/integration.json) | library | a 1.0.0, and 4 more | package read, real sample (0.9.0) | - |",
  ]);
  const doc = "before\n<!-- supported: written by npm run integrations -- table -->\nold\n<!-- /supported -->\nafter\n";
  const placed = place(doc, table);
  assert.ok(placed.startsWith("before\n") && placed.endsWith("<!-- /supported -->\nafter\n") && placed.includes(table) && !placed.includes("old"));
  assert.equal(place(placed, table), placed, "written twice, it's the same");
  assert.throws(() => place("no table here", table), /has no place for the table/);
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
    ".github/workflows/a.yml": `- uses: acme/checkout@${"a".repeat(40)} # v7.0.1\n- uses: acme/cache/restore@${"b".repeat(40)} # v6.1.0\n`,
    ".github/workflows/b.yml": `- uses: acme/checkout@${"c".repeat(40)} # v7.0.2\n`,
    "rust-toolchain.toml": '[toolchain]\nchannel = "1.99.1"\n',
  };
  const up = (name, registry, verified) => ({ name, registry, verified, checked: "2026-01-02" });
  const good = [up("acp", "crates", "5.2.0"), up("rmcp", "crates", "3.9.4"), up("three", "npm", "0.180.2"), up("rust-lang/rust", "github", "1.99.1"), up("acme/cells", "github", "0ff5a51"), up("https://github.com/acme/cells", "git", "0.3.0"), up("acme/cache", "github", "6.1.0"), up("elsewhere", "npm", "9.9.9")];
  assert.deepEqual(checked(repo(t, { upstream: good }, files)).problems, []);
  const bad = [up("acp", "crates", "5.3.0"), up("rmcp", "crates", "2.0.0"), up("three", "npm", "0.180.0"), up("rust-lang/rust", "github", "1.98.0"), up("acme/cells", "github", "1ff5a51"), up("acme/checkout", "github", "7.0.2")];
  const { problems } = checked(repo(t, { upstream: bad }, files));
  assert.deepEqual(problems.map((p) => p.replace(/^.*verified with /, "")), [
    "5.3.0, but Cargo.lock has 5.2.0",
    "2.0.0, but Cargo.lock has 3.9.4",
    "0.180.0, but package-lock.json has 0.180.2",
    "1.98.0, but rust-toolchain.toml has 1.99.1",
    "1ff5a51, but Cargo.toml has 0ff5a515eac4b99fe1e5ffb50d2c91e81dea2569 and 0.3.0",
    "7.0.2, but .github/workflows has 7.0.1 and 7.0.2",
  ]);
});

test("this repository's pins are read from its manifests", () => {
  const pin = readPins(ROOT);
  assert.equal(pin({ name: "rmcp", registry: "crates" }).where, "Cargo.lock");
  assert.equal(pin({ name: "electron", registry: "npm" }).where, "package-lock.json");
  assert.equal(pin({ name: "rust-lang/rust", registry: "github" }).where, "rust-toolchain.toml");
  assert.equal(pin({ name: "https://github.com/willctl/adytum", registry: "git" }).where, "Cargo.toml");
  assert.equal(pin({ name: "xenolib-model", registry: "crates" }), null);
  assert.match(pin({ name: "willctl/xenolib", registry: "git" }).versions[0], /^[0-9a-f]{40}$/);
});

test("versions compare by their numbers, and a prerelease comes before its release", () => {
  assert.ok(compare("2.1.357", "2.1.99") > 0);
  assert.equal(compare("v1.2", "1.2.0"), 0);
  assert.ok(compare("1.2.0-beta.2", "1.2.0") < 0);
  assert.ok(compare("1.2.0-beta.10", "1.2.0-beta.2") > 0);
  assert.equal(compare("latest", "1.0.0"), null);
  assert.equal(compare("rust-v1.2.0", "nova_cli/v1.2.0"), 0, "a tag's own prefix is passed over");
  const from = performance.now();
  assert.equal(compare(`${"a_".repeat(5000)}!`, "1.0.0"), null);
  assert.ok(performance.now() - from < 1000, "a long tag from outside is read in no time");
  assert.ok(compare("2026-07-28", "2025-11-25") > 0, "a protocol's versions may be days");
  assert.equal(newest(["2025-11-25", "2026-07-28", "2026-10-01-RC"]), "2026-07-28");
  assert.equal(newest(["1.9.0", "2.0.0-rc.1", "v1.10.1", "nightly"]), "v1.10.1");
  assert.equal(newest(["5.1.0", "5.4.0", "6.0.0"], "5.x"), "5.4.0");
  assert.deepEqual(
    [["1.0.0", "1.0.1"], ["1.0.1", "1.0.0"], ["1.0.0", "1.0.0"], [null, "1.0.0"], ["1.0.0", null], ["0ff5a51", "0ff5a515eac4b99fe1e5ffb50d2c91e81dea2569"], ["0ff5a51", "6615f00bfa89"]].map(([a, b]) => standing(a, b)),
    ["behind", "ahead", "current", "unverified", "unknown", "current", "behind"],
  );
});

const LONG_AGO = "2026-01-01T00:00:00.000Z";

// The registries, answering what's given and nothing else.
function registries(t, answers) {
  const real = globalThis.fetch;
  t.after(() => (globalThis.fetch = real));
  globalThis.fetch = async (url) => {
    if (!answers[url]) throw Object.assign(new TypeError("fetch failed"), { cause: { code: "ENOTFOUND" } });
    return { ok: true, json: async () => answers[url] };
  };
}

test("the newest version comes from the registry's channel, and what can't be asked says so", async (t) => {
  const answers = {
    "https://registry.npmjs.org/@nova%2fcli": { "dist-tags": { latest: "1.3.0", next: "2.0.0-rc.1" }, versions: { "1.2.9": {}, "1.3.0": {}, "2.0.0-rc.1": {} }, time: { "1.2.9": LONG_AGO, "1.3.0": LONG_AGO, "2.0.0-rc.1": LONG_AGO } },
    "https://pypi.org/pypi/nova/json": { info: { version: "0.9.0rc1" }, releases: { "0.8.0": [{ yanked: false, upload_time_iso_8601: LONG_AGO }], "0.8.1": [{ yanked: true }], "0.9.0rc1": [{ yanked: false }] } },
    "https://crates.io/api/v1/crates/nova": { crate: { max_stable_version: "4.0.0" }, versions: [{ num: "3.1.0", created_at: LONG_AGO }, { num: "3.2.0", yanked: true }, { num: "4.0.0" }] },
    "https://registry.npmjs.org/odd": { "dist-tags": { latest: "1.0.0; rm -rf ~" } },
  };
  registries(t, answers);
  assert.deepEqual(await latestOf({ name: "@nova/cli", registry: "npm" }), { latest: "1.3.0", published: LONG_AGO });
  assert.deepEqual(await latestOf({ name: "@nova/cli", registry: "npm", channel: "next" }), { latest: "2.0.0-rc.1", published: LONG_AGO });
  assert.deepEqual(await latestOf({ name: "@nova/cli", registry: "npm", channel: "1.2.x" }), { latest: "1.2.9", published: LONG_AGO });
  assert.deepEqual(await latestOf({ name: "nova", registry: "pypi" }), { latest: "0.8.0", published: LONG_AGO });
  assert.deepEqual(await latestOf({ name: "nova", registry: "crates", channel: "3" }), { latest: "3.1.0", published: LONG_AGO });
  assert.deepEqual(await latestOf({ name: "odd", registry: "npm" }), { error: "its newest version isn't one" }, "a registry's answer is never taken for more than a version");
  assert.deepEqual(await latestOf({ name: "gone", registry: "npm" }), { error: "couldn't reach registry.npmjs.org (ENOTFOUND)" });
  assert.deepEqual(await latestOf({ name: "ext::sh -c id", registry: "git" }), { error: "only an https:// git address is read" });
  const [row] = await survey([{ id: "nova", record: { ...RECORD, upstream: [{ ...RECORD.upstream[0], held: "1.3 drops the event we read" }] } }]);
  assert.deepEqual([row.verified, row.latest, row.state], ["1.2.0", "1.3.0", "held"]);
});

// Someone who takes over a package publishes a version that is mostly found
// and pulled within days: none is taken before it has been out that long.
test("a version that came out hours ago isn't taken unless a person says so", async (t) => {
  const now = Date.parse("2026-02-10T12:00:00Z");
  const [hours, days] = ["2026-02-10T07:00:00.000Z", "2026-02-05T00:00:00.000Z"];
  registries(t, {
    "https://registry.npmjs.org/@nova%2fcli": { "dist-tags": { latest: "1.4.0" }, versions: { "1.2.0": {}, "1.3.0": {}, "1.3.1": { deprecated: "broken" }, "1.4.0": {}, "1.5.0": {} }, time: { "1.2.0": LONG_AGO, "1.3.0": days, "1.3.1": days, "1.4.0": hours, "1.5.0": days } },
    "https://pypi.org/pypi/nova/json": { info: { version: "2.0.0" }, releases: { "1.9.0": [{ yanked: false, upload_time_iso_8601: days }], "1.9.1": [{ yanked: true, upload_time_iso_8601: days }], "2.0.0": [{ yanked: false, upload_time_iso_8601: days }, { yanked: false, upload_time_iso_8601: hours }] } },
    "https://crates.io/api/v1/crates/nova": { crate: { max_stable_version: "4.0.0" }, versions: [{ num: "3.9.0", created_at: days }, { num: "3.9.1", yanked: true, created_at: days }, { num: "4.0.0", created_at: hours }] },
    "https://crates.io/api/v1/crates/only": { crate: { max_stable_version: "1.0.0" }, versions: [{ num: "1.0.0", created_at: hours }] },
    "https://crates.io/api/v1/crates/undated": { crate: { max_stable_version: "1.3.0" }, versions: [{ num: "1.3.0" }] },
    "https://api.github.com/repos/acme/nova/releases/latest": { tag_name: "v7.1.0", published_at: hours },
    "https://api.github.com/repos/acme/nova/releases?per_page=50": [{ tag_name: "v7.1.0", published_at: hours }, { tag_name: "v7.0.9", published_at: days, prerelease: true }, { tag_name: "v7.0.1", published_at: days }],
  });
  const npm = { name: "@nova/cli", registry: "npm" };
  const young = (version) => ({ version, published: hours });
  assert.deepEqual(await latestOf(npm, { now }), { latest: "1.3.0", published: days, young: young("1.4.0") }, "the newest old enough, not one withdrawn, nor one past the channel's own");
  assert.deepEqual(await latestOf(npm, { now, minAge: 0 }), { latest: "1.4.0", published: hours });
  assert.deepEqual(await latestOf(npm, { now, minAge: 30 }), { latest: "1.2.0", published: LONG_AGO, young: young("1.4.0") });
  assert.deepEqual(await latestOf({ name: "nova", registry: "pypi" }, { now }), { latest: "1.9.0", published: days, young: young("2.0.0") }, "a version is as new as the last file put in it");
  assert.deepEqual(await latestOf({ name: "nova", registry: "crates" }, { now }), { latest: "3.9.0", published: days, young: young("4.0.0") });
  assert.deepEqual(await latestOf({ name: "only", registry: "crates" }, { now }), { latest: null, young: young("1.0.0") });
  assert.deepEqual(await latestOf({ name: "undated", registry: "crates" }, { now }), { latest: "1.3.0", undated: true });
  assert.deepEqual(await latestOf({ name: "acme/nova", registry: "github" }, { now }), { latest: "7.0.1", published: days, young: young("7.1.0") });
  assert.equal(await publishedOf(npm, "1.4.0"), hours);
  assert.equal(await publishedOf(npm, "9.9.9"), null);

  const record = (name, registry, verified, more) => ({ id: "nova", record: { ...RECORD, upstream: [{ name, registry, verified, ...more }] } });
  const stand = async (verified, options, more) => {
    const [row] = await survey([record("@nova/cli", "npm", verified, more)], { now, ...options });
    return [row.state, row.latest];
  };
  assert.deepEqual(await stand("1.2.0"), ["behind", "1.3.0"]);
  assert.deepEqual(await stand("1.3.0"), ["young", "1.4.0"], "not behind until it's old enough");
  assert.deepEqual(await stand("1.4.0"), ["current", "1.4.0"], "one already taken is current, not ahead");
  assert.deepEqual(await stand("1.3.0", { minAge: 0 }), ["behind", "1.4.0"]);
  assert.deepEqual(await stand("1.3.0", {}, { held: "breaks" }), ["held", "1.4.0"]);

  const careful = { now, careful: true };
  const at = (r, version, options = careful) => versionsFor(r, version, options);
  const nova = record("@nova/cli", "npm", "1.2.0");
  assert.deepEqual((await at(nova, "latest")).versions, { "@nova/cli": "1.3.0" });
  assert.deepEqual(await at(record("@nova/cli", "npm", "1.3.0"), "latest"), { versions: { "@nova/cli": "1.3.0" }, waiting: ["@nova/cli 1.4.0 came out 2026-02-10, under 3 days ago"], notes: [] });
  assert.deepEqual((await at(record("@nova/cli", "npm", "1.4.0"), "latest")).versions, { "@nova/cli": "1.4.0" }, "never back to an older one");
  assert.deepEqual((await at(nova, "latest", { ...careful, minAge: 0 })).versions, { "@nova/cli": "1.4.0" });
  await assert.rejects(at(nova, "1.4.0"), /1\.4\.0 came out 2026-02-10, under 3 days ago.*--min-age 0/, "nor when it's named");
  assert.deepEqual((await at(nova, "1.4.0", { ...careful, minAge: 0 })).versions, { "@nova/cli": "1.4.0" });
  await assert.rejects(at(record("only", "crates", null), "latest"), /only 1\.0\.0 came out 2026-02-10.*--min-age 0/);
  const undated = record("undated", "crates", "1.2.0");
  await assert.rejects(at(undated, "latest"), /the day undated 1\.3\.0 came out isn't known/);
  assert.deepEqual(await at(undated, "1.3.0"), { versions: { undated: "1.3.0" }, waiting: [], notes: ["the day undated 1.3.0 came out isn't known, so its age wasn't checked"] });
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
      const r = await run(process.execPath, ["-p", "JSON.stringify([process.env.HOME, process.env.SECRET_TOKEN ?? null, process.env.ANTHROPIC_API_KEY])"], { clean: true });
      const [home, token, key] = JSON.parse(r.stdout);
      return { files: { "contract/events.json": { events: ["start", "fork"] } }, notes: [versions["@nova/cli"], String(home.startsWith(dir)), String(token), key] };
    }`,
  });
  process.env.SECRET_TOKEN = "made-up";
  t.after(() => delete process.env.SECRET_TOKEN);
  const [it] = readRecords(root);
  let result;
  try {
    result = await probe(it, { "@nova/cli": "1.3.0" });
  } catch (e) {
    assert.match(e.message, /^a clean run needs a network of its own/);
    return t.skip("this machine gives no network of its own");
  }
  assert.deepEqual(result.notes, ["1.3.0", "true", "null", "sk-ant-made-up"], "its version, a home of its own, and a made-up key for its credentials");
  assert.deepEqual(result.files[0].changes, ["- events: stop", "+ events: fork"]);
  assert.deepEqual(result.files[0].surfaces[0].used, ["adapters/nova/src/events.rs"]);
  write(it, result, "2026-02-01");
  const [after] = readRecords(root);
  assert.deepEqual(after.record.upstream[0], { ...RECORD.upstream[0], verified: "1.3.0", checked: "2026-02-01" });
  assert.equal(after.record.surfaces[0].verified, "1.3.0");
  assert.deepEqual((await probe(after, { "@nova/cli": "1.3.0" })).files[0].changes, []);
});

test("a surface moves with the upstream it was checked at, not with the next one too", (t) => {
  const up = (name, verified) => ({ name, registry: "npm", verified, checked: "2026-01-02" });
  const at = (name, verified) => ({ ...RECORD.surfaces[0], name, verified });
  const [it] = readRecords(repo(t, { upstream: [up("a", "1.0.0"), up("b", "2.0.0")], surfaces: [at("of a", "1.0.0"), at("of b", "2.0.0")] }));
  verify(it, { a: "2.0.0", b: "3.0.0" }, ["of a", "of b"], "2026-02-01");
  const { surfaces } = JSON.parse(fs.readFileSync(path.join(it.dir, "integration.json"), "utf8"));
  assert.deepEqual(surfaces.map((s) => s.verified), ["2.0.0", "3.0.0"]);
});

test("a probe that fails says so in the same words every time", async (t) => {
  const root = repo(t, {}, { "integrations/nova/probe.mjs": 'export const probe = async ({ dir }) => { throw new Error(`no ${dir}/bin/nova`); };' });
  await assert.rejects(probe(readRecords(root)[0], {}), { message: "no <dir>/bin/nova" });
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

// Claude Code finds this machine's sign-in outside HOME and the
// environment, so what keeps a probe off a real account is the network.
test("a clean run reaches the probe's own servers and nothing outside this computer, or doesn't run", async (t) => {
  const run = runner(scratch(t));
  const server = http.createServer((_, res) => res.end("made up")).listen(0, "127.0.0.1");
  t.after(() => server.close());
  await once(server, "listening");
  const ask = `const get = (url) => fetch(url, { signal: AbortSignal.timeout(3000) }).then((r) => r.text(), (e) => e.cause?.code ?? e.name);
    (async () => console.log(JSON.stringify([await get("http://127.0.0.1:${server.address().port}/"), await get("http://192.0.2.1/")])))()`;
  let r;
  try {
    r = await run(process.execPath, ["-e", ask], { clean: true });
  } catch (e) {
    assert.match(e.message, /^a clean run needs a network of its own/);
    return t.skip("this machine gives no network of its own");
  }
  const [here, away] = JSON.parse(r.stdout);
  assert.equal(here, "made up");
  assert.ok(["ENETUNREACH", "EPERM", "EACCES"].includes(away), `refused by the network, not timed out: ${away}`);
});

test("a version written in the app registry too is told apart from its record's", (t) => {
  const app = (version) => checked(repo(t), [{ id: "nova", has: ["native"], checked: version }]);
  assert.deepEqual(app("1.2.0"), { problems: [], notes: ["src/shared/apps.js: nova says checked 1.2.0, as its record does: that line can go"] });
  assert.match(app("1.1.0").problems[0], /nova says checked 1\.1\.0; its record says 1\.2\.0/);
});

test("the doctor's version of an app is its record's", () => {
  const apps = [{ id: "n", products: ["acme/nova"], checked: "1.0.0" }, { id: "c", products: ["acme/comet"], checked: "2.0.0" }, { id: "vega", has: ["native"] }];
  const records = [{ id: "nova", record: RECORD }, { id: "vega", record: { ...RECORD, upstream: [{ ...RECORD.upstream[0], verified: null }] } }];
  assert.deepEqual(withVersions(apps, records).map((a) => a.checked), ["1.2.0", "2.0.0", undefined]);
});

const REPORT = {
  upstreams: [
    { id: "nova", name: "@nova/cli", registry: "npm", verified: "1.2.0", checked: "2026-01-02", latest: "1.3.0", state: "behind" },
    { id: "orion", name: "orion", registry: "npm", verified: "1.0.0", checked: "2026-01-02", latest: "1.0.0", state: "current" },
    { id: "vega", name: "Vega", registry: "manual", verified: null, checked: null, latest: null, state: "unverified", page: "https://example.com/vega" },
  ],
  probes: [{ id: "nova", versions: {}, files: [{ file: "contract/events.json", changes: ["+ events: @someone ``` <b>", "- events: stop"], surfaces: [{ name: "events", used: ["adapters/nova/src/events.rs"] }] }] }],
};

test("the weekly issue says what moved and the code it touches, and what was downloaded can only be text in it", () => {
  const { moved, body } = render(REPORT, "2026-02-01");
  assert.equal(moved, true);
  assert.match(body, /\| `nova` \| `@nova\/cli` \| `1\.2\.0` \| `1\.3\.0` \|/);
  assert.match(body, /code that uses it: adapters\/nova\/src\/events\.rs/);
  assert.match(body, /vega \(Vega\), last never: https:\/\/example\.com\/vega/);
  const fenced = /\n(`{4,})text\n([\s\S]*?)\n\1\n/.exec(body);
  assert.ok(fenced[2].includes("@someone ``` <b>"), "a fence longer than any it holds");
  assert.equal(render({ upstreams: [REPORT.upstreams[1]], probes: [] }, "2026-02-01").moved, false);
  const young = render({ upstreams: [{ ...REPORT.upstreams[0], state: "young", published: "2026-01-31T09:00:00.000Z" }], probes: [] }, "2026-02-01");
  assert.equal(young.moved, false, "a version too new to take is no one's work yet");
  assert.match(young.body, /nova \(@nova\/cli\) at 1\.2\.0: 1\.3\.0 came out 2026-01-31/);
  const many = { upstreams: [], probes: Array.from({ length: 400 }, (_, i) => ({ id: `p${i}`, files: [{ file: "contract/a.txt", changes: Array(40).fill("+ x".padEnd(200, "y")), surfaces: [] }] })) };
  const long = render(many, "2026-02-01").body;
  assert.ok(long.length < 65_536, "GitHub's limit for an issue");
  assert.equal(long.match(/^```/gm).length % 2, 0, "every block is closed");
});

test("the workflow keeps one issue, and leaves alone one that a person closed or that isn't its own", async () => {
  const bot = { login: "github-actions[bot]" };
  const github = (issues) => {
    const calls = [];
    return { calls, api: async (method, at, body) => (method === "GET" ? issues : (calls.push([method, at, body.state]), { number: 7 })) };
  };
  const day = "2026-02-01";
  const { body } = render(REPORT, day);
  const none = { upstreams: [], probes: [] };
  const cases = [
    [[], REPORT, [["POST", "/issues", undefined]]],
    [[], none, []],
    [[{ number: 3, state: "open", body, user: { login: "someone" } }, { number: 4, state: "open", body: "mine", user: bot }], REPORT, [["POST", "/issues", undefined]]],
    [[{ number: 3, state: "open", body, user: bot }], REPORT, [["PATCH", "/issues/3", "open"]]],
    [[{ number: 3, state: "closed", body, user: bot }], REPORT, [["PATCH", "/issues/3", "closed"]]],
    [[{ number: 3, state: "closed", body: render(none, day).body, user: bot }], REPORT, [["PATCH", "/issues/3", "open"]]],
    [[{ number: 3, state: "open", body, user: bot }], none, [["PATCH", "/issues/3", "closed"]]],
  ];
  for (const [issues, report, want] of cases) {
    const { api, calls } = github(issues);
    await keep(report, api, "2026-02-08");
    assert.deepEqual(calls, want);
  }
});

test("the weekly workflow can write one issue and nothing else", () => {
  const file = fs.readFileSync(path.join(ROOT, ".github/workflows/integrations.yml"), "utf8");
  const flow = load(file);
  assert.deepEqual(flow.permissions, { contents: "read" });
  assert.equal(flow.jobs.look.permissions, undefined, "the job that runs what it downloads can only read");
  assert.deepEqual(flow.jobs.issue.permissions, { contents: "read", issues: "write" });
  assert.ok(!file.includes("secrets."), "no secret");
  for (const step of Object.values(flow.jobs).flatMap((j) => j.steps)) {
    if (step.uses) assert.match(step.uses, /@[0-9a-f]{40}$/, "pinned by commit");
    if (step.uses?.startsWith("actions/checkout@")) assert.equal(step.with["persist-credentials"], false);
    if (step.run) assert.ok(!step.run.includes("${{"), "nothing is written into a shell line");
  }
});
