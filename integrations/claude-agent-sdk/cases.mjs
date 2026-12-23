// Transcripts of many shapes, for the Agent SDK and XenoNet's own reader to
// answer over. Each case is a few files under ~/.claude/projects: a line
// that's an object is written as JSON, text as it is, and { times, line }
// that many times.

const T0 = Date.parse("2026-12-01T09:00:00.000Z");
export const at = (s) => new Date(T0 + s * 1000).toISOString();
export const sid = (n) => `0190d3e0-0000-7000-8000-${String(n).padStart(12, "0")}`;
const FOLDER = "-w-atlas";

const say = (uuid, parentUuid, text, more = {}) => ({ type: "user", uuid, parentUuid, timestamp: at(+uuid.replace(/\D/g, "") || 0), message: { role: "user", content: text }, ...more });
const reply = (uuid, parentUuid, id, content, more = {}) => ({
  type: "assistant", uuid, parentUuid, timestamp: at(+uuid.replace(/\D/g, "") || 0),
  message: { id, role: "assistant", content: typeof content === "string" ? [{ type: "text", text: content }] : content }, ...more,
});
const call = (id) => ({ type: "tool_use", id, name: "Bash", input: {} });
const result = (uuid, parentUuid, tool, more = {}) => say(uuid, parentUuid, [{ type: "tool_result", tool_use_id: tool, content: "ok" }], more);
const queued = (uuid, parentUuid, prompt, more = {}, row = {}) => ({ type: "attachment", uuid, parentUuid, timestamp: at(+uuid.replace(/\D/g, "") || 0), attachment: { type: "queued_command", prompt, commandMode: "prompt", ...more }, ...row });
const spaced = (o) => JSON.stringify(o, null, 1).replace(/\n */g, " ");
const pad = (n) => ({ times: n, line: { type: "file-history-snapshot", messageId: "x".repeat(900) } });

// One session in one folder, with what's beside its transcript.
const one = (name, lines, beside = {}) => ({ name, sessions: [{ folder: FOLDER, lines, ...beside }] });

/** The shapes the contract keeps. */
export function shapes() {
  const typed = say("u1", null, "Add partial\nrefunds", { cwd: "/w/atlas", gitBranch: "main" });
  const typing = (name, content, more) => one(`first prompt: ${name}`, [say("u1", null, content, more)]);
  const cases = [
    // ---- the listing
    one("a session", [typed, reply("a2", "u1", "m1", "Done", { gitBranch: "refunds" })]),
    one("no prompt yet", [{ type: "file-history-snapshot" }, { type: "mode", mode: "default" }]),
    one("empty", []),
    one("a subagent's transcript", [say("u1", null, "Look", { isSidechain: true })]),
    typing("a command, then words", "<command-name>/init</command-name>"),
    typing("bash", "<bash-input> ls -la </bash-input>"),
    typing("markup", "<system-reminder>x</system-reminder>"),
    typing("a tag it isn't", "<Component> renders twice"),
    typing("interrupted", "[Request interrupted by user]"),
    typing("a paste", "see\n\n<pasted_content id=\"a1b2\">\nthe log\n</pasted_content id=\"a1b2\">\n\nwhy?"),
    typing("a paste that never closes", "see <pasted_content id=\"a1b2\">\nthe log"),
    typing("an empty paste", "<pasted_content id=\"a1b2\">\n</pasted_content id=\"a1b2\">\nwhat was that"),
    typing("long", "é".repeat(199) + "🙂"),
    typing("text blocks", [{ type: "text", text: " " }, { type: "text", text: "<ide_opened_file>a</ide_opened_file>" }, { type: "text", text: "Fix it" }]),
    typing("typed in VS Code", [{ type: "text", text: "<ide_opened_file>a</ide_opened_file>" }, { type: "text", text: "<div> is off" }], { entrypoint: "claude-vscode", origin: { kind: "human" } }),
    typing("an image", [{ type: "image", source: {} }]),
    typing("a document", [{ type: "document", source: {} }]),
    typing("another session's message", "<cross-session-message from=\"b\">\nCan you \"check\" this?\n</cross-session-message>"),
    one("an image in a later message", [say("u1", null, "<x>"), say("u2", "u1", [{ type: "image", source: {} }])]),
    one("an image, spaced", [spaced(say("u1", null, [{ type: "image", source: {} }]))]),
    one("a meta line first", [say("u1", null, "ctx", { isMeta: true }), say("u2", "u1", "sum", { isCompactSummary: true }), typed]),
    one("spaced JSON", [spaced(typed), spaced({ type: "custom-title", customTitle: "Spaced" }), spaced({ type: "tag", tag: "later" })]),
    one("named, then renamed", [typed, { type: "ai-title", aiTitle: "By Claude" }, { type: "custom-title", customTitle: "One" }, { type: "custom-title", customTitle: "Two" }]),
    one("named by Claude", [typed, { type: "ai-title", aiTitle: "By Claude" }, { type: "last-prompt", lastPrompt: "again" }]),
    one("a name taken away", [typed, { type: "custom-title", customTitle: "One" }, { type: "custom-title", customTitle: "" }], { sidecar: { customTitle: "Beside" } }),
    one("a name only quoted", [typed, reply("a2", "u1", "m1", [{ type: "tool_use", id: "t1", name: "Edit", input: { customTitle: "Not it", aiTitle: "Nor this", tag: "nor this", summary: "nor that", lastPrompt: "no", relocatedCwd: "/no" } }])]),
    one("a name in a message that isn't a title", [typed, { ...reply("a2", "u1", "m1", "Done"), customTitle: "Not a title line" }]),
    one("a name after a line cut short", [typed, "{\"type\":\"assistant\",\"mess{\"type\":\"custom-title\",\"customTitle\":\"Kept\"}"]),
    one("a name beside it", [typed], { sidecar: { customTitle: "  Zero\u200bwidth \u0007bell 👩\u200d💻 " } }),
    one("a tag taken off", [typed, { type: "tag", tag: "x" }, { type: "tag", tag: "" }]),
    one("last prompt", [typed, { type: "last-prompt", lastPrompt: "and the tests" }]),
    one("a summary", [typed, { type: "summary", summary: "Refunds in parts" }]),
    one("moved folder", [typed, { type: "relocated", relocatedCwd: "/w/ledger" }, { type: "relocated", relocatedCwd: 1 }]),
    one("moved folder, spaced", [typed, spaced({ type: "relocated", relocatedCwd: "/w/ledger" })]),
    one("written between two milliseconds", [typed], { mtime: 1000.0007 }),
    one("a long one", [typed, { type: "custom-title", customTitle: "Lost" }, pad(90), reply("a2", "u1", "m1", "Done", { gitBranch: "late" }), pad(60), { type: "last-prompt", lastPrompt: "at the end" }]),
    one("a long one named early", [typed, { type: "custom-title", customTitle: "Early" }, pad(160)]),
    one("archived", [typed], { archived: { archived: true, at: at(60) } }),
    one("archived, then prompted", [typed, say("u90", "u1", "One more thing")], { archived: { archived: true, at: at(60) } }),
    one("archived, then a subagent worked", [typed, say("u90", "u1", "Report", { origin: { kind: "task-notification" } }), result("u91", "u90", "t1")], { archived: { archived: true, at: at(60) } }),
    one("archived, then a prompt was queued", [typed, queued("q90", "u1", "One more thing")], { archived: { archived: true, at: at(60) } }),
    one("unarchived", [typed], { archived: { archived: false, at: at(60) } }),
    one("archived at no time", [typed], { archived: { archived: true, at: "today" } }),
    one("a voice call", [{ type: "system", subtype: "voice_call_talk", uuid: "s1", parentUuid: null, timestamp: at(1), content: "Can you hear me?", origin: { kind: "voice-call" } }, reply("a2", "s1", "m1", "Yes")]),
    { name: "one session in two folders", sessions: [{ folder: FOLDER, lines: [typed], mtime: 5 }, { folder: "-w-ledger", same: 0, lines: [say("u1", null, "The newer copy")], mtime: 9 }] },
    { name: "continued in another", sessions: [{ folder: FOLDER, lines: [typed, reply("a2", "u1", "m1", "Done"), { type: "continued-in", continuedInSessionId: "$1" }] }, { folder: FOLDER, lines: [say("u1", null, "Go on")] }] },
    { name: "continued in one that hasn't begun", sessions: [{ folder: FOLDER, lines: [typed, { type: "continued-in", continuedInSessionId: "$1" }] }, { folder: FOLDER, lines: [{ type: "mode" }] }] },
    { name: "continued, then resumed", sessions: [{ folder: FOLDER, lines: [typed, { type: "continued-in", continuedInSessionId: "$1" }, say("u3", "u1", "Back here")] }, { folder: FOLDER, lines: [say("u1", null, "Go on")] }] },
    // ---- its messages
    one("a rewound turn", [say("u1", null, "One"), reply("a2", "u1", "m1", "1"), say("u3", "a2", "Two"), reply("a4", "u3", "m2", "2"), say("u5", "a2", "Two, again"), reply("a6", "u5", "m3", "2!")]),
    one("a late result on a branch left", [say("u1", null, "Go"), reply("a2", "u1", "m1", [call("t1")], { madeBy: "model" }), say("u5", "u1", "Never mind"), reply("a6", "u5", "m2", "OK", { madeBy: "model" }), result("u9", "a2", "t1")]),
    one("calls made together", [say("u1", null, "Go"), reply("a2", "u1", "m1", [call("t1")]), reply("a3", "a2", "m1", [call("t2")]), result("u5", "a3", "t2"), result("u4", "a2", "t1"), reply("a6", "u5", "m2", "Done")]),
    one("a result that follows another entry", [say("u1", null, "Go"), reply("a2", "u1", "m1", [call("t1")]), reply("a3", "a2", "m2", "Next"), result("u4", "u1", "t1", { sourceToolAssistantUUID: "a2" })]),
    one("a subagent's lines among them", [say("u1", null, "Go"), reply("a2", "u1", "m1", [call("t1")]), say("s3", "a2", "Task", { isSidechain: true }), reply("s4", "s3", "m9", "sub", { isSidechain: true }), result("u5", "a2", "t1")]),
    one("only a subagent's lines", [say("s1", null, "Task", { isSidechain: true }), reply("s2", "s1", "m1", "sub", { isSidechain: true })]),
    one("meta and system lines", [say("u1", null, "Go"), say("u2", "u1", "ctx", { isMeta: true }), { type: "system", subtype: "informational", uuid: "s3", parentUuid: "u2", content: "x" }, say("u4", "s3", "From Slack", { isMeta: true, origin: { kind: "channel" } }), reply("a5", "u4", "m1", "Hi")]),
    one("an empty closing reply", [say("u1", null, "Go"), reply("a2", "u1", "m1", "Done"), reply("a3", "a2", "m2", "No response requested.", { closesQuietTurn: true })]),
    one("a loop", [say("u1", "a2", "Go"), reply("a2", "u1", "m1", "Done"), say("u3", "a2", "On")]),
    one("the same uuid twice", [say("u1", null, "Go"), say("u1", null, "Go again"), reply("a2", "u1", "m1", "Done")]),
    one("lines that aren't JSON", ["", "not json", "  " + JSON.stringify(say("u1", null, "Go")), "{\"type\":\"user\"", reply("a2", "u1", "m1", "Done")]),
    one("compacted", [say("u1", null, "One"), reply("a2", "u1", "m1", "1"), { type: "system", subtype: "compact_boundary", uuid: "s3", parentUuid: null, logicalParentUuid: "a2", timestamp: at(3), compactMetadata: { trigger: "auto" } }, say("u4", "s3", "So far…", { isCompactSummary: true }), say("u5", "u4", "Two"), reply("a6", "u5", "m2", "2")]),
    one("compacted, keeping messages", [say("u1", null, "One"), reply("a2", "u1", "m1", "1"), say("u3", "a2", "Two"), { type: "system", subtype: "compact_boundary", uuid: "s4", parentUuid: null, timestamp: at(4), compactMetadata: { preservedMessages: { anchorUuid: "u5", uuids: ["a2", "u3"] } } }, say("u5", "s4", "So far…", { isCompactSummary: true }), say("u6", "u5", "Three"), reply("a7", "u6", "m2", "3")]),
    // Over 5 MiB, the SDK reads only what the last compaction kept.
    one("compacted, in a long transcript", [say("u1", null, "One"), reply("a2", "u1", "m1", "1"), pad(6000), { type: "system", subtype: "compact_boundary", uuid: "s3", parentUuid: null, logicalParentUuid: "a2", timestamp: at(3), compactMetadata: { trigger: "auto" } }, say("u4", "s3", "So far…", { isCompactSummary: true }), say("u5", "u4", "Two"), reply("a6", "u5", "m2", "2")]),
    one("compacted, keeping messages, in a long transcript", [say("u1", null, "One"), reply("a2", "u1", "m1", "1"), pad(6000), say("u3", "a2", "Two"), { type: "system", subtype: "compact_boundary", uuid: "s4", parentUuid: null, timestamp: at(4), compactMetadata: { preservedMessages: { anchorUuid: "u5", uuids: ["a2", "u3"] } } }, say("u5", "s4", "So far…", { isCompactSummary: true }), say("u6", "u5", "Three"), reply("a7", "u6", "m2", "3")]),
    one("compacted, keeping a segment", [say("u1", null, "One"), reply("a2", "u1", "m1", "1"), say("u3", "a2", "Two"), { type: "system", subtype: "compact_boundary", uuid: "s4", parentUuid: null, timestamp: at(4), compactMetadata: { preservedSegment: { headUuid: "a2", anchorUuid: "u5", tailUuid: "u3" } } }, say("u5", "s4", "So far…", { isCompactSummary: true }), say("u6", "u5", "Three"), reply("a7", "u6", "m2", "3")]),
    one("compacted, keeping a result that followed nothing", [say("u1", null, "One"), result("u2", null, "t1"), { type: "system", subtype: "compact_boundary", uuid: "s3", parentUuid: null, timestamp: at(3), compactMetadata: { preservedSegment: { headUuid: "u2", anchorUuid: "q4", tailUuid: "u2" } } }, queued("q4", "u1", "And this")]),
    one("compacted, keeping what isn't there", [say("u1", null, "One"), { type: "system", subtype: "compact_boundary", uuid: "s4", parentUuid: null, timestamp: at(4), compactMetadata: { preservedMessages: { anchorUuid: "u5", uuids: ["gone"] } } }, say("u5", "s4", "So far…"), reply("a7", "u5", "m2", "3")]),
    one("a prompt typed during a turn", [say("u1", null, "Go"), reply("a2", "u1", "m1", [call("t1")]), result("u3", "a2", "t1"), queued("q4", "u3", "And the docs", { source_uuid: "u99" }), reply("a5", "q4", "m2", "Done")]),
    one("a queued prompt no reply took up", [say("u1", null, "Go"), reply("a2", "u1", "m1", "Done"), queued("q3", "a2", "Later"), say("u4", "q3", "Now")]),
    one("a queued prompt at the end", [say("u1", null, "Go"), reply("a2", "u1", "m1", "Done"), queued("q3", "a2", "Later")]),
    one("queued prompts of other kinds", [
      say("u1", null, "Go"), queued("q2", "u1", "meta", { isMeta: true }), queued("q3", "q2", "from a peer", { isMeta: true, origin: { kind: "peer" } }),
      queued("q4", "q3", "a task ended", { commandMode: "task-notification" }), queued("q5", "q4", "from a mod", { origin: { kind: "plugin", name: "tidy" } }),
      queued("q6", "q5", "elsewhere", { forwardedIntent: { lineage: "x" } }), queued("q7", "q6", { not: "text" }), reply("a8", "q7", "m1", "Done"),
    ]),
    one("a queued prompt's delivery", [
      say("u1", null, "Go"), queued("q2", "u1", "Twice", { source_uuid: "u99" }), reply("a3", "q2", "m1", "1"), queued("q4", "a3", "Twice", { source_uuid: "u99" }), reply("a5", "q4", "m2", "2"),
      { type: "queue-operation", operation: "remove", reason: "absorbed_mid_turn", commandUuid: "u99" },
    ]),
    one("a queued prompt's delivery by id", [
      say("u1", null, "Go"), queued("q2", "u1", "Held", { delivery_id: "d1" }), say("u3", "q2", "Next"), reply("a4", "u3", "m2", "2"),
      { type: "queue-operation", operation: "remove", reason: "absorbed_mid_turn", deliveryId: "d1" },
    ]),
    one("a local command's records", [
      say("u1", null, "Go"), queued("q2", "u1", "Held"), say("u3", "q2", "<local-command-caveat>c</local-command-caveat>", { isMeta: true }), say("u4", "u3", "<command-name>/cost</command-name>"),
      say("u5", "u4", "<local-command-stdout>$1</local-command-stdout>"), reply("a6", "u5", "m1", "Done"),
    ]),
    one("a prompt queued in a voice call", [say("u1", null, "Go"), { type: "system", subtype: "voice_call_talk", uuid: "s2", parentUuid: "u1", timestamp: at(2), content: "Wait", origin: { kind: "voice-call" }, fold: { command: { source_uuid: "u98" } } }, reply("a3", "s2", "m1", "Yes?")]),
  ];
  return numbered(cases);
}

// Each session's id, by its place, and "$n" in a line for the case's nth.
export function numbered(cases) {
  let n = 0;
  return cases.map((c) => {
    const ids = [];
    for (const s of c.sessions) ids.push(s.same === undefined ? sid(++n) : ids[s.same]);
    const sessions = c.sessions.map(({ same, ...s }, i) => ({ id: ids[i], mtime: 1000 + i, ...s, lines: s.lines.map((l) => (l.continuedInSessionId ? { ...l, continuedInSessionId: ids[+l.continuedInSessionId.slice(1)] } : l)) }));
    return { name: c.name, sessions };
  });
}

/** `count` transcripts made up by a seed, for a wider check by hand. */
export function madeUp(count, seed) {
  let x = seed >>> 0 || 1;
  const roll = (n) => { x ^= x << 13; x >>>= 0; x ^= x >>> 17; x ^= x << 5; x >>>= 0; return x % n; };
  const pick = (a) => a[roll(a.length)];
  const some = (p, o) => (roll(100) < p ? o : {});
  const texts = ["Go", "Fix <b>", "<x>", "<command-name>/a</command-name>", "<command-name></command-name>", "<command-message>a</command-message>", " \n ", "<bash-input>ls</bash-input>", "[Request interrupted by user]", "[Request interrupted by user for tool use]",
    "<local-command-caveat>c", "<local-command-stdout>o", "<local-command-stderr>e", "a\u200bb", "<pasted_content id=\"12ab\">\nx\n</pasted_content id=\"12ab\">\n\n\nafter", "é🙂".repeat(120), "<cross-session-message a=\"1\">\nhey\n</cross-session-message>", "say \"customTitle\":\"q\" now", "No response requested."];
  const cases = [];
  for (let k = 0; k < count; k++) {
    const lines = [];
    const n = 1 + roll(k % 4 === 0 ? 40 : 14);
    const ids = [];
    const tools = [];
    for (let i = 0; i < n; i++) {
      const uuid = roll(25) === 0 && ids.length ? pick(ids) : `e${i}`;
      const parentUuid = !ids.length || roll(20) === 0 ? null : roll(4) ? ids.at(-1) : roll(12) ? pick(ids) : `e${roll(n + 2)}`;
      const base = { uuid, parentUuid, timestamp: roll(15) ? at(i + (roll(6) ? 0 : roll(20) - 10)) : undefined, ...some(8, { isSidechain: true, agentId: pick(["x", "y"]) }), ...some(3, { teamName: "t" }), ...some(8, { isMeta: true }), ...some(10, { gitBranch: pick(["main", "fix", ""]) }), ...some(10, { cwd: pick(["/w/a", "/w/b"]) }), ...some(4, { entrypoint: "claude-vscode" }), ...some(6, { origin: { kind: pick(["human", "channel", "peer", "task-notification", "voice-call"]) } }), ...some(5, { promptSource: "typed" }), ...some(4, { rowSource: "harness" }) };
      const kind = roll(100);
      let e;
      if (kind < 28) e = { type: "user", ...base, message: { role: "user", content: roll(3) ? pick(texts) : [{ type: "text", text: pick(texts) }, ...(roll(3) ? [] : [{ type: "image" }])] }, ...some(4, { isCompactSummary: true }), ...some(4, { wakeupText: "w" }) };
      else if (kind < 45 && tools.length) e = { type: "user", ...base, isMeta: undefined, message: { role: "user", content: [{ type: "tool_result", tool_use_id: pick(tools), content: pick(["ok", texts[8]]), ...some(20, { is_error: true }) }, ...(roll(6) ? [] : [{ type: "tool_result", tool_use_id: pick(tools), content: "2" }])] }, ...some(40, { sourceToolAssistantUUID: roll(2) ? parentUuid ?? undefined : ids.length ? pick(ids) : undefined }) };
      else if (kind < 72) {
        const t = `t${roll(12)}`;
        const calls = roll(2) === 0;
        if (calls) tools.push(t);
        e = { type: "assistant", ...base, message: { ...(roll(12) ? { id: `m${roll(Math.max(2, Math.floor(n / 3)))}` } : {}), role: "assistant", content: calls ? [{ type: "text", text: "run" }, call(t)] : roll(8) ? [{ type: "text", text: pick(["Done", "", "No response requested."]) }] : "text" }, ...some(50, { madeBy: "model" }), ...some(6, { closesQuietTurn: true }) };
      } else if (kind < 82) e = queued(uuid, parentUuid, roll(8) ? pick(texts) : [{ type: "text", text: "b" }], { ...some(40, { source_uuid: pick(["c1", "c2", uuid, "e1"]) }), ...some(25, { delivery_id: pick(["d1", "d2"]) }), ...some(15, { isMeta: true }), ...some(25, { origin: { kind: pick(["human", "channel", "plugin"]), ...some(50, { name: pick(["tidy", "bad name!"]) }), ...some(20, { asUser: true }) } }), ...some(10, { commandMode: "task-notification" }) }, base);
      else if (kind < 85) e = { type: "queue-operation", operation: "remove", reason: "absorbed_mid_turn", ...(roll(2) ? { commandUuid: pick(["c1", "c2"]) } : { deliveryId: pick(["d1", "d2"]) }) };
      else if (kind < 88) e = { type: "system", ...base, subtype: "compact_boundary", parentUuid: roll(3) ? null : parentUuid, compactMetadata: pick([undefined, {}, { preservedMessages: { anchorUuid: `e${i + 1}`, uuids: ids.slice(-1 - roll(3)) } }, { preservedSegment: { headUuid: ids.at(-2), anchorUuid: `e${i + 1}`, tailUuid: ids.at(-1) } }, { preservedMessages: { anchorUuid: uuid, uuids: roll(2) ? [] : ["gone"] } }].filter((m) => !m?.preservedSegment || ids.length > 1)) };
      else if (kind < 91) e = { type: "system", ...base, subtype: pick(["turn_duration", "subagent_file_changes", "informational"]) };
      else if (kind < 93) e = { type: "progress", ...base };
      else if (kind < 94) e = { type: "attachment", ...base, attachment: { type: pick(["fork_briefing", "file"]) } };
      else if (kind < 95) e = { type: "system", subtype: "voice_call_talk", ...base, content: "hello", origin: { kind: pick(["voice-call", "human"]) }, ...some(40, { fold: { command: { source_uuid: "c1" } } }) };
      else e = pick([{ type: "custom-title", customTitle: pick(["A", "", "B"]) }, { type: "ai-title", aiTitle: "C" }, { type: "tag", tag: pick(["x", ""]) }, { type: "last-prompt", lastPrompt: pick(["lp", ""]) }, { type: "summary", summary: "sum" }, { type: "relocated", relocatedCwd: "/w/c" }]);
      if (typeof e.uuid === "string") ids.push(e.uuid);
      const how = roll(40);
      if (how === 0) lines.push(spaced(e));
      else if (how === 1) lines.push(JSON.stringify(e).slice(0, 5 + roll(60)) + (roll(2) ? JSON.stringify({ type: "custom-title", customTitle: "Cut" }) : ""));
      else if (how === 2 && k % 5 === 0) lines.push(pad(roll(150)), e);
      else lines.push(e);
    }
    cases.push(one(`made up ${seed}/${k}`, lines, { mtime: roll(50) + roll(1000) / 1000 + pick([0, 0.0003, 0.0007]), ...some(10, { sidecar: { customTitle: pick(["S", "", " a\u0000\u200d b "]) } }), ...some(25, { archived: { archived: roll(4) > 0, at: at(roll(40) - 5) } }) }));
  }
  return numbered(cases);
}
