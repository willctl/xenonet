// What the Agent SDK answers over the transcripts in its home: run on its
// own, with that home. Usage: answers.mjs <the SDK's sdk.mjs> <a file of ids>
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const [, , sdk, ids] = process.argv;
const { listSessions, getSessionMessages } = await import(pathToFileURL(sdk).href);
const messages = {};
for (const id of JSON.parse(readFileSync(ids, "utf8"))) messages[id] = await getSessionMessages(id);
process.stdout.write(JSON.stringify({ listing: await listSessions(), messages }));
