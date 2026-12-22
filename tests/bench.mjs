// Latency and memory benchmark, about 20 s. Read-only.
//   node tests/bench.mjs http://127.0.0.1:7070 [server pid]
// Latency is measured in this client, so it includes HTTP, JSON and Node's own overhead.
import { execFileSync } from 'node:child_process';

const [base = '', pid] = process.argv.slice(2);
if (!/^https?:\/\//.test(base) || (pid && !/^\d+$/.test(pid))) {
  console.error('usage: node tests/bench.mjs <base url> [server pid]');
  process.exit(2);
}

const WARMUP_MS = 700; // per operation
const PHASE_MS = 3000; // 3 operations x 2 concurrencies

const { bbox: [w, s, e, n] } = await (await fetch(new URL('/api/health', base))).json();

// mulberry32, seeded per phase so every phase of an operation asks the same sequence.
function random(seed) {
  return () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 2 ** 32;
  };
}

const QUERIES = ['Байтерек', 'Khan Shatyr', 'аптека', 'coffee', 'банк', 'Кабанбай батыра', 'school', 'Мәңгілік Ел', 'гостиница', 'museum'];
const CATEGORIES = ['cafe', 'pharmacy', 'bank', 'restaurant', 'school'];
const pick = (rnd, list) => list[Math.floor(rnd() * list.length)];
const at = (rnd) => ({ lat: s + rnd() * (n - s), lon: w + rnd() * (e - w) });

const OPS = {
  search: (rnd) => (rnd() < 0.5 ? { query: pick(rnd, QUERIES) } : { category: pick(rnd, CATEGORIES), near: at(rnd), radius_m: 2000 }),
  reverse: at,
  route: (rnd) => ({ from: at(rnd), to: at(rnd), mode: 'car' }),
};

async function run(op, concurrency, ms) {
  const rnd = random(20261222);
  const times = [];
  const errors = new Map();
  const start = performance.now();
  await Promise.all(Array.from({ length: concurrency }, async () => {
    while (performance.now() - start < ms) {
      const body = JSON.stringify(OPS[op](rnd));
      const t = performance.now();
      try {
        const res = await fetch(new URL(`/api/${op}`, base), {
          method: 'POST', headers: { 'content-type': 'application/json' }, body, signal: AbortSignal.timeout(10_000),
        });
        const text = await res.text();
        if (!res.ok) throw new Error(`HTTP ${res.status} ${text.slice(0, 100)}`);
        times.push(performance.now() - t);
      } catch (err) {
        const why = err.cause?.message ?? err.message;
        errors.set(why, (errors.get(why) ?? 0) + 1);
      }
    }
  }));
  const seconds = (performance.now() - start) / 1000;
  times.sort((a, b) => a - b);
  const pct = (p) => (times.length ? times[Math.ceil(p * times.length) - 1].toFixed(2) : 'n/a');
  const failed = [...errors.values()].reduce((a, b) => a + b, 0);
  return { row: [op, concurrency, times.length, failed, (times.length / seconds).toFixed(0), pct(0.5), pct(0.95), pct(0.99)], errors, good: times.length };
}

function rss() {
  try {
    return `${(Number(execFileSync('ps', ['-o', 'rss=', '-p', pid], { encoding: 'utf8' })) / 1024).toFixed(1)} MB`;
  } catch { return 'n/a (no such process)'; }
}
const print = (row) => console.log(row.map((c, i) => (i ? String(c).padStart(9) : String(c).padEnd(8))).join(''));

const before = pid && rss();
for (const op in OPS) await run(op, 8, WARMUP_MS);

print(['op', 'conc', 'ok', 'failed', 'ok/s', 'p50 ms', 'p95 ms', 'p99 ms']);
const errors = new Map();
for (const op in OPS) {
  for (const concurrency of [1, 8]) {
    const r = await run(op, concurrency, PHASE_MS);
    print(r.row);
    for (const [why, count] of r.errors) errors.set(`${op}: ${why}`, (errors.get(`${op}: ${why}`) ?? 0) + count);
    if (!r.good) process.exitCode = 1;
  }
}
if (errors.size) {
  console.log('\nfailed requests (not in the percentiles), most common:');
  for (const [why, count] of [...errors].sort((a, b) => b[1] - a[1]).slice(0, 5)) console.log(`  ${count} x ${why}`);
}
// Resident memory counts the pages of the memory-mapped index that are in RAM.
if (pid) console.log(`\nresident memory: ${before} before, ${rss()} after`);
