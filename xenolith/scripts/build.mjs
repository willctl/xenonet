// Both window hosts use the same Rust/Wasm package. The binding generator
// supplies the browser ABI and module loader.
import { checkNoLocalPaths, remapFlags } from './package.mjs';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const pkg = JSON.parse(await fs.readFile(path.join(root, 'package.json'), 'utf8'));
// The window shows package.json's version and the Rust programs report rust/Cargo.toml's: one release, one number.
const cargoVersion = (await fs.readFile(path.join(root, 'rust', 'Cargo.toml'), 'utf8')).match(/^\[workspace\.package\][^[]*?^version = "([^"]+)"/m)?.[1];
if (cargoVersion !== pkg.version) {
  console.error(`Version mismatch: package.json says ${pkg.version}, rust/Cargo.toml [workspace.package] says ${cargoVersion}. Set both to the same version.`);
  process.exit(1);
}
const outdir = path.join(root, 'dist', 'runtime');

await fs.rm(outdir, { recursive: true, force: true });
const uiOut = path.join(outdir, 'ui');
const cwd = path.join(root, 'ui');
// Keep build paths out of Wasm panic locations as well as the native programs.
const flags = process.env.CARGO_ENCODED_RUSTFLAGS?.split('\x1f') ?? (process.env.RUSTFLAGS || '').split(/\s+/);
const env = { ...process.env, CARGO_ENCODED_RUSTFLAGS: [...flags.filter(Boolean), ...remapFlags()].join('\x1f') };
delete env.RUSTFLAGS;
const run = (exe, args) => execFileSync(exe, args, { cwd, env, stdio: 'inherit' });
const target = 'wasm32-unknown-unknown';
const build = path.join(cwd, 'target');
run('cargo', ['build', '--release', '--locked', '--target', target, '--target-dir', build]);
run('wasm-bindgen', ['--target', 'web', '--no-typescript', '--remove-name-section', '--out-dir', uiOut, '--out-name', 'app',
  path.join(build, target, 'release', 'xenolith_window.wasm')]);
await fs.appendFile(path.join(uiOut, 'app.js'), '\n__wbg_init();\n');
await fs.copyFile(path.join(cwd, 'src', 'app.css'), path.join(uiOut, 'app.css'));
await fs.copyFile(path.join(root, 'ui', 'index.html'), path.join(uiOut, 'index.html'));
await fs.copyFile(path.join(root, 'assets', 'icon', 'xenolith.svg'), path.join(uiOut, 'icon.svg'));
// The static route serves one path component. Keep the font licenses alongside the fonts.
await fs.cp(path.join(root, 'ui', 'fonts'), uiOut, { recursive: true });

checkNoLocalPaths(uiOut);
for (const f of await fs.readdir(uiOut, { withFileTypes: true })) {
  if (f.isDirectory()) continue;
  const { size } = await fs.stat(path.join(uiOut, f.name));
  console.log(`built ${path.relative(root, path.join(uiOut, f.name)).replace(/\\/g, '/')} (${(size / 1024).toFixed(0)} KB)`);
}
