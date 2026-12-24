// What the JavaScript SDK says A2A 1.0 is, as far as it exports it
// (probe.mjs).
import { createRequire } from 'node:module';
import { join } from 'node:path';

const from = createRequire(join(process.env.A2A_JS, 'package.json'));
const sdk = from('@a2a-js/sdk');
const names = (e) => Object.keys(e).filter((k) => Number.isNaN(Number(k)) && k !== 'UNRECOGNIZED').sort();
console.log(
  JSON.stringify({
    version: sdk.A2A_PROTOCOL_VERSION,
    versionHeader: sdk.A2A_VERSION_HEADER,
    cardPath: `/${sdk.AGENT_CARD_PATH}`.replace('//', '/'),
    taskStates: names(sdk.TaskState),
    roles: names(sdk.Role),
  }),
);
