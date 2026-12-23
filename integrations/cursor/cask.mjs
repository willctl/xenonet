// What Homebrew's cask of a Mac app says of the names XenoNet goes by: the
// app's and its bundle id's. Read from GitHub, with nothing installed. Not
// its version, which moves every few days and changes nothing here.
export async function cask(run, name) {
  const url = `https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/Casks/${name[0]}/${name}.rb`;
  const got = await run("curl", ["-fsSL", "--max-time", "30", url], {});
  if (got.code !== 0) throw new Error(`couldn't read ${url}: ${got.stderr.trim()}`);
  const all = (re) => [...new Set([...got.stdout.matchAll(re)].map((m) => m[1]))].sort();
  return {
    cask: name,
    apps: all(/^\s*app "([^"]+)"/gm),
    // Its preferences file is named by its bundle id, and so is what it quits.
    bundleIds: all(/(?:quit: "|\/Library\/Preferences\/(?!ByHost))([\w.-]+?)(?:\.plist)?"/g),
    macos: all(/depends_on macos: :(\w+)/g),
    disabled: /^\s*disable!/m.test(got.stdout),
  };
}
