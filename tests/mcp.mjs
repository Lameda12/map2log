// Checks the MCP server over stdio (newline-delimited JSON-RPC). It creates no reports.
//   node tests/mcp.mjs target/release/map2log mcp --reports "$(mktemp -d)/reports.jsonl"
import { after, test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';

const [command, ...args] = process.argv.slice(2);
if (!command) {
  console.error('usage: node tests/mcp.mjs <server command> [args...]');
  process.exit(2);
}

const server = spawn(command, args, { stdio: ['pipe', 'pipe', 'inherit'] });
const exited = new Promise((resolve) => {
  server.once('exit', (code, signal) => resolve(`exit code ${code}, signal ${signal}`));
  server.once('error', (e) => resolve(e.message));
});
server.stdin.on('error', () => {}); // a dead server is reported by the read that follows
after(() => server.kill());

const lines = createInterface({ input: server.stdout })[Symbol.asyncIterator]();

function within(ms, promise, what) {
  let timer;
  const late = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(`${what}: nothing after ${ms} ms`)), ms); });
  return Promise.race([promise, late]).finally(() => clearTimeout(timer));
}

const send = (message) => server.stdin.write((typeof message === 'string' ? message : JSON.stringify(message)) + '\n');

// Reads the very next line, so a stray reply or a log line on stdout fails the check.
async function next() {
  const { value, done } = await within(10_000, lines.next(), 'reply');
  if (done) assert.fail(`server closed stdout: ${await within(1000, exited, 'exit')}`);
  let reply;
  try { reply = JSON.parse(value); } catch { assert.fail(`stdout line is not JSON: ${value.slice(0, 200)}`); }
  assert.equal(reply.jsonrpc, '2.0');
  return reply;
}

let id = 0;
async function request(method, params) {
  send({ jsonrpc: '2.0', id: ++id, method, params });
  const reply = await next();
  assert.equal(reply.id, id, `unexpected line: ${JSON.stringify(reply).slice(0, 200)}`);
  return reply;
}

test('initialize', async () => {
  const { result } = await request('initialize', {
    protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'map2log-test', version: '0' },
  });
  assert.match(result.protocolVersion, /^\d{4}-\d\d-\d\d$/);
  assert.ok(result.capabilities.tools, 'tools capability missing');
  assert.ok(result.serverInfo.name && result.serverInfo.version);
});

test('notifications/initialized gets no reply, ping does', async () => {
  send({ jsonrpc: '2.0', method: 'notifications/initialized' });
  assert.deepEqual((await request('ping')).result, {});
});

test('tools/list', async () => {
  const { tools } = (await request('tools/list')).result;
  assert.deepEqual(tools.map((t) => t.name).sort(), ['cities', 'install_city', 'place', 'report', 'reports', 'reverse', 'route', 'search', 'vote_report']);
  for (const t of tools) {
    assert.ok(t.description, `${t.name} has no description`);
    assert.equal(t.inputSchema.type, 'object', `${t.name} inputSchema`);
  }
});

test('tools/call search', async () => {
  const { result } = await request('tools/call', { name: 'search', arguments: { query: 'Хан Шатыр' } });
  assert.ok(!result.isError, JSON.stringify(result));
  assert.equal(result.content[0].type, 'text');
  const { results } = result.structuredContent ?? JSON.parse(result.content[0].text);
  assert.ok(results.some((p) => Math.abs(p.lat - 51.1325) < 0.0015 && Math.abs(p.lon - 71.40386) < 0.002), JSON.stringify(results));
});

test('a failing tools/call is a result with isError', async () => {
  const { result, error } = await request('tools/call', { name: 'search', arguments: {} });
  assert.equal(result?.isError, true, JSON.stringify(result ?? error));
  assert.ok(result.content[0].text, 'no error text');
});

test('unknown method is -32601', async () => {
  assert.equal((await request('no/such/method')).error?.code, -32601);
});

test('malformed JSON is -32700 and the server survives', async () => {
  send('{"jsonrpc":"2.0","id":');
  const reply = await next();
  assert.equal(reply.error?.code, -32700);
  assert.equal(reply.id, null);
  assert.deepEqual((await request('ping')).result, {});
});

test('the server exits when stdin closes', async () => {
  server.stdin.end();
  assert.equal(await within(5000, exited, 'exit after stdin closed'), 'exit code 0, signal null');
});
