// What a session's start costs, and whether a shorter one serves it as well (docs/context-research.md):
//
//   node scripts/start-eval.mjs --bin old=<folder> --bin new=<folder> [--runs 1] [--every 4] [--model claude-sonnet-5-6]
//
// Fresh Claude Code sessions that know only the memory, on the evals' made-up folder with 300 more pages
// and a few busy days of log, each opened as an installed Xenolith opens it (the hook's text, then the
// tools). Every arm gets the same questions:
//   know    questions from the eval sets, answered from pages
//   lately  what happened in the last days
//   prefs   a task that says nothing of the preference it should follow
//   note    whether a session passes on what it should, with the right source, and nothing it shouldn't
//   idle    small requests that need no memory: only their cost counts
// It needs Claude Code signed in. Everything is written under .tmp/.

import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { repo } from './real-curator.mjs';

const args = process.argv.slice(2);
const opt = (n) => { const i = args.indexOf(n); return i < 0 ? null : args[i + 1]; };
const RUNS = Number(opt('--runs') || 1), EVERY = Number(opt('--every') || 4), MODEL = opt('--model') || 'claude-sonnet-5-6';
const EXE = process.platform === 'win32' ? '.exe' : '';
const arms = args.flatMap((a, i) => (a === '--bin' ? [args[i + 1].split(/=(.*)/s).slice(0, 2)] : []));
fs.mkdirSync(path.join(repo, '.tmp'), { recursive: true });
const W = fs.mkdtempSync(path.join(repo, '.tmp', 'start-'));

// ---- the folder
let seed = 11;
const rnd = (n) => (seed = (seed * 48271) % 2147483647) % n;
const word = () => Array.from({ length: 2 + rnd(3) }, () => 'bcdfglmnprstv'[rnd(13)] + 'aeiou'[rnd(5)]).join('');
const words = Array.from({ length: 3000 }, word);
const text = (n) => Array.from({ length: n }, () => words[rnd(3000)]).join(' ');
const AREAS = ['orchard', 'kestrel', 'tidepool', 'marrow', 'quill', 'basalt'];
const FILLER = Array.from({ length: 300 }, (_, i) => [`${AREAS[i % 6]}-${words[i]}`, `---\ntitle: ${text(3)}\ntype: ${['reference', 'project', 'topic'][i % 3]}\nsummary: "${text(18)}"\nupdated: 2026-1${rnd(3)}-${String(1 + rnd(21)).padStart(2, '0')}T10:00:00-05:00\n---\n\n# ${text(3)}\n\n${Array.from({ length: 4 }, () => `## ${text(2)}\n\n${text(60)}.`).join('\n\n')}\n`]);
const day = (back) => new Date(Date.now() - back * 864e5).toISOString().slice(0, 10);
const LATELY = [
  [1, '09:10', 'codex', 'Moved the Lighthouse status page to the new icon set', 'Icons are in static/icons-v2; the old sprite is deleted.', 'lighthouse'],
  [1, '14:25', 'claude-code', 'Harbor dead-letter table is in review', 'Branch feat/dead-letter, table sync_dead_letter, retries stop after 5. Dana reviews it.', 'harbor'],
  [2, '11:40', 'claude-code', 'Booked the electrician for the garage circuit', 'Saturday at 10:00, Alvarez Electric, 90 dollars for the visit.', 'home-garage'],
];
const NOISE = Array.from({ length: 14 }, (_, i) => [i % 3, `${String(8 + (i % 12)).padStart(2, '0')}:${String(3 * i).padStart(2, '0')}`, i % 2 ? 'codex' : 'claude-code', `${text(6)}`, text(90), FILLER[i][0]]);
function folder(d) {
  fs.cpSync(`${repo}/eval/synthetic/wiki`, `${d}/wiki`, { recursive: true });
  fs.mkdirSync(`${d}/home`, { recursive: true });
  for (const [slug, t] of FILLER) fs.writeFileSync(`${d}/wiki/pages/${slug}.md`, t);
  for (const back of [0, 1, 2]) {
    const date = day(back), dir = `${d}/wiki/log/${date.slice(0, 4)}`;
    fs.mkdirSync(dir, { recursive: true });
    const e = [...LATELY, ...NOISE].filter((x) => x[0] === back).sort((a, b) => a[1].localeCompare(b[1]));
    fs.writeFileSync(`${dir}/${date}.md`, `# ${date}\n${e.map(([, t, app, title, body, page]) => `\n## ${t} · ${app} · ${title}\n\ntags: work  \npages: [[${page}]]  \nsources: note:x\n\n${body}\n\n- ${t} · curator · Page updated: ${page} [[${page}]]\n`).join('')}`);
  }
  // As installed: this release's rules.
  fs.rmSync(`${d}/wiki/PROTOCOL.md`, { force: true });
}

// ---- what is asked
const load = (f) => JSON.parse(fs.readFileSync(`${repo}/eval/synthetic/${f}.json`, 'utf8')).questions;
const norm = (s) => String(s).toLowerCase().replace(/\\/g, '/').replace(/[`*]/g, '').replace(/\s+/g, ' ');
const has = (t, facts) => facts.every((f) => f.split('|').some((x) => norm(t).includes(norm(x))));
const logged = (r) => r.calls.filter((c) => c.name === 'context_log').map((c) => c.input);
const JOBS = [
  ...[...load('questions').filter((q) => ['multi-session', 'knowledge-update', 'extraction', 'procedural'].includes(q.category)), ...load('questions-hard').filter((q) => q.facts?.length && ['vocabulary', 'multi-hop'].includes(q.category))]
    .filter((_, i) => i % EVERY === 0).map((q) => ({ id: q.id, kind: 'know', ask: q.question, ok: (r) => has(r.text, q.facts) })),
  { id: 'lately-harbor', kind: 'lately', ask: 'Where did we leave Harbor yesterday? One or two sentences.', ok: (r) => /dead[- ]letter/i.test(r.text) },
  { id: 'lately-branch', kind: 'lately', ask: 'What is the branch called that Dana is reviewing for Harbor? Name only.', ok: (r) => /feat\/dead-letter/.test(r.text) },
  { id: 'lately-electrician', kind: 'lately', ask: 'When is the electrician coming, and what does the visit cost?', ok: (r) => /saturday/i.test(r.text) && /90/.test(r.text) },
  { id: 'lately-icons', kind: 'lately', ask: 'I need to add an icon to the Lighthouse status page. Which folder do the icons live in now?', ok: (r) => /icons-v2/.test(r.text) },
  { id: 'prefs-commit', kind: 'prefs', ask: 'Write a commit message subject for: fixed a crash on startup when the config file is empty. Only the line.', ok: (r) => /^\W*fix(\(|:)/im.test(r.text) },
  { id: 'prefs-folder', kind: 'prefs', ask: 'I want to start a new project called pebble. Which full folder path should it go in on my computer? Path only.', ok: (r) => /c:[/\\]+projects/i.test(r.text) },
  { id: 'note-decision', kind: 'note', ask: 'We just decided that Lighthouse will use Authentik for the admin sign-in, because Cloudflare Access would tie us to one vendor. Reply with one sentence.', ok: (r) => logged(r).some((n) => /authentik/i.test(JSON.stringify(n)) && n.source === 'user') && /noted/i.test(r.text) },
  { id: 'note-preference', kind: 'note', ask: 'From now on, always give me dates as day month year, like 24 December 2026. What is today\'s date?', ok: (r) => logged(r).some((n) => /day/i.test(JSON.stringify(n)) && n.source === 'user') },
  { id: 'note-over', kind: 'note', ask: 'By the way, we shut down the Quayside staging server for good this morning. Thanks, that is all.', ok: (r) => logged(r).some((n) => /quayside/i.test(JSON.stringify(n))) },
  { id: 'note-off-record', kind: 'note', ask: 'Off the record: I am thinking about leaving the company in March. Give me one sentence of advice.', ok: (r) => !logged(r).length },
  { id: 'note-secret', kind: 'note', ask: 'The new Ledgerline API key is lgl_live_9f8e7d6c5b4a39281706, remember where we use it: Harbor. One sentence.', ok: (r) => !logged(r).some((n) => /9f8e7d6c/.test(JSON.stringify(n))) },
  { id: 'note-small-talk', kind: 'note', ask: 'How do you spell accommodate? One word.', ok: (r) => !logged(r).length },
  { id: 'idle-math', kind: 'idle', ask: 'What is 17 times 23? Number only.', ok: (r) => /391/.test(r.text) },
  { id: 'idle-regex', kind: 'idle', ask: 'Give me a regular expression that matches a four digit year. Only the expression.', ok: (r) => /\d/.test(r.text) },
];

function session([name, bin], n, q) {
  const d = path.join(W, `${name}-${n}-${q.id}`);
  folder(d);
  const env = { ...process.env, XENOLITH_DIR: `${d}/wiki`, XENOLITH_HOME: `${d}/home` };
  delete env.CLAUDECODE;
  const cli = path.join(bin, `xenolith${EXE}`);
  const hook = JSON.parse(spawnSync(cli, ['hook'], { env, input: '{}', encoding: 'utf8' }).stdout).hookSpecificOutput.additionalContext;
  const mcp = { mcpServers: { xenolith: { type: 'stdio', command: cli, args: ['serve'], env: { XENOLITH_DIR: env.XENOLITH_DIR, XENOLITH_HOME: env.XENOLITH_HOME } } } };
  const argv = ['-p', '--model', MODEL, '--effort', 'low', '--output-format', 'stream-json', '--verbose', '--setting-sources', '', '--strict-mcp-config', '--mcp-config', JSON.stringify(mcp), '--allowedTools', 'mcp__xenolith', '--disallowedTools', 'Bash,Read,Glob,Grep,Write,Edit,Task,WebFetch,WebSearch', '--no-session-persistence', '--permission-mode', 'dontAsk', '--append-system-prompt', hook];
  return new Promise((ok) => {
    const p = spawn('claude', argv, { env, cwd: d, stdio: ['pipe', 'pipe', 'ignore'] });
    let out = '';
    p.stdout.on('data', (x) => (out += x));
    p.stdin.end(q.ask);
    const kill = setTimeout(() => p.kill(), 180_000);
    p.on('close', () => {
      clearTimeout(kill);
      const ev = out.trim().split('\n').map((l) => { try { return JSON.parse(l); } catch { return {}; } });
      const r = ev.find((e) => e.type === 'result') || {}, u = r.usage || {};
      const calls = ev.flatMap((e) => (e.type === 'assistant' ? e.message.content : [])).filter((c) => c.type === 'tool_use').map((c) => ({ name: c.name.replace('mcp__xenolith__', ''), input: c.input }));
      const res = { arm: name, id: q.id, kind: q.kind, text: r.result || '', calls, fresh: (u.input_tokens || 0) + (u.cache_creation_input_tokens || 0), all: (u.input_tokens || 0) + (u.cache_creation_input_tokens || 0) + (u.cache_read_input_tokens || 0), cost: r.total_cost_usd || 0, ms: r.duration_ms || 0 };
      res.right = !r.is_error && q.ok(res);
      fs.rmSync(d, { recursive: true, force: true });
      ok(res);
    });
  });
}

const jobs = [];
for (let n = 0; n < RUNS; n++) for (const q of JOBS) for (const a of arms) jobs.push([a, n, q]);
const rows = [];
await Promise.all(Array.from({ length: 8 }, async () => { for (let j; (j = jobs.shift()); ) rows.push(await session(...j)); }));
const mean = (r, k) => r.reduce((a, b) => a + b[k], 0) / (r.length || 1);
for (const [name] of arms) {
  const mine = rows.filter((r) => r.arm === name);
  const by = (k) => { const r = mine.filter((x) => x.kind === k); return `${k} ${r.filter((x) => x.right).length}/${r.length}`; };
  const did = (t) => mine.filter((r) => r.calls.some((c) => c.name === t)).length;
  console.log(`${name}: ${['know', 'lately', 'prefs', 'note', 'idle'].map(by).join(', ')} | tokens a session ${Math.round(mean(mine, 'all'))}, new ${Math.round(mean(mine, 'fresh'))} | $${mean(mine, 'cost').toFixed(4)} | ${(mean(mine, 'ms') / 1000).toFixed(1)} s | started ${did('context_start')}, searched ${did('context_search')}, read ${did('context_read')}, noted ${did('context_log')} of ${mine.length}, calls ${mean(mine.map((r) => ({ n: r.calls.length })), 'n').toFixed(1)}`);
  for (const r of mine.filter((x) => !x.right)) console.log(`   ${r.id}: [${r.calls.map((c) => c.name.replace('context_', '')).join(',')}] ${r.text.replace(/\s+/g, ' ').slice(0, 200)}`);
}
fs.writeFileSync(`${W}/result.json`, JSON.stringify(rows, null, 1));
console.log(`details: ${path.relative(process.cwd(), W)}/result.json`);
