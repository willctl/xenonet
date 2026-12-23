// The official JavaScript SDK's client against XenoNet's door: every call
// an A2A client makes, a JSON line for each. client.py is the same on the
// Python SDK.
//
//   A2A_JS=<folder with node_modules> A2A_TOKEN=… client.mjs <base url>
import { createRequire } from 'node:module';
import { join } from 'node:path';

const from = createRequire(join(process.env.A2A_JS, 'package.json'));
const sdk = from('@a2a-js/sdk');
const { ClientFactory, ClientFactoryOptions, DefaultAgentCardResolver, JsonRpcTransportFactory } = from('@a2a-js/sdk/client');

const [base] = process.argv.slice(2);
const token = process.env.A2A_TOKEN || '';
const state = sdk.taskStateToJSON;
const say = (name, what) => console.log(JSON.stringify({ case: name, ...what }));
const words = (parts) => (parts ?? []).map((p) => p.content?.value ?? '').join('');

let sent = 0;
function ask(text, { target, context, part, now = false, ...configuration } = {}) {
  sent += 1;
  const message = { messageId: `js-${sent}`, role: 'ROLE_USER', contextId: context, parts: [part ?? { text }] };
  if (target) message.metadata = { target };
  return sdk.SendMessageRequest.fromJSON({ message, configuration: { acceptedOutputModes: ['text/plain'], returnImmediately: now, ...configuration } });
}

const kinds = { task: 'task', message: 'message', statusUpdate: 'status_update', artifactUpdate: 'artifact_update' };
function shown({ $case, value }) {
  if ($case === 'message') return ['message', words(value.parts)];
  if ($case === 'artifactUpdate') return ['artifact_update', words(value.artifact?.parts)];
  return [kinds[$case], state(value.status.state), words(value.status.message?.parts)];
}

async function run(name, what) {
  try {
    say(name, await what());
  } catch (e) {
    say(name, { error: e.name === 'Error' ? e.constructor.name : e.name, code: e.code ?? null, message: String(e.message).slice(0, 200) });
  }
}

function as(bearer) {
  const fetchImpl = (url, init = {}) => fetch(url, { ...init, headers: { ...init.headers, Authorization: `Bearer ${bearer}` } });
  return new ClientFactory(
    ClientFactoryOptions.createFrom(ClientFactoryOptions.default, {
      transports: [new JsonRpcTransportFactory({ fetchImpl })],
      cardResolver: new DefaultAgentCardResolver({ fetchImpl }),
    }),
  );
}

const client = await as(token).createFromUrl(base);
const card = await client.getAgentCard();
say('card', { name: card.name, url: card.supportedInterfaces[0].url, scheme: card.securitySchemes.gateway?.scheme?.value?.scheme });

const kept = {};
async function events(stream) {
  const out = [];
  for await (const e of stream) {
    out.push(shown(e.payload));
    if (e.payload.$case === 'task') Object.assign(kept, { task: e.payload.value.id, context: e.payload.value.contextId });
  }
  return { events: out };
}
// SendMessage answers a task or a message, as one event.
const send = (request) =>
  events(
    (async function* () {
      const value = await client.sendMessage(request);
      yield { payload: { $case: 'messageId' in value ? 'message' : 'task', value } };
    })(),
  );

await run('send', () => send(ask('Is the build green?', { target: 'claude:x' })));
const done = { ...kept };
await run('get', async () => {
  const t = await client.getTask({ tenant: '', id: done.task, historyLength: 1 });
  return { state: state(t.status.state), history: t.history.length, artifacts: t.artifacts.length };
});
await run('send on in the context', () => send(ask('And the tests?', { context: done.context })));
await run('send out of scope', () => send(ask('hi', { target: 'claude:elsewhere' })));
await run('stream', () => events(client.sendMessageStream(ask('Is the build green?', { target: 'claude:x' }))));
await run('stream a file', () => events(client.sendMessageStream(ask('', { target: 'claude:x', part: { url: 'https://example.com/a.pdf' } }))));
await run('send at once', () => send(ask('Take your time', { target: 'claude:slow', now: true })));
await run('subscribe', () => events(client.resubscribeTask({ tenant: '', id: kept.task })));
await run('subscribe once over', () => events(client.resubscribeTask({ tenant: '', id: kept.task })));
await run('send to cancel', () => send(ask('Never mind', { target: 'claude:never', now: true })));
const cancel = async () => ({ state: state((await client.cancelTask({ tenant: '', id: kept.task, metadata: undefined })).status.state) });
await run('cancel', cancel);
await run('cancel again', cancel);
await run('list', async () => {
  const r = await client.listTasks(sdk.ListTasksRequest.fromJSON({ pageSize: 2 }));
  const n = await client.listTasks(sdk.ListTasksRequest.fromJSON({ pageSize: 2, pageToken: r.nextPageToken, status: 'TASK_STATE_COMPLETED' }));
  return { tasks: r.tasks.length, total: r.totalSize, next: Boolean(r.nextPageToken), then: n.tasks.length };
});
await run('get no such task', async () => ({ state: state((await client.getTask({ tenant: '', id: 'nope' })).status.state) }));
const push = { taskId: kept.task, url: 'https://example.com/hook' };
await run('push config', async () => ({ id: (await client.createTaskPushNotificationConfig(sdk.TaskPushNotificationConfig.fromJSON(push))).id }));
await run('send with a push config', () => send(ask('hi', { target: 'claude:x', taskPushNotificationConfig: push })));
await run('extended card', async () => ({ name: (await client.getAgentCard()).name }));
const wrong = await as('xenonet_gateway_nope').createFromUrl(base);
await run('wrong token', () => events(wrong.sendMessageStream(ask('hi', { target: 'claude:x' }))));
