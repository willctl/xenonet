// Downloads numbat's release, has it hook a made-up Gemini CLI as
// docs/guide/related-work.md says to, and hands those hooks one session. What
// numbat wrote is contract/records.ndjson: the fields XenoNet reads, with a
// made-up time. The names numbat gives agents and events, and which of the
// fields each published schema has, are in contract/schemas.json.
import fs from "node:fs";
import path from "node:path";

const REPO = "perplexityai/numbat";
const READ = ["event_type", "file_path", "git_branch", "model", "parent_session_id", "project_path", "record_type", "schema_version", "session_id", "source_agent", "timestamp"];

const asset = (version) => {
  const os = { linux: "linux", darwin: "darwin" }[process.platform];
  if (!os) throw new Error("the probe runs numbat on Linux or macOS");
  return `numbat_${version}_${os}_${process.arch === "arm64" ? "arm64" : "amd64"}.tar.gz`;
};

export async function probe({ dir, versions, run }) {
  const tag = versions[REPO];
  if (!tag) throw new Error("the probe needs the version to read");
  const must = async (cmd, args, options) => {
    const r = await run(cmd, args, options);
    if (r.code !== 0) throw new Error(`${cmd} ${args.slice(0, 2).join(" ")} failed: ${(r.stderr || r.stdout).slice(-400)}`);
    return r.stdout;
  };
  const archive = path.join(dir, "numbat.tar.gz");
  await must("curl", ["--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--output", archive, `https://github.com/${REPO}/releases/download/${tag}/${asset(tag.replace(/^v/, ""))}`]);
  await must("tar", ["-xzf", archive, "-C", dir]);
  const numbat = path.join(dir, "numbat");
  const home = path.join(dir, "home");
  const project = path.join(dir, "atlas");
  fs.mkdirSync(home, { recursive: true });
  fs.mkdirSync(project);
  const records = path.join(home, "records.ndjson");
  await must(numbat, ["hook", "install", "--agent", "gemini", "--emit", "events", "--output", "file", "--output-file", records], { clean: true, home });
  const { hooks } = JSON.parse(fs.readFileSync(path.join(home, ".gemini/settings.json"), "utf8"));
  const fire = async (event, more = {}) => {
    const name = / hook (\S+) /.exec(hooks[event][0].hooks[0].command)[1];
    const input = JSON.stringify({ session_id: "g-0000001", transcript_path: "", cwd: project, hook_event_name: event, timestamp: new Date().toISOString(), ...more });
    await must(numbat, ["hook", name, "--agent", "gemini", "--emit", "events", "--output", "file", "--output-file", records], { clean: true, home, cwd: project, input });
  };
  await fire("SessionStart", { source: "startup" });
  await fire("BeforeAgent", { prompt: "made up" });
  await fire("BeforeTool", { tool_name: "write_file", tool_input: { file_path: path.join(project, "src/a.js"), content: "a" } });
  await fire("BeforeTool", { tool_name: "read_file", tool_input: { file_path: path.join(project, "src/b.js") } });
  await fire("SessionEnd", { reason: "exit" });
  const lines = fs.readFileSync(records, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));
  const kept = lines.map((l) => {
    const o = Object.fromEntries(READ.filter((k) => k in l).map((k) => [k, typeof l[k] === "string" ? l[k].split(fs.realpathSync(project)).join("/work/atlas").split(project).join("/work/atlas") : l[k]]));
    if (o.timestamp) o.timestamp = "2026-01-01T00:00:00Z";
    return o;
  });

  const published = path.join(dir, "docs/schema");
  const versionsOf = fs.existsSync(published) ? fs.readdirSync(published).filter((v) => /^v\d/.test(v)).sort() : [];
  if (!versionsOf.length) throw new Error("the release carries no schemas");
  const schemas = {};
  let last;
  for (const v of versionsOf) {
    const s = JSON.parse(fs.readFileSync(path.join(published, v, "event-record.schema.json"), "utf8"));
    const properties = { ...s.properties, ...Object.assign({}, ...(s.allOf ?? []).map((a) => a.properties ?? {})) };
    schemas[properties.schema_version.const] = READ.filter((k) => k in properties);
    last = properties;
  }
  return {
    files: {
      "contract/records.ndjson": kept.map((l) => `${JSON.stringify(l)}\n`).join(""),
      "contract/schemas.json": { schemas, agents: [...last.source_agent.enum].sort(), events: [...last.event_type.enum].sort() },
    },
    notes: [],
  };
}
