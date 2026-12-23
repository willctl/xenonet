// An agent on the official JavaScript SDK (@a2a-js/sdk), for XenoNet's
// client to call. It does what the words it's sent say, as agent.py does on
// the Python SDK, so the two are compared line by line.
//
//   A2A_JS=<folder with node_modules> agent.mjs <port> [<cert.pem> <key.pem>]
import { readFileSync } from 'node:fs';
import http from 'node:http';
import https from 'node:https';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import { randomUUID } from 'node:crypto';

const from = createRequire(join(process.env.A2A_JS, 'package.json'));
const { AgentCard, Artifact, Message, Task, TaskStatus } = from('@a2a-js/sdk');
const { AgentEvent, DefaultRequestHandler, InMemoryTaskStore } = from('@a2a-js/sdk/server');
const { agentCardHandler, jsonRpcHandler, UserBuilder } = from('@a2a-js/sdk/server/express');
const express = from('express');

const [port, cert, key] = process.argv.slice(2);
const token = process.env.A2A_TOKEN || '';
const base = `${cert ? 'https' : 'http'}://localhost:${port}`;

const card = AgentCard.fromJSON({
  name: 'Scout',
  description: "Answers by what it's asked",
  version: '1.0.0',
  // It speaks 0.3 too, at the same address, as an agent that moved to 1.0
  // does: a caller gets 1.0, and 1.0's card, only by asking for it.
  supportedInterfaces: ['0.3', '1.0'].map((protocolVersion) => ({ url: `${base}/rpc`, protocolBinding: 'JSONRPC', protocolVersion })),
  capabilities: { streaming: true, pushNotifications: false },
  defaultInputModes: ['text/plain'],
  defaultOutputModes: ['text/plain'],
  // No tags: ProtoJSON leaves an empty list out.
  skills: [{ id: 'scout', name: 'Scout', description: 'Scouts' }],
  securitySchemes: {
    key: { httpAuthSecurityScheme: { scheme: 'Bearer' } },
    old: { oauth2SecurityScheme: { flows: { implicit: { authorizationUrl: `${base}/authorize` } } } },
  },
  securityRequirements: [{ schemes: { key: {} } }],
});

const parts = (...words) => words.map((text) => ({ text }));
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

class Scout {
  waiting = new Map();

  async execute(context, bus) {
    const { taskId, contextId } = context;
    const words = context.userMessage.parts.map((p) => (p.content?.$case === 'text' ? p.content.value : '')).join('\n');
    const note = (w) => ({ messageId: randomUUID(), role: 'ROLE_AGENT', taskId, contextId, parts: parts(w) });
    const status = (state, message) =>
      bus.publish(
        AgentEvent.statusUpdate({
          taskId,
          contextId,
          status: TaskStatus.fromJSON({ state: `TASK_STATE_${state}`, message, timestamp: new Date().toISOString() }),
          metadata: undefined,
        }),
      );
    const artifact = (list, append = false, lastChunk = true) =>
      bus.publish(
        AgentEvent.artifactUpdate({ taskId, contextId, artifact: Artifact.fromJSON({ artifactId: 'a1', parts: list }), append, lastChunk, metadata: undefined }),
      );
    if (words === 'message') {
      bus.publish(AgentEvent.message(Message.fromJSON({ messageId: randomUUID(), role: 'ROLE_AGENT', contextId, parts: parts('just words') })));
      return bus.finished();
    }
    // A stream begins with its task, one that goes on included.
    if (context.task) bus.publish(AgentEvent.task(context.task));
    else {
      const task = Task.fromJSON({ id: taskId, contextId, status: { state: 'TASK_STATE_SUBMITTED' } });
      task.history = [context.userMessage];
      bus.publish(AgentEvent.task(task));
    }
    if (context.task && words === 'main') {
      artifact(parts('on main'));
      status('COMPLETED');
      return bus.finished();
    }
    status('WORKING', note('reading'));
    if (words === 'hello') {
      artifact(parts('the answer'));
      status('COMPLETED');
    } else if (words === 'chunks') {
      artifact(parts('The report'), false, false);
      artifact(parts(' is whole.'), true, false);
      // The last chunk only says it's the last.
      artifact([], true, true);
      status('COMPLETED', note('Done'));
    } else if (words === 'bare') {
      // A status whose message has a role and nothing else.
      status('WORKING', { role: 'ROLE_AGENT' });
      artifact([{}, { text: 'still here' }]);
      status('COMPLETED');
    } else if (words === 'more') {
      status('INPUT_REQUIRED', note('Which branch?'));
    } else if (words === 'sign in') {
      status('AUTH_REQUIRED', note('Sign in at example.com'));
    } else if (words === 'fail') {
      status('FAILED', note('it broke'));
    } else if (words === 'reject') {
      status('REJECTED', note('not that'));
    } else if (words === 'later') {
      await sleep(2000);
      artifact(parts('in the end'));
      status('COMPLETED');
    } else if (words === 'slow') {
      const canceled = await Promise.race([new Promise((done) => this.waiting.set(taskId, () => done(true))), sleep(60000)]);
      if (canceled) status('CANCELED');
    }
    bus.finished();
  }

  async cancelTask(taskId) {
    this.waiting.get(taskId)?.();
  }
}

const requestHandler = new DefaultRequestHandler(card, new InMemoryTaskStore(), new Scout());
const app = express();
app.use('/.well-known/agent-card.json', agentCardHandler({ agentCardProvider: requestHandler, legacyCompat: { enabled: true } }));
app.use('/rpc', (req, res, next) => {
  if (token && req.headers.authorization !== `Bearer ${token}`) return res.status(401).json({ error: 'no' });
  next();
});
app.use('/rpc', jsonRpcHandler({ requestHandler, userBuilder: UserBuilder.noAuthentication, legacyCompat: { enabled: true } }));
const server = cert ? https.createServer({ cert: readFileSync(cert), key: readFileSync(key) }, app) : http.createServer(app);
server.listen(Number(port), '127.0.0.1');
