// What Desktop depends on in Electron, electron-builder and electron-updater,
// read from the published packages. test/electron-contract.test.js reads the
// installed packages with the same functions, so an upgrade that moves
// something Desktop uses fails there, by name.
import fs from "node:fs";
import path from "node:path";

// What Desktop's code (electron/) and its packaging use, by the interface it
// is on in electron.d.ts. The test finds a call in electron/ that isn't here.
export const API = {
  App: ["commandLine", "dock", "isPackaged", "name", "exit", "focus", "getAppPath", "getLoginItemSettings", "getName", "getPath", "getSystemLocale", "getVersion", "isInApplicationsFolder", "moveToApplicationsFolder", "quit", "relaunch", "requestSingleInstanceLock", "setAppUserModelId", "setLoginItemSettings", "setName", "setPath", "setToastActivatorCLSID", "whenReady", "@activate", "@before-quit", "@second-instance", "@window-all-closed"],
  BaseWindow: ["center", "close", "destroy", "flashFrame", "focus", "getBounds", "getContentBounds", "getContentSize", "getMinimumSize", "hide", "isDestroyed", "isFocused", "isFullScreen", "isMinimized", "isVisible", "minimize", "moveTop", "restore", "setBackgroundColor", "setContentSize", "setFullScreen", "setMinimumSize", "setSkipTaskbar", "setTitleBarOverlay", "show", "showInactive", "@close", "@focus", "@hide", "@leave-full-screen", "@minimize", "@restore", "@show"],
  BrowserWindow: ["loadURL", "webContents", "@ready-to-show"],
  BaseWindowConstructorOptions: ["backgroundColor", "height", "icon", "minHeight", "minWidth", "show", "skipTaskbar", "title", "titleBarOverlay", "titleBarStyle", "trafficLightPosition", "width", "x", "y"],
  BrowserWindowConstructorOptions: ["webPreferences"],
  WebPreferences: ["backgroundThrottling", "contextIsolation", "preload", "sandbox", "spellcheck"],
  WebContents: ["beginFrameSubscription", "capturePage", "debugger", "endFrameSubscription", "executeJavaScript", "getURL", "invalidate", "isLoading", "reloadIgnoringCache", "send", "setAudioMuted", "setBackgroundThrottling", "setWindowOpenHandler", "@did-fail-load", "@did-finish-load", "@render-process-gone", "@unresponsive", "@will-navigate"],
  Debugger: ["attach", "isAttached", "sendCommand"],
  Session: ["cookies", "setSpellCheckerLanguages", "webRequest", "@will-download"],
  Cookies: ["remove", "set"],
  WebRequest: ["onBeforeSendHeaders"],
  DownloadItem: ["getFilename", "setSavePath", "@done"],
  Dialog: ["showErrorBox", "showMessageBox", "showOpenDialog", "showSaveDialog"],
  Shell: ["openExternal", "openPath", "readShortcutLink", "showItemInFolder", "trashItem", "writeShortcutLink"],
  Notification: ["close", "show", "@click", "@close", "@failed"],
  LoginItemSettings: ["openAtLogin", "status", "wasOpenedAtLogin"],
  PowerMonitor: ["getSystemIdleState", "@lock-screen", "@resume", "@suspend", "@unlock-screen"],
  Screen: ["getDisplayMatching", "getPrimaryDisplay"],
  CommandLine: ["appendSwitch"],
  Menu: ["buildFromTemplate", "setApplicationMenu"],
  NativeImage: ["addRepresentation", "createEmpty", "createFromBuffer", "createFromDataURL", "getSize", "isEmpty", "resize", "setTemplateImage", "toBitmap", "toJPEG", "toPNG"],
  MenuItemConstructorOptions: ["accelerator", "checked", "click", "enabled", "label", "registerAccelerator", "role", "submenu", "type"],
  Tray: ["destroy", "setContextMenu", "setImage", "setTitle", "setToolTip", "@click"],
  Dock: ["bounce", "hide", "setBadge", "setIcon", "show"],
  IpcMain: ["handle", "on"],
  IpcRenderer: ["invoke", "on", "removeListener", "send"],
  ContextBridge: ["exposeInMainWorld"],
};

// electron-updater, as electron/updates.js drives it.
export const UPDATER = {
  properties: ["allowDowngrade", "allowPrerelease", "autoDownload", "autoInstallOnAppQuit", "disableWebInstaller", "logger"],
  methods: ["checkForUpdates", "downloadUpdate", "quitAndInstall"],
  events: ["download-progress", "error", "update-available", "update-downloaded", "update-not-available"],
  // The update manifest (latest.yml, latest-mac.yml) that
  // scripts/release.mjs checks and joins.
  manifest: { UpdateInfo: ["files", "version"], UpdateFileInfo: ["url"], BlockMapDataHolder: ["sha512", "size"], ProgressInfo: ["percent"] },
};

const tidy = (s) => s.replace(/\s+/g, " ").replace(/\( /g, "(").trim();

// The declaration of one class or interface, with the ones it extends left
// out, or null.
function block(dts, name) {
  const m = new RegExp(`^[ \\t]*(?:export )?(?:declare )?(?:abstract )?(?:class|interface) ${name}(?=[ <{])[^{]*\\{`, "m").exec(dts);
  if (!m) return null;
  let depth = 1, i = m.index + m[0].length;
  const start = i;
  // Comments hold braces of their own ({@link …}, examples).
  while (i < dts.length && depth) {
    if (dts.startsWith("/*", i)) { i = dts.indexOf("*/", i) + 2; continue; }
    if (dts.startsWith("//", i)) { i = dts.indexOf("\n", i) + 1; continue; }
    if (dts[i] === "{") depth++;
    else if (dts[i] === "}") depth--;
    i++;
  }
  return dts.slice(start, i - 1);
}

// The members of a declaration: { name, text, deprecated }, an event as "@name".
export function members(dts, name) {
  const body = block(dts, name);
  if (body === null) return null;
  const out = [];
  let i = 0, note = "", from = 0, depth = 0;
  const end = (to) => {
    const text = tidy(body.slice(from, to).replace(/\/\*[\s\S]*?\*\//g, " ").replace(/^\s*\/\/.*$/gm, " "));
    const event = /^on\(event: '([^']+)'/.exec(text)?.[1];
    const plain = /^(?:public |readonly |static |abstract |protected |private )*([A-Za-z_$][\w$]*)/.exec(text)?.[1];
    if (text && plain && (event || !/^(on|once|off|addListener|removeListener)\(event: '/.test(text))) out.push({ name: event ? `@${event}` : plain, text, deprecated: /@deprecated|\*\*Deprecated/.test(note) });
    note = "";
  };
  while (i < body.length) {
    if (body.startsWith("/*", i)) {
      const to = body.indexOf("*/", i) + 2;
      if (!depth) note += body.slice(i, to);
      i = to;
      continue;
    }
    if (body.startsWith("//", i)) { i = body.indexOf("\n", i) + 1 || body.length; continue; }
    if ("({[".includes(body[i])) depth++;
    else if (")}]".includes(body[i])) depth--;
    else if (body[i] === ";" && !depth) { end(i); from = i + 1; }
    i++;
  }
  return out;
}

// { interface: { member: its declaration } } of what's used; a member that
// is gone is null, a deprecated one says so.
export function apiOf(dts, uses = API) {
  const out = {};
  for (const name of Object.keys(uses).sort()) {
    const all = members(dts, name);
    out[name] = Object.fromEntries([...uses[name]].sort().map((use) => {
      const found = (all ?? []).filter((m) => m.name === use);
      if (!found.length) return [use, null];
      const text = [...new Set(found.map((m) => m.text))].join(" | ");
      return [use, found.every((m) => m.deprecated) ? `deprecated: ${text}` : text];
    }));
  }
  return out;
}

// `read(file)`: a file of the installed packages, by its path under node_modules.
export function updaterOf(read) {
  const updater = members(read("electron-updater/out/AppUpdater.d.ts"), "AppUpdater");
  const events = read("electron-updater/out/types.d.ts") + read("electron-updater/out/AppUpdater.d.ts");
  const info = read("builder-util-runtime/out/updateInfo.d.ts") + read("builder-util-runtime/out/blockMapApi.d.ts") + read("builder-util-runtime/out/ProgressCallbackTransform.d.ts");
  const has = (name) => updater.find((m) => m.name === name || m.text.startsWith(`get ${name}(`) || m.text.startsWith(`set ${name}(`))?.text ?? null;
  return {
    properties: Object.fromEntries(UPDATER.properties.map((p) => [p, has(p)])),
    methods: Object.fromEntries(UPDATER.methods.map((m) => [m, has(m) ?? members(read("electron-updater/out/BaseUpdater.d.ts"), "BaseUpdater").find((x) => x.name === m)?.text ?? null])),
    events: Object.fromEntries(UPDATER.events.map((e) => [e, new RegExp(`(?:"${e}"|\\b${e})\\s*:\\s*([^;]+);`).exec(events)?.[1].replace(/\s+/g, " ") ?? null])),
    manifest: apiOf(info, UPDATER.manifest),
  };
}

const deref = (scheme, node) => (node?.$ref ? { ...scheme.definitions[node.$ref.split("/").at(-1)], ...node } : node);

// Each option of electron-builder's configuration that package.json sets,
// with its type and default in the builder's own scheme; null when the
// scheme doesn't know it.
export function builderOf(scheme, config) {
  const out = {};
  const typeOf = (node) => {
    if (node.enum) return node.enum.map((v) => JSON.stringify(v)).join(" | ");
    if (node.anyOf) return [...new Set(node.anyOf.map((n) => typeOf(deref(scheme, n))))].join(" | ");
    if (node.type === "array") return `${typeOf(deref(scheme, node.items ?? {}))}[]`;
    return [node.type ?? "object"].flat().join(" | ");
  };
  const walk = (node, value, at) => {
    for (const [key, set] of Object.entries(value)) {
      const where = at ? `${at}.${key}` : key;
      const options = [node, ...(node.anyOf ?? []).map((n) => deref(scheme, n))];
      const found = deref(scheme, options.map((n) => n.properties?.[key]).find(Boolean));
      out[where] = found ? `${typeOf(found)}${found.default === undefined ? "" : ` = ${JSON.stringify(found.default)}`}` : null;
      const inside = found && set && typeof set === "object" && !Array.isArray(set) && (found.properties || found.anyOf);
      if (inside && key !== "extendInfo") walk(found, set, where);
    }
  };
  walk(scheme, config, "");
  return Object.fromEntries(Object.entries(out).sort(([a], [b]) => (a < b ? -1 : 1)));
}

export async function probe({ dir, versions, run }) {
  const want = ["electron", "electron-builder", "electron-updater"];
  fs.writeFileSync(path.join(dir, "package.json"), "{}");
  const npm = await run("npm", ["install", "--no-audit", "--no-fund", "--ignore-scripts", "--legacy-peer-deps", ...want.map((n) => `${n}@${versions[n] ?? "latest"}`)], { cwd: dir, timeout: 110e3 });
  if (npm.code !== 0) throw new Error(`npm install: ${npm.stderr.slice(-400)}`);
  const modules = path.join(dir, "node_modules");
  const read = (file) => fs.readFileSync(path.join(modules, file), "utf8");
  const config = JSON.parse(fs.readFileSync(new URL("../../package.json", import.meta.url), "utf8")).build;
  const files = {
    "contract/api.json": apiOf(read("electron/electron.d.ts")),
    "contract/builder.json": builderOf(JSON.parse(read("app-builder-lib/scheme.json")), config),
    "contract/updater.json": updaterOf(read),
  };
  // The programs themselves: this machine's, run as Node, and the Mac's,
  // whose Info.plist says the oldest macOS it opens on.
  const install = (env) => run(process.execPath, [path.join(modules, "electron", "install.js")], { cwd: dir, env, timeout: 100e3 });
  const notes = [];
  const runtime = { abi: read("electron/abi_version").trim() };
  await install({});
  const bin = path.join(modules, "electron", "dist", fs.existsSync(path.join(modules, "electron", "path.txt")) ? read("electron/path.txt") : "electron");
  const asked = await run(bin, ["-p", "JSON.stringify([process.versions.node, process.versions.chrome])"], { cwd: dir, env: { ELECTRON_RUN_AS_NODE: "1" }, timeout: 20e3 });
  if (asked.code === 0) [runtime.node, runtime.chrome] = JSON.parse(asked.stdout.trim());
  else notes.push(`Electron didn't run here: ${asked.stderr.slice(-200)}`);
  fs.rmSync(path.join(modules, "electron", "dist"), { recursive: true, force: true });
  fs.rmSync(path.join(modules, "electron", "path.txt"), { force: true });
  await install({ ELECTRON_INSTALL_PLATFORM: "darwin", ELECTRON_INSTALL_ARCH: "arm64" });
  const plist = path.join(modules, "electron", "dist", "Electron.app", "Contents", "Info.plist");
  if (fs.existsSync(plist)) runtime.macosMinimum = /<key>LSMinimumSystemVersion<\/key>\s*<string>([^<]+)</.exec(fs.readFileSync(plist, "utf8"))?.[1] ?? null;
  else notes.push("The Mac build of Electron couldn't be downloaded, so its oldest macOS wasn't read.");
  files["contract/runtime.json"] = runtime;
  return { files, notes };
}
