// A stand-in for Claude Code, used by the curator and Ask tests. It accepts the arguments Xenolith
// passes to `claude auth status`, to `claude -p` and for the model list, and speaks its stream-json.
// The thinking is fake-codex.mjs's: this one runs it with the prompt and says what it said in
// Claude Code's words, so both agents file a note the same way.
//
// FAKE_CLAUDE_MODE_FILE / FAKE_CLAUDE_MODE:
//   normal (default)   signed in; runs like fake-codex.mjs, whose other modes work here too
//   signed-out         `auth status` says so, and a run fails with 401
//   refused            `auth status` says signed in, but a run fails with 401 (an expired sign-in)
//   rate-limit         a run fails like a usage limit
// `auth login` sets the mode to normal.
// FAKE_CLAUDE_LOG      append {args, claudecode, apiKey, elsewhere} per call (JSON lines)

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const args = process.argv.slice(2);
const mode = (() => {
  try {
    return fs.readFileSync(process.env.FAKE_CLAUDE_MODE_FILE, 'utf8').trim();
  } catch {
    return process.env.FAKE_CLAUDE_MODE || 'normal';
  }
})();
const opt = (n) => (args.includes(n) ? args[args.indexOf(n) + 1] : undefined);
const say = (e) => process.stdout.write(`${JSON.stringify(e)}\n`);
if (process.env.FAKE_CLAUDE_LOG) {
  fs.appendFileSync(process.env.FAKE_CLAUDE_LOG, `${JSON.stringify({ args, claudecode: Boolean(process.env.CLAUDECODE), apiKey: Boolean(process.env.ANTHROPIC_API_KEY), elsewhere: Boolean(process.env.ANTHROPIC_BASE_URL || process.env.CLAUDE_CODE_USE_BEDROCK) })}\n`);
}

if (args[0] === 'auth' && args[1] === 'status') {
  const loggedIn = mode !== 'signed-out';
  process.stdout.write(`${JSON.stringify({ loggedIn, authMethod: loggedIn ? 'claude.ai' : 'none', email: 'someone@example.test' }, null, 2)}\n`);
  process.exit(loggedIn ? 0 : 1);
}

if (args[0] === 'auth' && args[1] === 'login') {
  fs.writeFileSync(process.env.FAKE_CLAUDE_MODE_FILE, 'normal');
  process.stdout.write('Login successful.\n');
  process.exit(0);
}

let input = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (d) => (input += d));
process.stdin.on('end', () => {
  if (opt('--input-format') === 'stream-json') {
    const efforts = ['low', 'medium', 'high', 'max'];
    const models = [
      { value: 'default', resolvedModel: 'claude-opus-5-6', displayName: 'Default (recommended)' },
      { value: 'opus', resolvedModel: 'claude-opus-5-6', displayName: 'Opus 5.6', description: 'For complex work', supportedEffortLevels: efforts },
      { value: 'sonnet', resolvedModel: 'claude-sonnet-5-6', displayName: 'Sonnet 5.6', description: 'Most efficient', supportedEffortLevels: efforts },
      { value: 'claude-sonnet-5-5', resolvedModel: 'claude-sonnet-5-5', displayName: 'Sonnet 5.5', overflow: true, supportedEffortLevels: efforts },
    ];
    say({ type: 'control_response', response: { subtype: 'success', request_id: JSON.parse(input).request_id, response: { models, account: { email: 'someone@example.test' } } } });
    return;
  }
  run(input);
});

function fail(status, error, text) {
  say({ type: 'assistant', message: { content: [{ type: 'text', text }] }, error });
  say({ type: 'result', subtype: 'success', is_error: true, api_error_status: status, result: text, usage: {} });
  process.exit(1);
}

function run(prompt) {
  say({ type: 'system', subtype: 'init', tools: ['StructuredOutput'], mcp_servers: [] });
  if (mode === 'signed-out' || mode === 'refused') return fail(401, 'authentication_failed', 'Failed to authenticate. API Error: 401 Invalid bearer token');
  if (mode === 'rate-limit') return fail(429, 'rate_limit', "You've hit your weekly limit · resets 11:59pm");
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'fake-claude-'));
  const out = path.join(dir, 'out.json');
  const codexArgs = ['exec', '-m', opt('--model'), '--output-schema', 'none', '-o', out];
  const wiki = JSON.parse(opt('--mcp-config') || '{}').mcpServers?.wiki;
  if (wiki) {
    const env = Object.entries(wiki.env).map(([k, v]) => `${k}=${JSON.stringify(v)}`);
    codexArgs.push('-c', `mcp_servers.wiki.command=${JSON.stringify(wiki.command)}`, '-c', `mcp_servers.wiki.args=${JSON.stringify(wiki.args)}`, '-c', `mcp_servers.wiki.env={${env.join(', ')}}`);
  }
  const child = spawn(process.execPath, [fileURLToPath(new URL('./fake-codex.mjs', import.meta.url)), ...codexArgs, '--json', '-'], {
    stdio: ['pipe', 'pipe', 'inherit'],
    // Its own mode, and no call in Codex's log.
    env: { ...process.env, FAKE_CODEX_LOG: '', FAKE_CODEX_MODE_FILE: process.env.FAKE_CLAUDE_MODE_FILE ?? '', FAKE_CODEX_MODE: mode },
  });
  child.stdin.end(prompt);
  let text = '';
  child.stdout.on('data', (d) => (text += d));
  child.on('close', (code) => {
    for (const e of text.trim().split('\n').map((l) => JSON.parse(l))) {
      const { id, type, tool, arguments: input, result, error } = e.item || {};
      if (type === 'mcp_tool_call' && e.type === 'item.started') say({ type: 'assistant', message: { content: [{ type: 'tool_use', id, name: `mcp__wiki__${tool}`, input }] } });
      if (type === 'mcp_tool_call' && e.type === 'item.completed') {
        say({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: id, content: result?.content ?? error?.message ?? '', is_error: Boolean(error || result?.isError) }] } });
      }
    }
    if (code !== 0) return fail(500, 'server_error', 'API Error: 500');
    const answer = fs.readFileSync(out, 'utf8');
    fs.rmSync(dir, { recursive: true });
    let structured;
    try {
      structured = JSON.parse(answer);
    } catch {
      // left out, as when the model never calls StructuredOutput
    }
    say({ type: 'result', subtype: 'success', is_error: false, result: answer, structured_output: structured, usage: { input_tokens: 10, output_tokens: 5, server_tool_use: {} } });
  });
}
