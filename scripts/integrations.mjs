// The integrations: what XenoNet was verified with, what has moved since,
// and which code that touches (docs/guide/integration-upkeep.md). Each has a
// record, integrations/<id>/integration.json, snapshots of the part of it
// XenoNet depends on in contract/, and, where it can be read without signing
// in, a probe.mjs that reads that part from the real thing.
//
//   npm run integrations -- list                 each one, its version and the newest
//   npm run integrations -- outdated [--strict]  only what has a newer version
//   npm run integrations -- probe <id>|--all [--version latest] [--write]
//                                                runs the probes against the snapshots
//   npm run integrations -- check [id]           offline: the records, their paths and the pins agree
//   npm run integrations -- bump <id> [version]  probes the newest version and records it
//   npm run integrations -- table                writes the guide's table of what is supported
//
// list, outdated and probe take --json. The newest version is the newest that
// has been out three days, or --min-age. The weekly workflow
// (.github/workflows/integrations.yml) uses `report` and `issue`.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { checkRecords, readPins, readRecords } from "./integrations/records.mjs";
import { hasProbe, probe, verify, write } from "./integrations/probe.mjs";
import { place, supported, TABLE_IN } from "./integrations/table.mjs";
import { compare, latestOf, MIN_AGE_DAYS, publishedOf, sameRevision, standing } from "./integrations/versions.mjs";

export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

const HELP = `npm run integrations -- <command>

  list [--offline]              each integration, the version it was verified with and the newest
  outdated [--strict]           what has a newer version; --strict exits 1 when something does,
                                or when a registry couldn't be asked
  probe <id>|--all [--version latest|<version>] [--write]
                                holds the real thing against the snapshots, at the version
                                verified unless told another; --write records what it read
  check [id]                    offline: records, paths, snapshots and pins agree
  bump <id> [version] [--by-hand]
                                probes the newest version (or the one named) and records it;
                                --by-hand records the version of one with no probe, which you checked
  table                         writes the table in docs/guide/integration-upkeep.md

list, outdated and probe take --json. list, outdated, probe and bump take
--min-age <days>: a version counts as the newest once it has been out that
long, ${MIN_AGE_DAYS} days unless told another. 0 takes one that came out today.
`;

class Usage extends Error {}

const out = (line = "") => process.stdout.write(`${line}\n`);

function table(rows) {
  const widths = rows[0].map((_, i) => Math.max(...rows.map((r) => String(r[i]).length)));
  for (const r of rows) out(r.map((c, i) => String(c).padEnd(widths[i])).join("  ").trimEnd());
}

// The records that can be read, for the commands that work on them; the
// others are named, and `check` says what's wrong with them.
function readable() {
  const all = readRecords(ROOT);
  for (const r of all) if (r.error || !Array.isArray(r.record?.upstream) || !Array.isArray(r.record?.surfaces)) process.stderr.write(`integrations/${r.id}: left out, ${r.error ?? "it doesn't fit the schema"} (npm run integrations -- check)\n`);
  return all.filter((r) => Array.isArray(r.record?.upstream) && Array.isArray(r.record?.surfaces));
}

function one(id) {
  if (!id) throw new Usage("which integration? Name one of integrations/, or --all");
  const found = readable().find((r) => r.id === id);
  if (!found) throw new Usage(`there's no integrations/${id}`);
  return found;
}

// Each upstream of the records, with the newest version and how the
// verified one stands to it. A newer one that hasn't been out `minAge` days
// is "young", not behind.
export async function survey(records, { offline = false, minAge = MIN_AGE_DAYS, now } = {}) {
  const asked = new Map();
  const ask = (u) => {
    const key = JSON.stringify([u.registry, u.name, u.repo ?? null, u.channel ?? null, u.verified]);
    if (!asked.has(key)) asked.set(key, offline ? Promise.resolve({ error: "not asked" }) : latestOf(u, { minAge, now }));
    return asked.get(key);
  };
  return Promise.all(
    records.flatMap(({ id, record }) =>
      record.upstream.map(async (u) => {
        const { latest: settled = null, error = null, young = null, undated = false, published = null } = await ask(u);
        // Until a version old enough passes the verified one, what's newer is
        // only on its way.
        const wait = young && standing(u.verified, settled) !== "behind";
        const latest = wait ? young.version : settled;
        const at = standing(u.verified, latest);
        const by = u.registry === "manual" ? (u.verified ? "manual" : "unverified") : wait && at === "behind" ? "young" : at;
        const state = ["behind", "young"].includes(by) && u.held ? "held" : by;
        return { id, kind: record.kind, name: u.name, registry: u.registry, channel: u.channel ?? "latest", verified: u.verified, checked: u.checked, latest, state, ...(latest && { published: wait ? young.published : published }), ...(undated && { undated }), ...(error && !offline && { error }), ...(u.held && { held: u.held }), ...(u.page && { page: u.page }) };
      }),
    ),
  );
}

const day = (at) => at.slice(0, 10);
const noteOf = (r) => r.error ?? (r.state === "young" ? `came out ${day(r.published)}: too new to take` : r.state === "behind" && r.undated ? "the day it came out isn't known" : r.state === "held" ? r.held : r.registry === "manual" ? `look at ${r.page ?? "its page"}` : "");

function show(rows) {
  table([["id", "kind", "upstream", "verified", "latest", "state", ""], ...rows.map((r) => [r.id, r.kind, r.name, r.verified ?? "-", r.latest ?? "-", r.state, noteOf(r)])]);
}

// --min-age as a number of days.
function ageOf(given) {
  if (given === undefined) return MIN_AGE_DAYS;
  if (!/^\d+(\.\d+)?$/.test(given)) throw new Usage("--min-age is a number of days, 0 or more");
  return Number(given);
}

async function list({ offline, json, "min-age": age }) {
  const rows = await survey(readable(), { offline, minAge: ageOf(age) });
  if (json) out(JSON.stringify(rows, null, 2));
  else if (!rows.length) out("There are no records under integrations/ yet.");
  else show(rows);
  return 0;
}

async function outdated({ strict, json, "min-age": age }) {
  const rows = await survey(readable(), { minAge: ageOf(age) });
  const behind = rows.filter((r) => r.state === "behind");
  const lost = rows.filter((r) => r.error);
  if (json) out(JSON.stringify(rows.filter((r) => r.state !== "current"), null, 2));
  else {
    if (behind.length) show(behind);
    else out(lost.length ? `Nothing is known to be behind, of the ${rows.length - lost.length} that could be asked.` : rows.some((r) => ["held", "young"].includes(r.state)) ? "Nothing newer is there to take." : "Every version XenoNet follows is the newest.");
    if (lost.length) {
      out();
      if (lost.length === rows.filter((r) => r.registry !== "manual").length) out("No registry could be asked: is this machine offline?");
      for (const r of lost) out(`not known: ${r.id} (${r.name}): ${r.error}`);
    }
    for (const r of rows.filter((x) => x.state === "young")) out(`too new to take, ${r.latest} came out ${day(r.published)}: ${r.id} (${r.name}), verified with ${r.verified}`);
    const held = rows.filter((r) => r.state === "held");
    for (const r of held) out(`held at ${r.verified}, with ${r.latest} out: ${r.id} (${r.name}): ${r.held}`);
  }
  return strict && (behind.length || lost.length) ? 1 : 0;
}

// The versions to probe one at: those verified, the newest, or one named
// for its main upstream. `waiting` has what's newer and too new to take.
// With `careful` (bump, which records what it takes) a version whose day
// isn't known isn't taken either, unless it's the one named.
export async function versionsFor({ id, record }, version, { minAge = MIN_AGE_DAYS, careful = false, now = Date.now() } = {}) {
  const versions = {};
  const waiting = [];
  const notes = [];
  const past = "--min-age 0 takes it anyway";
  for (const [i, u] of record.upstream.entries()) {
    const same = (v) => v === u.verified || sameRevision(v, u.verified) || compare(v, u.verified) === 0;
    if (version && version !== "latest") {
      versions[u.name] = i === 0 ? version : u.verified;
      if (i === 0 && careful && minAge && !same(version)) {
        const at = await publishedOf(u, version);
        if (!at) notes.push(`the day ${u.name} ${version} came out isn't known, so its age wasn't checked`);
        else if (now - Date.parse(at) < minAge * 86_400_000) throw new Error(`${u.name} ${version} came out ${day(at)}, under ${minAge} days ago, and a bad release is mostly found in its first days: ${past}`);
      }
    } else if (version === "latest" && u.registry !== "manual" && !u.held) {
      const { latest, error, young, undated } = await latestOf(u, { minAge, now });
      if (error) throw new Error(`the newest ${u.name} isn't known: ${error}`);
      if (careful && undated && minAge && !same(latest)) throw new Error(`the day ${u.name} ${latest} came out isn't known, so it isn't taken by itself: look at it, then ${i === 0 ? "name the version, or " : ""}${past}`);
      const older = !latest || (young && u.verified && standing(u.verified, latest) !== "behind");
      versions[u.name] = older ? u.verified : latest;
      if (young && !same(young.version) && standing(u.verified, young.version) !== "ahead") waiting.push(`${u.name} ${young.version} came out ${day(young.published)}, under ${minAge} days ago`);
    } else versions[u.name] = u.verified;
    if (!versions[u.name]) delete versions[u.name];
  }
  if (!Object.keys(versions).length) throw new Error(waiting.length ? `${waiting.join("; ")}: ${past}` : `${id} has no verified version to probe: say one with --version`);
  return { versions, waiting, notes };
}

function tell(result) {
  const at = Object.entries(result.versions).map(([n, v]) => `${n} ${v}`).join(", ");
  const moved = result.files.filter((f) => f.changes.length);
  out(`${result.id} at ${at}: ${moved.length ? `${moved.length} of ${result.files.length} snapshots differ` : "every snapshot holds"}`);
  for (const f of moved) {
    out(`  ${f.file}${f.surfaces.length ? ` (${f.surfaces.map((s) => s.name).join(", ")})` : ""}`);
    for (const c of f.changes.slice(0, 200)) out(`    ${c}`);
    if (f.changes.length > 200) out(`    and ${f.changes.length - 200} more`);
    const used = [...new Set(f.surfaces.flatMap((s) => s.used))];
    out(used.length ? `    code that uses it: ${used.join(", ")}` : "    no surface names this snapshot, so what uses it isn't known");
  }
  if (result.unread.length) out(`  not made by the probe, so not compared: ${result.unread.join(", ")}`);
  for (const n of result.notes) out(`  note: ${n}`);
}

async function probes({ positionals: [id], values: { all, version, write: record, json, "min-age": age } }) {
  if (all && id) throw new Usage("name one integration or say --all, not both");
  const minAge = ageOf(age);
  const chosen = all ? readable() : [one(id)];
  const results = [];
  let bad = 0;
  for (const it of chosen) {
    if (!hasProbe(it.dir)) {
      if (!all) throw new Error(`integrations/${it.id} has no probe.mjs: ${it.record.unverified.join("; ") || "it can't be read here"}`);
      if (!json) out(`${it.id}: no probe`);
      continue;
    }
    try {
      const result = await probe(it, (await versionsFor(it, version, { minAge })).versions);
      const moved = result.files.some((f) => f.changes.length);
      if (record) write(it, result);
      else if (moved) bad++;
      results.push(result);
      if (!json) {
        tell(result);
        if (record) out(`  recorded in integrations/${it.id}${moved ? ": run the tests of the code above" : ""}`);
      }
    } catch (e) {
      bad++;
      results.push({ id: it.id, error: e.message });
      if (!json) out(`${it.id}: the probe failed: ${e.message}`);
    }
  }
  if (json) out(JSON.stringify(results, null, 2));
  if (record) writeCopies();
  return bad ? 1 : 0;
}

// What is written from the records: the app registry's copy for the Rust,
// which has each harness's version for the doctor, and the guide's table.
function writeCopies() {
  spawnSync(process.execPath, [path.join(ROOT, "scripts/apps.mjs")], { stdio: ["ignore", "ignore", "inherit"] });
  writeTable();
}

const guide = () => path.join(ROOT, TABLE_IN);
function writeTable() {
  const was = fs.readFileSync(guide(), "utf8");
  const now = place(was, supported(readable()));
  if (now !== was) fs.writeFileSync(guide(), now);
  return now !== was;
}

function tableCommand() {
  out(writeTable() ? `wrote the table in ${TABLE_IN}` : `the table in ${TABLE_IN} is current`);
  return 0;
}

// The commands that test an integration's own code.
function testsOf({ record }) {
  const crates = new Set();
  for (const p of [...record.owner, ...record.surfaces.flatMap((s) => s.used)]) {
    const dir = /^((?:adapters|crates)\/[^/]+)/.exec(p)?.[1];
    const toml = dir && path.join(ROOT, dir, "Cargo.toml");
    const name = toml && fs.existsSync(toml) && /^name\s*=\s*"([^"]+)"/m.exec(fs.readFileSync(toml, "utf8"))?.[1];
    if (name) crates.add(name);
  }
  return [...(crates.size ? [`npm run cargo -- test ${[...crates].map((c) => `-p ${c}`).join(" ")}`] : []), "npm test"];
}

async function bump({ positionals: [id, version], values }) {
  const it = one(id);
  const minAge = ageOf(values["min-age"]);
  // One checked by hand was already looked at by whoever says so.
  const { versions, waiting, notes } = await versionsFor(it, version ?? "latest", { minAge, careful: !values["by-hand"] });
  for (const n of notes) out(`note: ${n}`);
  const moves = it.record.upstream.some((u) => versions[u.name] !== u.verified);
  if (waiting.length && !moves) throw new Error(`nothing to take yet: ${waiting.join("; ")}. A bad release is mostly found in its first days: wait, or take it with --min-age 0`);
  for (const w of waiting) out(`left for later: ${w}`);
  if (hasProbe(it.dir) && !values["by-hand"]) {
    const result = await probe(it, versions);
    tell(result);
    write(it, result);
  } else if (values["by-hand"]) {
    verify(it, versions, it.record.surfaces.map((s) => s.name));
    out(`${id} is recorded as checked by hand at ${Object.entries(versions).map(([n, v]) => `${n} ${v}`).join(", ")}`);
  } else throw new Error(`integrations/${id} has no probe, so nothing here can check it. Check it yourself, as its record's "unverified" says, then: npm run integrations -- bump ${id} ${versions[it.record.upstream[0].name]} --by-hand`);
  writeCopies();
  const pin = readPins(ROOT);
  const pinned = it.record.upstream.filter((u) => versions[u.name] && pin(u) && !pin(u).versions.includes(versions[u.name]));
  out();
  out("Next:");
  for (const u of pinned) out(`  move ${u.name} to ${versions[u.name]}: ${pin(u).where} has ${pin(u).versions.join(" and ")}`);
  for (const t of testsOf(it)) out(`  ${t}`);
  out("  fix what fails, then commit the record, its snapshots and the fix together");
  return 0;
}

// Holds a record to schemas/integration/v1.json, with the validator the
// tests use.
export async function fitter() {
  const { check } = await import("../test/harness/schema.js");
  return (record) => {
    const loose = check("integration/v1", record);
    if (!loose.ok) return { errors: loose.errors, undeclared: [] };
    return { errors: [], undeclared: check("integration/v1", record, { strict: true }).errors };
  };
}

// Whether the guide's table is what the records say.
export const current = () => {
  const text = fs.readFileSync(guide(), "utf8");
  return place(text, supported(readRecords(ROOT))) === text;
};

async function check({ positionals: [id] }) {
  const { APPS } = await import("../src/shared/apps.js");
  const records = readRecords(ROOT);
  if (id && !records.some((r) => r.id === id)) throw new Usage(`there's no integrations/${id}`);
  const found = checkRecords({ root: ROOT, records, apps: APPS, fits: await fitter() });
  if (!found.problems.length && !current()) found.problems.push(`${TABLE_IN}: its table isn't what the records say: npm run integrations -- table`);
  const [problems, notes] = [found.problems, found.notes].map((l) => (id ? l.filter((p) => p.startsWith(`integrations/${id}: `)) : l));
  for (const n of notes) out(`note: ${n}`);
  for (const p of problems) out(p);
  if (id) out(problems.length ? "" : `integrations/${id} holds.`);
  else out(problems.length ? `${problems.length} ${problems.length === 1 ? "thing" : "things"} to fix, in ${records.length} records.` : `The ${records.length} records, their paths, snapshots and pins agree.`);
  return problems.length ? 1 : 0;
}

// What the weekly workflow looks at: every version, and every probe at the
// newest one. A file for its next job, which may write the issue and runs
// nothing that was downloaded.
async function report({ positionals: [file] }) {
  if (!file) throw new Usage("report needs the file to write");
  const records = readable();
  const upstreams = await survey(records);
  const results = [];
  for (const it of records.filter((r) => hasProbe(r.dir))) {
    process.stderr.write(`probing ${it.id}\n`);
    try {
      const { files, notes, versions } = await probe(it, (await versionsFor(it, "latest")).versions);
      results.push({ id: it.id, versions, notes, files: files.map(({ file: name, changes, surfaces }) => ({ file: name, changes, surfaces: surfaces.map((s) => ({ name: s.name, used: s.used })) })) });
    } catch (e) {
      results.push({ id: it.id, error: e.message });
    }
  }
  fs.writeFileSync(file, `${JSON.stringify({ upstreams, probes: results }, null, 2)}\n`);
  return 0;
}

// Writes the issue from that file, or prints it with --dry-run.
async function issue({ positionals: [file], values }) {
  if (!file) throw new Usage("issue needs the report's file");
  const { keep, render } = await import("./integrations/issue.mjs");
  const read = JSON.parse(fs.readFileSync(file, "utf8"));
  if (values["dry-run"]) {
    out(render(read).body);
    return 0;
  }
  const { GITHUB_TOKEN: token, GITHUB_REPOSITORY: repo, GITHUB_API_URL: base = "https://api.github.com" } = process.env;
  if (!token || !/^[\w.-]+\/[\w.-]+$/.test(repo ?? "")) throw new Error("the issue is the workflow's to write: GITHUB_TOKEN and GITHUB_REPOSITORY aren't set (--dry-run prints it)");
  const api = async (method, at, body) => {
    const res = await fetch(`${base}/repos/${repo}${at}`, {
      method,
      headers: { authorization: `Bearer ${token}`, accept: "application/vnd.github+json", "user-agent": "integrations-check", "x-github-api-version": "2022-11-28", ...(body && { "content-type": "application/json" }) },
      body: body && JSON.stringify(body),
      signal: AbortSignal.timeout(30_000),
    });
    if (!res.ok) throw new Error(`GitHub answered ${res.status} to ${method} ${at.split("?")[0]}`);
    return res.json();
  };
  out(await keep(read, api));
  return 0;
}

const COMMANDS = {
  list: ({ values }) => list(values),
  outdated: ({ values }) => outdated(values),
  probe: probes,
  check,
  bump,
  table: tableCommand,
  report,
  issue,
};

const OPTIONS = {
  all: { type: "boolean" },
  "by-hand": { type: "boolean" },
  "dry-run": { type: "boolean" },
  help: { type: "boolean", short: "h" },
  json: { type: "boolean" },
  "min-age": { type: "string" },
  offline: { type: "boolean" },
  strict: { type: "boolean" },
  version: { type: "string" },
  write: { type: "boolean" },
};

async function main(argv) {
  const [command, ...rest] = argv;
  if (!command || command === "help" || command === "--help" || command === "-h") {
    process.stdout.write(HELP);
    return 0;
  }
  if (!Object.hasOwn(COMMANDS, command)) throw new Usage(`"${command}" isn't a command`);
  let args;
  try {
    args = parseArgs({ args: rest, options: OPTIONS, allowPositionals: true });
  } catch (e) {
    throw new Usage(e.message);
  }
  if (args.values.help) {
    process.stdout.write(HELP);
    return 0;
  }
  return COMMANDS[command](args);
}

// Node's fetch reads HTTPS_PROXY only when it started with this set, so a
// command that asks a registry starts itself again behind a proxy.
function behindProxy() {
  const proxied = process.env.HTTPS_PROXY || process.env.https_proxy;
  if (process.env.INTEGRATIONS_PROXIED) {
    // Read at the start, and not for what a probe runs.
    delete process.env.INTEGRATIONS_PROXIED;
    delete process.env.NODE_USE_ENV_PROXY;
    return null;
  }
  if (!proxied || process.env.NODE_USE_ENV_PROXY || !["list", "outdated", "probe", "bump", "report", "issue"].includes(process.argv[2])) return null;
  return spawnSync(process.execPath, ["--disable-warning=UNDICI-EHPA", ...process.argv.slice(1)], { stdio: "inherit", env: { ...process.env, NODE_USE_ENV_PROXY: "1", INTEGRATIONS_PROXIED: "1" } }).status ?? 1;
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = behindProxy() ?? (await main(process.argv.slice(2)));
  } catch (e) {
    process.stderr.write(e instanceof Usage ? `${e.message}\n\n${HELP}` : `${e.message}\n`);
    process.exitCode = e instanceof Usage ? 2 : 1;
  }
}
