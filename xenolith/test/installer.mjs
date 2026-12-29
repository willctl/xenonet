// The installer (`xenolith install`), end to end in a sandbox. Its config-merge helpers have unit
// tests next to them in rust/crates/cli/src/install/.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { buildIcons } from '../scripts/build-icons.mjs';
import { rustBin } from './impl.mjs';

test('the installer: a sandboxed install merges into your files, re-runs as a no-op, and uninstalls cleanly', { timeout: 180_000 }, async () => {
  const repo = fileURLToPath(new URL('..', import.meta.url));
  if (!fs.existsSync(path.join(repo, 'dist', 'icons', 'xenolith-healthy.ico'))) buildIcons({ outDir: path.join(repo, 'dist', 'icons'), preview: false });
  const sb = await fsp.mkdtemp(path.join(os.tmpdir(), 'xenolith-rust-install-'));
  // The payload a release ships: the three programs, the window's files and the icons, in one folder.
  const from = path.join(sb, 'payload');
  const exe = process.platform === 'win32' ? '.exe' : '';
  await fsp.mkdir(from, { recursive: true });
  for (const name of [`xenolith${exe}`, `xenolith-service${exe}`, `xenolith-tray${exe}`, 'WebView2Loader.dll']) {
    const src = path.join(path.dirname(rustBin()), name);
    if (fs.existsSync(src)) await fsp.copyFile(src, path.join(from, name));
  }
  await fsp.cp(path.join(repo, 'dist', 'runtime', 'ui'), path.join(from, 'ui'), { recursive: true });
  await fsp.cp(path.join(repo, 'dist', 'icons'), path.join(from, 'icons'), { recursive: true });
  const bin = path.join(from, `xenolith${exe}`);
  const run = (cmd) => spawnSync(bin, [cmd, '--sandbox', sb, '--from', from], { encoding: 'utf8', timeout: 120_000 });
  try {
    // Your own files: instructions with your text, and a Claude desktop config (CRLF) with another server.
    const claudeMd = path.join(sb, '.claude', 'CLAUDE.md');
    await fsp.mkdir(path.dirname(claudeMd), { recursive: true });
    await fsp.writeFile(claudeMd, '# Mine\n\nBe terse.\n');
    const desktopDir =
      process.platform === 'win32' ? path.join(sb, 'AppData', 'Roaming', 'Claude') : process.platform === 'darwin' ? path.join(sb, 'Library', 'Application Support', 'Claude') : path.join(sb, '.config', 'Claude');
    const desktop = path.join(desktopDir, 'claude_desktop_config.json');
    await fsp.mkdir(desktopDir, { recursive: true });
    const mine = '{\r\n  "mcpServers": {\r\n    "other": {\r\n      "command": "x"\r\n    }\r\n  }\r\n}\r\n';
    await fsp.writeFile(desktop, mine);

    let r = run('install');
    assert.equal(r.status, 0, r.stdout + r.stderr);
    assert.match(r.stdout, /MCP over stdio OK: xenolith \d+\.\d+\.\d+, 5 tools, context_start OK/);
    assert.match(r.stdout, /hook OK under/);
    const alias=path.join(sb,'.local','bin','xenolith');
    const userPath=path.join(sb,'user-path.txt');
    if(process.platform==='linux'){
      assert.ok(fs.lstatSync(alias).isSymbolicLink());
      const login=spawnSync('/bin/sh',['-c','. "$HOME/.profile" && xenolith --version'],{env:{HOME:sb,PATH:'/usr/bin:/bin'},encoding:'utf8'});
      assert.equal(login.status,0,login.stderr);
    }
    if(process.platform==='win32')assert.ok(fs.readFileSync(userPath,'utf8').endsWith('runtime'));
    const text = fs.readFileSync(desktop, 'utf8');
    assert.ok(text.includes('\r\n'), 'your line endings are kept');
    const d = JSON.parse(text);
    assert.deepEqual(Object.keys(d.mcpServers), ['other', 'xenolith']);
    assert.deepEqual(d.mcpServers['xenolith'].args, ['serve']);
    assert.ok(fs.existsSync(`${desktop}.bak-xenolith`), 'backed up once');
    assert.match(fs.readFileSync(claudeMd, 'utf8'), /^# Mine\n\nBe terse\.\n\n<!-- XENOLITH:START/);
    const findRendered = (dir) => {
      for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
        const p = path.join(dir, e.name);
        if (e.isDirectory() && e.name === 'xenolith' && fs.existsSync(path.join(p, '.mcp.json'))) return p;
        if (e.isDirectory()) {
          const f = findRendered(p);
          if (f) return f;
        }
      }
      return null;
    };
    const rendered = findRendered(sb);
    const mcp = JSON.parse(fs.readFileSync(path.join(rendered, '.mcp.json'), 'utf8'));
    assert.match(mcp.mcpServers['xenolith'].command, /xenolith(\.exe)?$/);
    assert.match(JSON.parse(fs.readFileSync(path.join(rendered, 'hooks', 'hooks.json'), 'utf8')).hooks.SessionStart[0].hooks[0].command, / hook$/);
    assert.ok(fs.existsSync(path.join(sb, 'Xenolith', 'index.md')), 'the wiki is set up');

    r = run('install');
    assert.equal(r.status, 0, r.stdout + r.stderr);
    assert.match(r.stdout, /xenolith(\.exe)?: unchanged/);
    assert.match(r.stdout, /managed block already current/);

    // While Claude desktop runs (in the sandbox: this file), its config is left alone. Nothing for you to
    // do when it already has this install's entry; a step for you when it does not.
    const running = path.join(sb, 'claude-desktop-running');
    await fsp.writeFile(running, '');
    const current = fs.readFileSync(desktop, 'utf8');
    r = run('install');
    assert.equal(r.status, 0, r.stdout + r.stderr);
    assert.match(r.stdout, /ok\s+Claude desktop MCP: already registered/);
    assert.equal(fs.readFileSync(desktop, 'utf8'), current);
    const stale = JSON.parse(current);
    stale.mcpServers['xenolith'].command = 'C:/old/xenolith.exe';
    await fsp.writeFile(desktop, JSON.stringify(stale));
    r = run('install');
    assert.equal(r.status, 0, r.stdout + r.stderr);
    assert.match(r.stdout, /manual\s+Claude desktop MCP: quit Claude desktop/);
    assert.equal(JSON.parse(fs.readFileSync(desktop, 'utf8')).mcpServers['xenolith'].command, 'C:/old/xenolith.exe', 'not edited while it runs');
    await fsp.writeFile(desktop, current);
    await fsp.rm(running);

    r = run('uninstall');
    if(process.platform==='linux'){
      assert.equal(fs.existsSync(alias),false);
      assert.ok(!fs.readFileSync(path.join(sb,'.profile'),'utf8').includes('Xenolith CLI'));
    }
    if(process.platform==='win32')assert.equal(fs.readFileSync(userPath,'utf8'),'');
    assert.equal(r.status, 0, r.stdout + r.stderr);
    assert.equal(fs.readFileSync(claudeMd, 'utf8'), '# Mine\n\nBe terse.\n', 'your text, without the block');
    assert.equal(fs.readFileSync(desktop, 'utf8'), mine, 'your config as it was');
    assert.ok(fs.existsSync(path.join(sb, 'Xenolith', 'index.md')), 'the wiki is never deleted');
    if(process.platform==='linux'){
      await fsp.writeFile(alias,'existing command');
      assert.equal(run('install').status,0);
      assert.equal(run('uninstall').status,0);
      assert.equal(fs.readFileSync(alias,'utf8'),'existing command');
      await fsp.unlink(alias);
    }

    // Another app's config that is valid JSON but not an object stops the install and names the file.
    await fsp.writeFile(desktop, '[]');
    r = run('install');
    assert.notEqual(r.status, 0);
    assert.match(r.stdout + r.stderr, /claude_desktop_config\.json is not a JSON object/);
    assert.doesNotMatch(r.stderr, /panicked/);
    assert.equal(fs.readFileSync(desktop, 'utf8'), '[]', 'left as it was');
  } finally {
    await fsp.rm(sb, { recursive: true, force: true, maxRetries: 5 });
  }
});

test('an app that says no, or never answers, does not keep the others from being connected', { timeout: 120_000, skip: process.platform === 'win32' && 'the stand-ins for the apps are shell scripts' }, async () => {
  const repo = fileURLToPath(new URL('..', import.meta.url));
  const sb = fs.realpathSync.native(await fsp.mkdtemp(path.join(os.tmpdir(), 'xenolith-apps-')));
  const from = path.join(sb, 'payload');
  const bin = path.join(sb, 'bin');
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(XENOLITH_|XDG_|CODEX_HOME)/.test(k)));
  // The folders a --sandbox install uses, on every system (install::environment).
  Object.assign(env, { HOME: sb, XDG_CONFIG_HOME: path.join(sb, '.config'), XDG_DATA_HOME: path.join(sb, '.local', 'share'), XDG_STATE_HOME: path.join(sb, '.local', 'state'), XDG_CACHE_HOME: path.join(sb, '.cache') });
  try {
    for (const d of [from, bin, path.join(sb, '.claude'), path.join(sb, '.codex')]) await fsp.mkdir(d);
    for (const name of ['xenolith', 'xenolith-service', 'xenolith-tray']) await fsp.copyFile(path.join(path.dirname(rustBin()), name), path.join(from, name));
    await fsp.cp(path.join(repo, 'dist', 'runtime', 'ui'), path.join(from, 'ui'), { recursive: true });
    await fsp.cp(path.join(repo, 'dist', 'icons'), path.join(from, 'icons'), { recursive: true });
    const stub = (name, script) => fsp.writeFile(path.join(bin, name), `#!/bin/sh\n${script}\n`, { mode: 0o755 });
    const install = () => spawnSync(path.join(from, 'xenolith'), ['install', '--sandbox', sb], { encoding: 'utf8', timeout: 100_000, env });
    const rendered = path.join(sb, '.local', 'share', 'xenolith', 'marketplace', 'plugins', 'xenolith');
    const program = path.join(rendered, '..', '..', '..', 'runtime', 'xenolith');
    const version = JSON.parse(fs.readFileSync(path.join(repo, 'package.json'), 'utf8')).version;

    // Codex refuses the plugin; Claude Code takes it, as its own CLI does, into its cache.
    const cache = path.join(sb, '.claude', 'plugins', 'cache');
    const list = path.join(sb, '.claude', 'plugins', 'installed_plugins.json');
    await stub('codex', '[ "$2 $3" = "marketplace list" ] && echo personal && exit 0\n[ "$2" = add ] && echo "no such plugin" >&2 && exit 1\nexit 0');
    await stub(
      'claude',
      `case "$2" in
  install) mkdir -p "${cache}" && rm -rf "${cache}/x" && cp -R "${rendered}" "${cache}/x" && printf '%s' '{"plugins":{"xenolith@xenolith-local":[{"installPath":"${cache}/x"}]}}' > "${list}" ;;
  list) [ -f "${list}" ] && echo '[{"id":"xenolith@xenolith-local","installPath":"${cache}/x"}]' || echo '[]' ;;
esac
exit 0`,
    );
    let r = install();
    assert.equal(r.status, 1, r.stdout);
    assert.match(r.stdout, /hook OK under sh/, 'the self-test still ran');
    assert.match(r.stdout, /Installed, but not connected to every app/);
    assert.match(r.stderr, /1 app\(s\) could not be connected[^]*codex plugin add xenolith@personal failed:\nno such plugin/);
    assert.match(fs.readFileSync(path.join(sb, '.claude', 'CLAUDE.md'), 'utf8'), /XENOLITH:START/);
    const doctor = () => Object.fromEntries(JSON.parse(spawnSync(program, ['doctor', '--json'], { encoding: 'utf8', env }).stdout).apps.map((a) => [a.name, a.problem]));
    assert.deepEqual(doctor(), { 'Claude Code': null, 'Codex and ChatGPT': 'it has no xenolith plugin' });

    // Codex answers again, and keeps its own copy of an older version: doctor says so until the next install.
    const codexCache = path.join(sb, '.codex', 'plugins', 'cache', 'personal', 'xenolith');
    await fsp.mkdir(path.join(codexCache, '2.0.1'), { recursive: true });
    assert.match(doctor()['Codex and ChatGPT'], /^its plugin is at 2\.0\.1, not /);
    await stub('codex', `[ "$2 $3" = "marketplace list" ] && echo personal\n[ "$2" = add ] && rm -rf "${codexCache}/${version}" && cp -R "${rendered}" "${codexCache}/${version}"\nexit 0`);
    r = install();
    assert.equal(r.status, 0, r.stdout + r.stderr);
    const waits = { 'Claude Code': null, 'Codex and ChatGPT': 'its Xenolith hook waits for you to approve it (type /hooks in Codex)' };
    assert.deepEqual(doctor(), waits);
    // Approved once, as Codex records it: an update leaves the hooks as they were approved.
    const hooksFile = path.join(sb, '.codex', 'hooks.json');
    const approved = fs.readFileSync(hooksFile, 'utf8');
    await fsp.appendFile(path.join(sb, '.codex', 'config.toml'), `\n[hooks.state."${hooksFile}:session_start:0:0"]\ntrusted_hash = "sha256:x"\n`);
    r = install();
    assert.equal(r.status, 0, r.stdout + r.stderr);
    assert.equal(fs.readFileSync(hooksFile, 'utf8'), approved);
    assert.deepEqual(doctor(), { 'Claude Code': null, 'Codex and ChatGPT': null });
    assert.equal(JSON.parse(fs.readFileSync(path.join(codexCache, version, '.codex-plugin', 'plugin.json'), 'utf8')).hooks.hooks.SessionStart, undefined, 'not in the plugin too');
    // The hook an app kept runs the program installed now, whatever that hook asks.
    const hook = JSON.parse(approved).hooks.SessionStart[0].hooks[0].command;
    const run = (command) => spawnSync('sh', ['-c', command], { encoding: 'utf8', env, input: '{}' });
    assert.equal(JSON.parse(run(hook).stdout).hookSpecificOutput.hookEventName, 'SessionStart');
    for (const event of ['stop', 'an-event-from-a-newer-plugin']) assert.deepEqual([run(`${hook} ${event}`).status, run(`${hook} ${event}`).stdout], [0, ''], event);
    // Turned off by the person: said, and left to them.
    await fsp.writeFile(path.join(sb, '.claude', 'settings.json'), JSON.stringify({ enabledPlugins: { 'xenolith@xenolith-local': false } }));
    assert.equal(doctor()['Claude Code'], 'its Xenolith plugin is turned off');
  } finally {
    await fsp.rm(sb, { recursive: true, force: true, maxRetries: 5 });
  }
});
