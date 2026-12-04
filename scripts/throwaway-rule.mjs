// The throwaway mode's feature (docs/design/test-identity.md) is the
// `throwaway` feature of xenonet-http, xenonet-service and xenonet-cli,
// behind the xenonet-throwaway program, and nothing else turns it on. A
// whitelist, not a search for dependency entries: the word `throwaway` in
// any section of any manifest (dependencies of every kind, a target's,
// features, a `default`) is a breach unless it is one of the lines below,
// for the crate named. So no `default = ["throwaway"]`, no dev-dependency
// that would build the mode into target/debug/xenonet under `cargo test
// --workspace`, no other crate's feature that forwards it.
//
// And the keys' `testing` feature (xenonet_keys::FakeUnmarked, a vault that
// never marks its chains) is for dev-dependencies alone.
const ALLOWED = {
  "xenonet-http": ["throwaway = []"],
  "xenonet-service": ['throwaway = ["xenonet-http/throwaway"]'],
  "xenonet-cli": ['throwaway = ["xenonet-service/throwaway"]', 'name = "xenonet-throwaway"', 'required-features = ["throwaway"]'],
};

export function throwawayBreaches(crate, text) {
  const out = [];
  let section = "";
  for (const raw of text.split("\n")) {
    const line = raw.trim();
    if (line.startsWith("#")) continue;
    const head = /^\[+(.+?)\]+$/.exec(line);
    if (head) section = head[1];
    const squashed = line.replace(/\s+/g, " ");
    if (/throwaway/.test(line) && !(ALLOWED[crate] ?? []).includes(squashed)) {
      out.push(`${crate} names the throwaway feature outside the one wiring it (${line}): only ${Object.keys(ALLOWED).join(", ")} may, with their exact lines`);
    }
    if (/xenonet-keys/.test(line) && /testing/.test(line) && !/dev-dependencies$/.test(section)) {
      out.push(`${crate} turns on the keys' testing feature outside its dev-dependencies (${line})`);
    }
  }
  return out;
}
