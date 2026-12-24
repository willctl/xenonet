// The Rust toolchain and the crates the root Cargo.toml names, against what
// their registries said of the versions recorded (integrations/rust-toolchain
// and integrations/rust-crates, whose probes write the contracts).
import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

const read = (file) => fs.readFileSync(new URL(`../${file}`, import.meta.url), "utf8");
const json = (file) => JSON.parse(read(file));
const toml = (file, key) => new RegExp(`^${key}\\s*=\\s*"([^"]+)"`, "m").exec(read(file))?.[1];
const older = (a, b) => {
  const [x, y] = [a, b].map((v) => v.split(".").map(Number));
  for (let i = 0; i < 3; i++) if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) < (y[i] ?? 0);
  return false;
};

test("the pinned Rust is the one recorded, and it has every part and platform XenoNet builds with", () => {
  const { release, components } = json("integrations/rust-toolchain/contract/release.json");
  const pinned = toml("rust-toolchain.toml", "channel");
  assert.equal(pinned, release);
  assert.equal(pinned, json("integrations/rust-toolchain/integration.json").upstream[0].verified);
  const named = /^components = \[([^\]]*)\]/m.exec(read("rust-toolchain.toml"))[1].match(/[\w-]+/g);
  for (const c of [...named, "llvm-tools"]) assert.ok(components[`${c}-preview`]?.length === 5, `${c} is there for each platform the tools run on`);
  // deny.toml's [graph] lists the platforms XenoNet ships for.
  const targets = /^targets = \[([^\]]*)\]/m.exec(read("deny.toml"))[1].match(/[\w-]+/g).sort();
  assert.deepEqual(components["rust-std"], targets);
});

test("every crate builds on the Rust the crates declare, and none was yanked", () => {
  const declared = toml("Cargo.toml", "rust-version");
  assert.ok(!older(toml("rust-toolchain.toml", "channel"), declared), "the pin is at least the Rust declared");
  const crates = json("integrations/rust-crates/contract/crates.json");
  for (const [name, { rust, yanked }] of Object.entries(crates)) {
    assert.ok(!rust || !older(declared, rust), `${name} needs Rust ${rust}, and rust-version is ${declared}`);
    assert.equal(yanked, false, `${name}'s version was yanked`);
  }
});

test("every crate of the root Cargo.toml has a record, at the version the lockfile has", () => {
  const deps = /^\[workspace\.dependencies\]\n([\s\S]*?)(?=^\[)/m.exec(read("Cargo.toml"))[1];
  const named = [...deps.matchAll(/^([\w-]+)\s*=\s*(.+)$/gm)].filter(([, , spec]) => !/\b(path|git)\s*=/.test(spec)).map(([, name]) => name);
  // These three have records of their own: MCP, A2A and ACP.
  const elsewhere = ["a2a-lf", "agent-client-protocol", "rmcp"];
  const recorded = json("integrations/rust-crates/integration.json").upstream;
  assert.deepEqual(recorded.map((u) => u.name).sort(), named.filter((n) => !elsewhere.includes(n)).sort());
  assert.deepEqual(Object.keys(json("integrations/rust-crates/contract/crates.json")), recorded.map((u) => u.name).sort());
  const lock = read("Cargo.lock");
  for (const { name, verified } of recorded) assert.ok(lock.includes(`name = "${name}"\nversion = "${verified}"\n`), `Cargo.lock has ${name} ${verified}`);
});
