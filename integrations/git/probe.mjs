// Has git make a repo in each of its two ways of keeping refs, and records
// which of .git's files each act writes and what its pointers say
// (contract/layout.json). adapters/git reads those files itself and watches
// them, rather than asking git, so this is what it depends on.
//
// It needs the git it runs to be new enough for both (2.45). GIT, if set,
// is the one to run.
import fs from "node:fs";
import path from "node:path";

const git = process.env.GIT ?? "git";

function files(dir, at = "") {
  return fs.readdirSync(path.join(dir, at), { withFileTypes: true }).flatMap((e) => {
    const p = at ? `${at}/${e.name}` : e.name;
    if (e.isDirectory()) return files(dir, p);
    const s = fs.statSync(path.join(dir, p), { bigint: true });
    return [[p, `${s.ino} ${s.mtimeNs} ${s.size}`]];
  });
}

export async function probe({ dir, run }) {
  const at = await run(git, ["--version"]);
  const version = /(\d+)\.(\d+)/.exec(at.stdout);
  if (!version || Number(version[1]) * 1000 + Number(version[2]) < 2045) throw new Error(`${at.stdout.trim()} is too old: git keeps refs in tables since 2.45`);
  const env = { GIT_CONFIG_GLOBAL: process.platform === "win32" ? "NUL" : "/dev/null", GIT_CONFIG_NOSYSTEM: "1", ...(process.env.GIT_EXEC_PATH && { GIT_EXEC_PATH: process.env.GIT_EXEC_PATH }) };
  const settings = ["-c", "user.name=nova", "-c", "user.email=nova@example.invalid", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false"];
  const formats = {};
  for (const format of ["files", "reftable"]) {
    const app = path.join(dir, format);
    const side = path.join(dir, `${format}-side`);
    fs.mkdirSync(app);
    const must = async (args, cwd = app) => {
      const r = await run(git, [...settings, ...args], { clean: true, cwd, env });
      if (r.code !== 0) throw new Error(`git ${args[0]} failed: ${r.stderr.slice(-300)}`);
      return r.stdout.trim();
    };
    const dot = path.join(app, ".git");
    // What an act wrote, but for the objects and the reflogs, whose names a
    // commit makes up, with each table named for what it is.
    const wrote = async (act) => {
      const before = new Map(files(dot));
      await act();
      return [...new Set(files(dot).filter(([p, s]) => before.get(p) !== s && !/^objects\/|(^|\/)logs\//.test(p)).map(([p]) => p.replace(/0x[^/]*\.(ref|log)$/, "<table>.$1")))].sort();
    };
    await must(["init", "--quiet", `--ref-format=${format}`]);
    fs.writeFileSync(path.join(app, "a.txt"), "a\n");
    await must(["add", "a.txt"]);
    const acts = { commit: await wrote(() => must(["commit", "--quiet", "--message", "first"])) };
    acts.checkout = await wrote(() => must(["checkout", "--quiet", "-b", "next"]));
    await must(["worktree", "add", "--quiet", "-b", "side", side]);
    acts["worktree commit"] = await wrote(() => must(["commit", "--quiet", "--allow-empty", "--message", "second"], side));
    acts["worktree checkout"] = await wrote(() => must(["checkout", "--quiet", "-b", "side-next"], side));
    acts.stage = await wrote(async () => {
      fs.writeFileSync(path.join(app, "a.txt"), "b\n");
      await must(["add", "a.txt"]);
    });
    acts.remote = await wrote(() => must(["remote", "add", "origin", "https://example.invalid/me/app.git"]));
    const own = path.join(dot, "worktrees", `${format}-side`);
    const said = (file) => fs.readFileSync(file, "utf8").trim().split(fs.realpathSync(dir)).join("/work").split(dir).join("/work").split(path.sep).join("/");
    formats[format] = {
      acts: Object.fromEntries(Object.entries(acts).map(([k, v]) => [k, v.map((p) => p.replace(`${format}-side`, "side"))])),
      head: said(path.join(dot, "HEAD")),
      worktree: { ".git": said(path.join(side, ".git")).replace(`${format}-side`, "side"), commondir: said(path.join(own, "commondir")), HEAD: said(path.join(own, "HEAD")), tables: fs.existsSync(path.join(own, "reftable")) },
    };
  }
  return { files: { "contract/layout.json": formats }, notes: [`read from ${at.stdout.trim()}`] };
}
