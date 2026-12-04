// The throwaway mode's feature (docs/design/test-identity.md) is the
// `throwaway` feature of xenonet-http, xenonet-service and xenonet-cli,
// behind the xenonet-throwaway program, and nothing else turns it on. A
// whitelist over what Cargo itself parsed (`cargo metadata --no-deps`), not a
// search of manifest text, so quoting, tables, multi-line strings and arrays
// can't hide anything:
//
// - only those three packages define a feature named `throwaway`, with
//   exactly the values below;
// - no other feature, `default` included, has a value that reaches it;
// - no dependency of any kind lists it in its `features`;
// - no target but xenonet-throwaway requires it;
// - the keys' `testing` feature (xenonet_keys::FakeUnmarked, a vault that
//   never marks its chains) is enabled only by a dependency of kind "dev";
// - no committed .cargo/config names it (a rustflag could cfg it in).
import { spawnSync } from "node:child_process";
import { cargoCommand } from "./cargo.mjs";

const FEATURE = {
  "xenonet-http": [],
  "xenonet-service": ["xenonet-http/throwaway"],
  "xenonet-cli": ["xenonet-service/throwaway"],
};
const reaches = (value, name) => value.replace("?", "").split("/").pop() === name || value === `dep:${name}`;

export function throwawayBreaches(metadata) {
  const out = [];
  for (const pkg of metadata.packages ?? []) {
    for (const [feature, values] of Object.entries(pkg.features ?? {})) {
      if (feature === "throwaway") {
        const allowed = FEATURE[pkg.name];
        if (!allowed || JSON.stringify(values) !== JSON.stringify(allowed)) {
          out.push(`${pkg.name} defines the throwaway feature as ${JSON.stringify(values)}: only ${Object.keys(FEATURE).join(", ")} may, with their exact values`);
        }
      } else if (values.some((v) => reaches(v, "throwaway"))) {
        out.push(`${pkg.name}'s feature ${feature} reaches the throwaway feature (${values.join(", ")}): only the throwaway feature itself may`);
      }
      if (values.some((v) => v.replace("?", "") === "xenonet-keys/testing")) out.push(`${pkg.name}'s feature ${feature} turns on the keys' testing feature: dev-dependencies alone may`);
    }
    for (const dep of pkg.dependencies ?? []) {
      if ((dep.features ?? []).includes("throwaway")) out.push(`${pkg.name} turns on ${dep.name}'s throwaway feature in a ${dep.kind ?? "normal"} dependency: nothing may but the features above`);
      if (dep.name === "xenonet-keys" && (dep.features ?? []).includes("testing") && dep.kind !== "dev") {
        out.push(`${pkg.name} turns on the keys' testing feature in a ${dep.kind ?? "normal"} dependency: dev-dependencies alone may`);
      }
    }
    for (const target of pkg.targets ?? []) {
      if ((target["required-features"] ?? []).includes("throwaway") && !(pkg.name === "xenonet-cli" && target.name === "xenonet-throwaway")) {
        out.push(`${pkg.name}'s target ${target.name} requires the throwaway feature: only xenonet-cli's xenonet-throwaway program does`);
      }
    }
  }
  return out;
}

// Committed .cargo/config files: `files` are { path, text }.
export function configBreaches(files) {
  return files.filter((f) => /throwaway/.test(f.text)).map((f) => `${f.path} names the throwaway feature: a config's rustflags could build the mode into every program`);
}

// The workspace's own: metadata from the pinned cargo, and the committed configs.
export function workspaceBreaches(cwd) {
  const [file, argv, env] = cargoCommand(["metadata", "--format-version", "1", "--no-deps", "--locked"]);
  const run = spawnSync(file, argv, { cwd, env, encoding: "utf8", maxBuffer: 1 << 28, windowsHide: true });
  if (run.status !== 0) return [`cargo metadata failed, so the throwaway rule can't be checked:\n${run.stderr}`];
  const out = throwawayBreaches(JSON.parse(run.stdout));
  const listed = spawnSync("git", ["ls-files", "--", ".cargo", "*/.cargo/*", "**/.cargo/config*"], { cwd, encoding: "utf8", windowsHide: true });
  const files = (listed.stdout ?? "").split("\n").filter(Boolean).map((p) => ({ path: p, text: spawnSync("git", ["show", `:${p}`], { cwd, encoding: "utf8", maxBuffer: 1 << 26 }).stdout ?? "" }));
  return [...out, ...configBreaches(files)];
}
