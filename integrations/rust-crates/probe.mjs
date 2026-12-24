// What crates.io says of the crates XenoNet's root Cargo.toml names, at the
// versions given: the oldest Rust each builds on, the native library it links
// (a program can link only one of each, which is what holds rusqlite back),
// and whether the version was yanked.
export async function probe({ versions, run }) {
  const names = Object.keys(versions).sort();
  const crates = {};
  const next = [...names];
  const read = async () => {
    for (let name = next.shift(); name; name = next.shift()) {
      const at = name.length > 3 ? `${name.slice(0, 2)}/${name.slice(2, 4)}` : name.length === 3 ? `3/${name[0]}` : String(name.length);
      const got = await run("curl", ["-sSfL", "--retry", "2", "--max-time", "60", `https://index.crates.io/${at}/${name}`]);
      if (got.code !== 0) throw new Error(`crates.io's index couldn't be read for ${name}: ${got.stderr.trim()}`);
      const line = got.stdout.trim().split("\n").map((l) => JSON.parse(l)).find((v) => v.vers === versions[name]);
      if (!line) throw new Error(`crates.io has no ${name} ${versions[name]}`);
      const links = line.deps.some((d) => d.name === "libsqlite3-sys" && d.kind === "normal") ? "sqlite3" : (line.links ?? null);
      crates[name] = { rust: line.rust_version ?? null, links, yanked: line.yanked };
    }
  };
  await Promise.all(Array.from({ length: 6 }, read));
  return { files: { "contract/crates.json": Object.fromEntries(names.map((n) => [n, crates[n]])) }, notes: [] };
}
