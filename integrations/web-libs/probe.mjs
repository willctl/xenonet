// What the page and the release scripts depend on in their JavaScript
// libraries: the names they import, and the parts of three.js, the force
// graph and xterm.js they reach into. test/web-libs-contract.test.js reads
// the installed packages with the same functions.
import fs from "node:fs";
import path from "node:path";
import { members } from "../electron/probe.mjs";

const THREE = ["ACESFilmicToneMapping", "AdditiveBlending", "BackSide", "BoxGeometry", "BufferAttribute", "BufferGeometry", "CanvasTexture", "CircleGeometry", "Color", "ConeGeometry", "Curve", "CylinderGeometry", "DodecahedronGeometry", "DoubleSide", "EdgesGeometry", "Euler", "Float32BufferAttribute", "FogExp2", "Group", "HalfFloatType", "IcosahedronGeometry", "LineBasicMaterial", "LineSegments", "Mesh", "MeshBasicMaterial", "NormalBlending", "OctahedronGeometry", "PerspectiveCamera", "Plane", "PlaneGeometry", "Points", "PointsMaterial", "PolarGridHelper", "Raycaster", "RingGeometry", "SRGBColorSpace", "ShaderMaterial", "Sphere", "SphereGeometry", "Sprite", "SpriteMaterial", "TetrahedronGeometry", "Timer", "TorusGeometry", "TubeGeometry", "Vector2", "Vector3", "WebGLRenderTarget"];

export const USES = {
  three: THREE,
  imports: {
    "three/addons/lines/Line2.js": ["Line2"],
    "three/addons/lines/LineGeometry.js": ["LineGeometry"],
    "three/addons/lines/LineMaterial.js": ["LineMaterial"],
    "three/addons/lines/LineSegments2.js": ["LineSegments2"],
    "three/addons/lines/LineSegmentsGeometry.js": ["LineSegmentsGeometry"],
    "three/addons/postprocessing/OutputPass.js": ["OutputPass"],
    "three/addons/postprocessing/ShaderPass.js": ["ShaderPass"],
    "three/addons/postprocessing/UnrealBloomPass.js": ["UnrealBloomPass"],
    "3d-force-graph": ["default"],
    "three-spritetext": ["default"],
    "js-yaml": ["dump", "load"],
    tar: ["c"],
    vite: ["createServer", "defineConfig", "searchForWorkspaceRoot"],
  },
  // The force graph's own frame (_animationCycle) isn't in its types.
  forceGraph: ["_animationCycle", "backgroundColor", "camera", "cameraPosition", "controls", "cooldownTime", "d3Force", "d3ReheatSimulation", "d3VelocityDecay", "dagLevelDistance", "dagMode", "dagNodeFilter", "enableNodeDrag", "graphData", "height", "linkDirectionalParticles", "linkPositionUpdate", "linkThreeObject", "linkThreeObjectExtend", "linkVisibility", "nodeLabel", "nodeThreeObject", "nodeThreeObjectExtend", "nodeVisibility", "onDagError", "onEngineStop", "onEngineTick", "onNodeClick", "onNodeHover", "pauseAnimation", "postProcessingComposer", "renderer", "scene", "showNavInfo", "warmupTicks", "width"],
  xterm: {
    Terminal: ["attachCustomKeyEventHandler", "buffer", "clearSelection", "cols", "dispose", "focus", "getSelection", "hasSelection", "loadAddon", "onData", "onTitleChange", "open", "options", "parser", "paste", "reset", "rows", "selectAll", "unicode", "write"],
    IParser: ["registerOscHandler"],
    ITerminalOptions: ["allowProposedApi", "cursorBlink", "cursorInactiveStyle", "cursorStyle", "fontFamily", "fontSize", "letterSpacing", "lineHeight", "macOptionClickForcesSelection", "macOptionIsMeta", "minimumContrastRatio", "rescaleOverlappingGlyphs", "scrollback", "smoothScrollDuration", "theme"],
  },
  addons: { "addon-fit": ["FitAddon"], "addon-image": ["ImageAddon"], "addon-search": ["SearchAddon"], "addon-unicode11": ["Unicode11Addon"], "addon-web-links": ["WebLinksAddon"], "addon-webgl": ["WebglAddon"] },
  // The stylesheets, and the family and weights each one brings.
  styles: ["@fontsource/chakra-petch/400.css", "@fontsource/chakra-petch/500.css", "@fontsource/chakra-petch/600.css", "@fontsource/jetbrains-mono/400.css", "@fontsource/jetbrains-mono/500.css", "@xterm/xterm/css/xterm.css"],
};

// Runs in the folder the packages are installed in, in a process of its own:
// the force graph looks for a window as it loads.
const READ = `
globalThis.window = {};
const uses = JSON.parse(process.argv[1]);
const THREE = await import("three");
const kind = (v) => (typeof v === "function" ? (/^class\\b/.test(Function.prototype.toString.call(v)) ? "class" : "function") : JSON.stringify(v) ?? null);
const out = { three: Object.fromEntries(uses.three.map((n) => [n, n in THREE ? kind(THREE[n]) : null])), imports: {} };
for (const [from, names] of Object.entries(uses.imports)) {
  const module = await import(from);
  out.imports[from] = Object.fromEntries(names.map((n) => [n, n in module ? "exported" : null]));
}
// What src/fx.js reads of the bloom pass and the output pass, to draw the
// lens, the bloom and the output in one pass.
const { UnrealBloomPass } = await import("three/addons/postprocessing/UnrealBloomPass.js");
const { OutputPass } = await import("three/addons/postprocessing/OutputPass.js");
const bloom = new UnrealBloomPass(new THREE.Vector2(4, 4), 1, 1, 1);
const output = new OutputPass();
out.passes = {
  "bloom._fsQuad.render": typeof bloom._fsQuad?.render,
  "bloom.blendMaterial": { additive: bloom.blendMaterial?.blending === THREE.AdditiveBlending, premultipliedAlpha: bloom.blendMaterial?.premultipliedAlpha ?? null },
  "bloom.copyUniforms.opacity": typeof bloom.copyUniforms?.opacity?.value,
  "bloom.renderTargetsHorizontal[0]": bloom.renderTargetsHorizontal?.[0]?.isRenderTarget === true,
  "output reads the frame once": output.material.fragmentShader.split("gl_FragColor = texture2D( tDiffuse, vUv );").length === 2,
  "output varying": output.material.fragmentShader.includes("varying vec2 vUv;"),
};
const { default: ForceGraph } = await import("three-forcegraph");
const graph = new ForceGraph();
out.layout = { isObject3D: graph instanceof THREE.Object3D, resetCountdown: typeof graph.resetCountdown, tickFrame: typeof graph.tickFrame };
process.stdout.write(JSON.stringify(out));
`;

// `dir`: the folder with node_modules. `run`: as in the probes.
export async function read({ dir, run }) {
  const file = (name) => fs.readFileSync(path.join(dir, "node_modules", name), "utf8");
  const asked = await run(process.execPath, ["--input-type=module", "-e", READ, JSON.stringify(USES)], { cwd: dir, timeout: 60e3 });
  if (asked.code !== 0) throw new Error(`the libraries didn't load: ${asked.stderr.slice(-600)}`);
  const page = JSON.parse(asked.stdout);
  // The force graph hands most of its settings on to these two.
  const types = ["3d-force-graph", "three-forcegraph"].map((n) => file(`${n}/dist/${n}.d.ts`)).join("\n");
  const code = file("3d-force-graph/dist/3d-force-graph.mjs");
  page.forceGraph = Object.fromEntries(USES.forceGraph.map((m) => [m, new RegExp(`^\\s*${m}\\(`, "m").test(types) ? "typed" : new RegExp(`^\\s*${m}\\(`, "m").test(code) ? "untyped" : null]));
  const terminal = file("@xterm/xterm/typings/xterm.d.ts");
  const xterm = {};
  for (const [name, uses] of Object.entries(USES.xterm)) {
    const all = members(terminal, name) ?? [];
    xterm[name] = Object.fromEntries(uses.map((u) => {
      const m = all.find((x) => x.name === u);
      return [u, !m ? null : m.deprecated ? `deprecated: ${m.text}` : m.text];
    }));
  }
  for (const [name, classes] of Object.entries(USES.addons)) {
    const types = file(`@xterm/${name}/typings/${name}.d.ts`);
    for (const c of classes) xterm[c] = members(types, c)?.some((m) => m.name === "activate") ? "addon" : null;
  }
  const styles = Object.fromEntries(USES.styles.map((s) => {
    const css = file(s);
    return [s, /font-family:\s*'([^']+)'/.test(css) ? `${/font-family:\s*'([^']+)'/.exec(css)[1]} ${/font-weight:\s*(\d+)/.exec(css)[1]}` : "present"];
  }));
  return { "contract/map.json": page, "contract/terminal.json": xterm, "contract/styles.json": styles };
}

export async function probe({ dir, versions, run }) {
  fs.writeFileSync(path.join(dir, "package.json"), "{}");
  const want = Object.entries(versions).map(([name, version]) => `${name}@${version}`);
  const npm = await run("npm", ["install", "--no-audit", "--no-fund", "--ignore-scripts", ...want], { cwd: dir, timeout: 110e3 });
  if (npm.code !== 0) throw new Error(`npm install: ${npm.stderr.slice(-400)}`);
  return { files: await read({ dir, run }), notes: [] };
}
