import { type Context, type Meta, OverBudget, t } from "../index.ts";

export const meta: Meta = {
  name: "triage",
  grant: { harnesses: ["claude-code"], tokens: 60_000, minutes: 5, acts: [] },
};

const logs = [
  "12:01:07 api ERROR pool timeout after 30000ms (active=50 idle=0 waiting=212)\n12:01:07 api WARN GET /orders 503",
  "12:00:58 db LOG checkpoint starting\n12:01:02 db WARNING could not write temp file: No space left on device",
  "12:01:11 worker ERROR job 8812 failed: connect ETIMEDOUT 10.0.3.7:5432 (attempt 5/5)",
  "12:01:15 web INFO deploy 4f2c finished\n12:01:16 web INFO GET /health 200 3ms",
  "11:59:40 cron INFO nightly-export started\n12:00:51 cron INFO nightly-export wrote 212 GB to /var/lib/postgresql/tmp",
  "12:01:20 cache WARN evicted 1200 keys in 1s (maxmemory-policy allkeys-lru)",
];

const diagnosis = t.object({
  service: t.string(),
  severity: t.enum(["none", "low", "high"]),
  cause: t.string("the likeliest cause, in one sentence"),
});
const verdict = t.object({ root_cause: t.string(), first_step: t.string(), services_affected: t.array(t.string()) });

export default async function (x: Context) {
  // Set aside for the reading, so the summary always has tokens left.
  const reading = x.narrow({ tokens: 45_000 });
  const found = await x.all(logs, async (log) => {
    try {
      return await reading.open("claude-code", { model: "claude-haiku-5-5" }).ask(`Diagnose this log:\n${log}`, { returns: diagnosis });
    } catch (e) {
      if (e instanceof OverBudget) return null;
      throw e;
    }
  });
  reading.close();
  const read = found.filter((d) => d !== null);
  const summary = await x.open("claude-code", { model: "claude-sonnet-5-6" }).ask(
    `These diagnoses come from one incident. Find the one root cause.\n${JSON.stringify(read.filter((d) => d.severity !== "none"), null, 1)}`,
    { returns: verdict },
  );
  return { ...summary, read: read.length, skipped: found.length - read.length };
}
