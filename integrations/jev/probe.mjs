// Fetches JevRouter at the commit XenoNet's routing follows, builds its
// router, and records what route() answers for XenoNet's three candidates
// and policy, over the answers a decision model could give
// (contract/route.json). jev.rs answers the same or its test fails.
import fs from "node:fs";
import path from "node:path";

const REPO = "https://github.com/Arcobalneo/JevRouter";

// As routing.rs's inventory makes them, with a Codex session on the map.
const candidate = (id, name, type, available) => ({
  id, name, type, description: `What ${name} takes.`, permissions: ["suggest"], risk: { level: "low" }, availability: { available },
  verification: { status: "verified", source: "XenoNet observed sessions" }, policy: { requires_confirmation: true },
});
const CANDIDATES = [candidate("codex", "Codex", "subagent", true), candidate("claude", "Claude Code", "subagent", false), candidate("review", "Human review", "skill", true)];
// jev.rs's policy().
const POLICY = { min_confidence: 0.75, require_verified_candidates: true, allowed_risk_levels: ["low"], confirmation_risk_levels: ["low"], single_stage_max_candidates: 32 };

const choice = (picked, codex, claude, review, more = {}) => ({ type: "choice", choice: picked, probabilities: { codex, claude, review }, ...more });
const ANSWERS = {
  sure: choice("codex", 0.8, 0.1, 0.1, { confidence: 0.9 }),
  "at the threshold": choice("codex", 0.75, 0.05, 0.2, { confidence: 0.75 }),
  unsure: choice("codex", 0.6, 0.2, 0.2, { confidence: 0.6 }),
  "no confidence given": choice("review", 0.1, 0.1, 0.8),
  "one that isn't available": choice("claude", 0.3, 0.6, 0.1, { confidence: 0.9 }),
  "a tie": choice("review", 0.45, 0.1, 0.45, { confidence: 0.8 }),
  "a choice that isn't the likeliest": choice("review", 0.7, 0.1, 0.2, { confidence: 0.8 }),
  "nobody known": choice("gemini", 0.1, 0.1, 0.8, { confidence: 0.9 }),
  "a probability missing": { type: "choice", choice: "codex", probabilities: { codex: 1 }, confidence: 0.9 },
  "a probability above one": choice("codex", 1.2, 0, 0, { confidence: 0.9 }),
  "a confidence above one": choice("codex", 1, 0, 0, { confidence: 1.5 }),
  "another kind of answer": { type: "score", score: 3 },
  "no answer": null,
};

const DRIVER = `import fs from "node:fs";
import { JevRouter } from "./out/router.js";
const { candidates, policy, answers } = JSON.parse(fs.readFileSync(0, "utf8"));
const out = {};
for (const [name, tool] of Object.entries(answers)) {
  const provider = { name: "XenoNet OpenRouter", decide: async () => ({ answers: tool ? { tool } : {}, model: "made-up" }) };
  const r = await new JevRouter(provider, policy).route({ request: "made up", actor_permissions: ["suggest"] }, candidates);
  delete r.request_id;
  delete r.decision_id;
  out[name] = r;
}
process.stdout.write(JSON.stringify(out));
`;

export async function probe({ dir, versions, run }) {
  const at = versions[REPO] ?? "HEAD";
  const must = async (cmd, args, options) => {
    const r = await run(cmd, args, options);
    if (r.code !== 0) throw new Error(`${cmd} ${args[0]} failed: ${(r.stderr || r.stdout).slice(-400)}`);
    return r;
  };
  await must("git", ["init", "--quiet", dir]);
  await must("git", ["-C", dir, "fetch", "--quiet", "--depth", "1", REPO, at]);
  await must("git", ["-C", dir, "checkout", "--quiet", "FETCH_HEAD", "--", "src", "LICENSE"]);
  fs.writeFileSync(path.join(dir, "package.json"), '{ "type": "module" }\n');
  await must(process.platform === "win32" ? "npm.cmd" : "npm", ["install", "--prefix", dir, "--no-audit", "--no-fund", "--ignore-scripts", "typescript@5.9.3", "yaml@2"]);
  // It has no types for Node here, so tsc complains; what it writes is what's wanted.
  await run(process.execPath, [path.join(dir, "node_modules/typescript/lib/tsc.js"), "--outDir", "out", "--module", "nodenext", "--target", "es2022", "--skipLibCheck", "src/router.ts"]);
  if (!fs.existsSync(path.join(dir, "out/router.js"))) throw new Error("JevRouter's router didn't build");
  fs.writeFileSync(path.join(dir, "driver.mjs"), DRIVER);
  const answered = await must(process.execPath, ["driver.mjs"], { clean: true, cwd: dir, input: JSON.stringify({ candidates: CANDIDATES, policy: POLICY, answers: ANSWERS }) });
  const results = JSON.parse(answered.stdout);
  return {
    files: {
      "contract/route.json": {
        candidates: CANDIDATES,
        policy: POLICY,
        cases: Object.entries(ANSWERS).map(([name, answer]) => ({ name, answer, result: results[name] })),
        license: fs.readFileSync(path.join(dir, "LICENSE"), "utf8").split("\n")[0],
      },
    },
    notes: [],
  };
}
