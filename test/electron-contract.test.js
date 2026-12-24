// Desktop against the Electron, electron-builder and electron-updater it is
// installed with: integrations/electron/contract/ holds the part of each that
// XenoNet uses, and an upgrade that changes one of them fails here, by name.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import Ajv from "ajv";
import * as yaml from "js-yaml";
import { API, apiOf, builderOf, updaterOf } from "../integrations/electron/probe.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const text = (file) => fs.readFileSync(path.join(root, file), "utf8");
const json = (file) => JSON.parse(text(file));
const contract = (name) => json(`integrations/electron/contract/${name}.json`);
const module = (file) => text(path.join("node_modules", file));
const pkg = json("package.json");

// electron/'s own calls, by the names it gives Electron's objects.
const NAMED = {
  app: ["App"],
  win: ["BaseWindow", "BrowserWindow"],
  w: ["BaseWindow", "BrowserWindow"],
  webContents: ["WebContents"],
  shell: ["Shell"],
  dialog: ["Dialog"],
  powerMonitor: ["PowerMonitor"],
  screen: ["Screen"],
  Menu: ["Menu"],
  nativeImage: ["NativeImage"],
  ipcMain: ["IpcMain"],
  ipcRenderer: ["IpcRenderer"],
  contextBridge: ["ContextBridge"],
  commandLine: ["CommandLine"],
  dock: ["Dock"],
  defaultSession: ["Session"],
  cookies: ["Cookies"],
  webRequest: ["WebRequest"],
};

test("every Electron call Desktop makes is in the contract", () => {
  const missing = [];
  for (const file of fs.readdirSync(path.join(root, "electron")).filter((f) => /\.c?js$/.test(f))) {
    const code = text(`electron/${file}`).replace(/^\s*(\/\/|\*).*$/gm, "");
    for (const [, name, member] of code.matchAll(/\b([A-Za-z]+)\??\.([A-Za-z]+)(?=\(|\?\.\()/g)) {
      const uses = NAMED[name]?.flatMap((i) => API[i]);
      // Events are read below, and electron/main.js has an array named shell.
      if (!uses || ["on", "once"].includes(member) || Object.hasOwn(Array.prototype, member)) continue;
      if (!uses.includes(member)) missing.push(`${file}: ${name}.${member}`);
    }
    for (const [, name, event] of code.matchAll(/\b(app|win|webContents|powerMonitor|defaultSession|tray)\.(?:on|once)\("([a-z-]+)"/g)) {
      const uses = { app: "App", win: "BaseWindow", webContents: "WebContents", powerMonitor: "PowerMonitor", defaultSession: "Session", tray: "Tray" }[name];
      if (![...API[uses], ...(name === "win" ? API.BrowserWindow : [])].includes(`@${event}`)) missing.push(`${file}: ${name} "${event}"`);
    }
  }
  assert.deepEqual([...new Set(missing)], [], "add these to API in integrations/electron/probe.mjs, then record the contract again");
});

test("the installed Electron has what the contract says, and nothing Desktop uses is deprecated", () => {
  const now = apiOf(module("electron/electron.d.ts"));
  assert.deepEqual(now, contract("api"));
  const gone = Object.entries(now).flatMap(([name, uses]) => Object.entries(uses).filter(([, is]) => !is || is.startsWith("deprecated:")).map(([use]) => `${name}.${use}`));
  assert.deepEqual(gone, []);
});

test("the updater has the events, settings and calls electron/updates.js uses", () => {
  const now = updaterOf((file) => module(file));
  assert.deepEqual(now, contract("updater"));
  assert.ok(Object.values(now).every((part) => Object.values(part).every(Boolean)));
  const code = text("electron/updates.js");
  for (const [, event] of code.matchAll(/\bon\("([a-z-]+)", /g)) assert.ok(now.events[event], event);
  for (const [, name] of code.matchAll(/updater\.([A-Za-z]+) = /g)) assert.ok(now.properties[name], name);
});

test("electron-builder takes every option package.json sets", () => {
  const scheme = json("node_modules/app-builder-lib/scheme.json");
  assert.deepEqual(builderOf(scheme, pkg.build), contract("builder"));
  const validate = new Ajv({ strict: false, allErrors: true, allowUnionTypes: true, validateFormats: false }).compile(scheme);
  assert.ok(validate(pkg.build), JSON.stringify(validate.errors?.slice(0, 5)));
});

test("the oldest macOS XenoNet names is one its Electron opens on", () => {
  const { macosMinimum, abi } = contract("runtime");
  assert.equal(module("electron/abi_version").trim(), abi, "Electron moved: record integrations/electron again");
  const at = (v) => v.split(".").map(Number).reduce((a, n, i) => a + n / 100 ** i, 0);
  assert.ok(at(pkg.build.mac.minimumSystemVersion) >= at(macosMinimum), `${pkg.build.mac.minimumSystemVersion} is older than Electron's ${macosMinimum}`);
});

// scripts/release.mjs writes latest-mac.yml with its own js-yaml, and every
// installed copy reads it with the older one its updater carries.
test("the js-yaml in electron-updater reads an update manifest the release script writes", () => {
  const manifest = {
    version: "0.10.0",
    files: [{ url: "XenoNet-0.10.0-arm64.zip", sha512: "0123456789+/0e10==", size: 1234567890 }, { url: "XenoNet-0.10.0-x64.zip", sha512: "=".repeat(88), size: 1 }],
    path: "XenoNet-0.10.0-arm64.zip",
    sha512: "a".repeat(200),
    releaseDate: "2026-12-23T10:00:00.000Z",
    releaseNotes: "First line: with a colon\n\n- a list\n",
    stagingPercentage: 10,
  };
  const written = yaml.dump(manifest);
  const theirs = createRequire(createRequire(import.meta.url).resolve("electron-updater"))("js-yaml");
  assert.deepEqual(theirs.load(written), manifest);
  assert.deepEqual(yaml.load(theirs.dump(manifest)), manifest);
});
