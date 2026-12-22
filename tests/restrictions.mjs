// Independent check that car routes obey OpenStreetMap turn restrictions. Read-only.
//   MAP2LOG_URL=http://127.0.0.1:7070 node tests/restrictions.mjs [--all]
// Ground truth is tests/restrictions.json, extracted from the .osm.pbf without the engine's
// importer. Every returned geometry is checked against every restriction, not only the one it
// was meant to tempt. Exit code 1: a banned movement was driven, or too little was exercised.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const base = (process.env.MAP2LOG_URL ?? 'http://127.0.0.1:7070').replace(/\/$/, '');
const showAll = process.argv.includes('--all');
const { restrictions, counts } = JSON.parse(readFileSync(new URL('./restrictions.json', import.meta.url)));

const RANDOM_ROUTES = 4000;
const CONCURRENCY = 8;
const UNCLEAR_M = 5; // a route end this close to via could belong to any road of the junction
const ON_LINE_M = 1.2; // rounding to 5 decimals moves a point by up to 0.7 m
// Floors per kind, so an engine that refuses or over-bans cannot pass. A correct reference router
// reached 85% exercised in its worst kind, 99.9% permitted and 0.1% without a route.
const MIN_EXERCISED = 0.7; // share of possible restrictions entered from the from way
const MIN_PERMITTED = 0.9; // share of permitted turns next to a restriction driven directly
const MAX_NO_ROUTE = 0.01;
const MIN_SAMPLE = 30; // kinds with fewer cases are printed but have no floor

// ---- geometry, in units of 1e-5 degrees, the API's rounding
const unit = ([lon, lat]) => [Math.round(lon * 1e5), Math.round(lat * 1e5)];
const near = (a, b) => Math.abs(a[0] - b[0]) <= 1 && Math.abs(a[1] - b[1]) <= 1;
const metres = (a, b) => Math.hypot((a[0] - b[0]) * 1.1132 * Math.cos((a[1] / 1e5) * (Math.PI / 180)), (a[1] - b[1]) * 1.1132);

// Is p on the segment from via v to neighbour node n?
function onSegment(p, v, n) {
  const kx = Math.cos((v[1] / 1e5) * (Math.PI / 180));
  const [px, py, nx, ny] = [(p[0] - v[0]) * kx, p[1] - v[1], (n[0] - v[0]) * kx, n[1] - v[1]];
  const len2 = nx * nx + ny * ny;
  const t = len2 ? Math.max(0, Math.min(1, (px * nx + py * ny) / len2)) : 0;
  return Math.hypot(px - t * nx, py - t * ny) * 1.1132 <= ON_LINE_M;
}

// Is p one of the neighbour nodes? A route's first or last point may lie part-way along the segment.
// Returns true, false, or null when p is too close to via to tell.
function isSide(p, v, nodes, isEnd) {
  if (!isEnd) return nodes.some((n) => near(p, n));
  if (metres(p, v) < UNCLEAR_M) return null;
  return nodes.some((n) => near(p, n) || onSegment(p, v, n));
}

const cell = (x, y) => x * 1e8 + y;
const byVia = new Map();
for (const r of restrictions) {
  r.only = r.kind.startsWith('only_');
  r.V = r.v.map(unit);
  r.F = r.f.map(unit);
  r.T = r.t.map(unit);
  for (let dx = -1; dx <= 1; dx++) for (let dy = -1; dy <= 1; dy++) {
    const key = cell(r.V[0][0] + dx, r.V[0][1] + dy);
    if (!byVia.has(key)) byVia.set(key, []);
    byVia.get(key).push(r);
  }
}

// Every restriction whose via this geometry enters from the from way: [{r, verdict, at}]
// verdict: 'banned' | 'ok' | 'unclear'
function judge(geometry) {
  const g = geometry.map(unit).filter((p, i, all) => i === 0 || p[0] !== all[i - 1][0] || p[1] !== all[i - 1][1]);
  const found = [];
  for (let i = 1; i < g.length - 1; i++) {
    for (const r of byVia.get(cell(...g[i])) ?? []) {
      const entered = isSide(g[i - 1], r.V[0], r.F, i === 1);
      if (entered === false) continue;
      const last = i + r.V.length - 1; // index of the last via node, if the route follows the via ways
      const followed = r.V.every((v, k) => g[i + k] && near(g[i + k], v));
      let left = false;
      if (followed) {
        if (last + 1 >= g.length) continue; // the route ends at via: no movement
        left = isSide(g[last + 1], r.V.at(-1), r.T, last + 1 === g.length - 1);
      }
      const banned = left === null ? null : left !== r.only;
      const verdict = banned === false ? 'ok' : entered === null || banned === null ? 'unclear' : 'banned';
      if (entered === null && verdict === 'ok') continue; // may not have come from the from way at all
      found.push({ r, verdict, at: i, slice: g.slice(Math.max(0, i - 1), last + 2) });
    }
  }
  return found;
}

// ---- self-check: the matcher must see a drawn banned movement for every restriction
const half = (a, b) => [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
const farEnough = (r) => [...r.F.map((n) => metres(n, r.V[0])), ...r.T.map((n) => metres(n, r.V.at(-1)))].every((d) => d > 2 * UNCLEAR_M + 3);
let tooShort = 0;
for (const r of restrictions) {
  const bannedExit = r.only ? r.x?.[0] : r.t[0];
  const okExit = r.only ? r.t[0] : r.x?.[0];
  const verdictOf = (points) => judge(points).find((h) => h.r === r)?.verdict;
  const pad = [0, 0]; // keeps the neighbours in the middle of the route
  if ([...r.F, ...r.T].some((n) => r.V.some((v) => near(n, v)))) { tooShort++; continue; }
  if (bannedExit) assert.equal(verdictOf([pad, r.f[0], ...r.v, bannedExit, pad]), 'banned', `self-check ${r.id}`);
  if (okExit) assert.equal(verdictOf([pad, r.f[0], ...r.v, okExit, pad]), 'ok', `self-check ${r.id}`);
  if (!r.only && farEnough(r)) {
    assert.equal(verdictOf([half(r.f[0], r.v[0]), ...r.v, half(r.t[0], r.v.at(-1))]), 'banned', `self-check, snapped ends ${r.id}`);
  }
}

// ---- requests
let seed = 20261222; // mulberry32
function random() {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 2 ** 32;
}
const pick = (list) => list[Math.floor(random() * list.length)];
// Up to 15 m from via, on the segment next to it.
function close(v, n) {
  const k = Math.min(0.5, 15 / metres(unit(v), unit(n)));
  return [v[0] + (n[0] - v[0]) * k, v[1] + (n[1] - v[1]) * k];
}
const possible = restrictions.filter((r) => !r.dead);
const isBanned = (r, exit) => judge([[0, 0], r.f[0], ...r.v, exit, [0, 0]]).some((h) => h.at === 2 && h.verdict === 'banned');

const jobs = [];
for (const r of possible) {
  const v = r.v[0];
  const end = r.v.at(-1);
  if (r.from !== r.to) { // a U-turn within one way cannot be tempted by its ends: both are the same place
    jobs.push({ set: 'tempt', r, from: close(v, r.f[0]), to: close(end, r.t[0]) });
    jobs.push({ set: 'tempt', r, from: r.s, to: r.e });
  }
  for (const x of [...(r.only ? r.t : []), ...(r.x ?? [])]) {
    jobs.push(isBanned(r, x)
      ? { set: 'tempt', r, from: r.s, to: close(v, x) }
      : { set: 'permitted', r, from: r.s, to: close(v, x), want: [r.f[0], v, x].map(unit) });
  }
}
for (let i = 0; i < RANDOM_ROUTES; i++) jobs.push({ set: 'random', from: pick(possible).s, to: pick(possible).e });

const stats = { tempt: {}, permitted: {}, random: {} };
for (const s of Object.values(stats)) Object.assign(s, { asked: 0, noRoute: 0 });
const refusals = new Map();
const violations = new Map(); // relation id -> {r, times, job, hit}
const exercised = new Set();
const unclear = new Set();
const detoured = []; // permitted turns that were not driven

const latLon = ([lon, lat]) => ({ lat, lon });
async function run(job) {
  const stat = stats[job.set];
  stat.asked++;
  const res = await fetch(`${base}/api/route`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ from: latLon(job.from), to: latLon(job.to), mode: 'car', geometry: true, avoid_reports: false }),
    signal: AbortSignal.timeout(10_000),
  });
  const reply = await res.json();
  if (res.status === 400) {
    stat.noRoute++;
    refusals.set(reply.error, (refusals.get(reply.error) ?? 0) + 1);
    if (job.want) detoured.push(job);
    return;
  }
  assert.ok(res.ok && Array.isArray(reply.geometry), `HTTP ${res.status}, no geometry: ${JSON.stringify(reply).slice(0, 200)}`);
  for (const hit of judge(reply.geometry)) {
    if (hit.verdict === 'unclear') { unclear.add(hit.r); continue; }
    exercised.add(hit.r);
    if (hit.verdict !== 'banned') continue;
    const seen = violations.get(hit.r.id);
    if (seen) seen.times++;
    else violations.set(hit.r.id, { r: hit.r, times: 1, job, hit });
  }
  if (job.want) {
    const g = reply.geometry.map(unit);
    const [f, v, x] = job.want;
    const i = g.findIndex((p, k) => near(p, v) && k > 0 && !near(g[k - 1], v));
    if (!(i > 0 && (near(g[i - 1], f) || onSegment(g[i - 1], v, f)) && g[i + 1] && onSegment(g[i + 1], v, x))) detoured.push(job);
  }
}

const started = performance.now();
let next = 0;
await Promise.all(Array.from({ length: CONCURRENCY }, async () => { while (next < jobs.length) await run(jobs[next++]); }));

// ---- report
const kindOf = (r) => (r.v.length > 1 ? `${r.kind} (via way)` : r.kind);
const kinds = {};
for (const r of restrictions) {
  const k = (kinds[kindOf(r)] ??= { total: 0, possible: 0, exercised: 0, violated: 0, permitted: 0, driven: 0 });
  k.total++;
  if (!r.dead) k.possible++;
  if (!r.dead && exercised.has(r)) k.exercised++;
  if (violations.has(r.id)) k.violated++;
}
for (const j of jobs) if (j.want) { kinds[kindOf(j.r)].permitted++; kinds[kindOf(j.r)].driven++; }
for (const j of detoured) kinds[kindOf(j.r)].driven--;
console.table(kinds);
for (const [set, s] of Object.entries(stats)) console.log(`${set.padEnd(9)} ${s.asked} routes asked, ${s.noRoute} without a route`);
for (const [why, n] of refusals) console.log(`  ${n} x "${why}"`);

const hit = possible.filter((r) => exercised.has(r)).length;
const permitted = stats.permitted.asked;
const noRoute = Object.values(stats).reduce((n, s) => n + s.noRoute, 0) / jobs.length;
const pct = (n) => `${(100 * n).toFixed(1)}%`;
console.log(`exercised (entered via from the from way): ${hit} of ${possible.length} possible, ${pct(hit / possible.length)}`);
console.log(`permitted turns driven directly: ${permitted - detoured.length} of ${permitted}, ${pct(1 - detoured.length / permitted)}`);
console.log(`no route: ${pct(noRoute)}; ends too close to via to judge at least once: ${unclear.size}; nodes too close to match: ${tooShort}; malformed in OSM: ${counts.malformed}`);
console.log(`${jobs.length} requests in ${((performance.now() - started) / 1000).toFixed(1)} s`);

const list = [...violations.values()].sort((a, b) => b.times - a.times);
console.log(`\n${list.length} restrictions violated`);
const show = (p) => p.map((c) => c.toFixed(6)).reverse().join(',');
for (const { r, times, job, hit: h } of showAll ? list : list.slice(0, 15)) {
  console.log(`  relation ${r.id} ${r.kind}: way ${r.from} -> via ${r.via} -> way ${r.to}, ${times}x${r.dead ? `, ${r.dead}` : ''}`);
  console.log(`    ${job.set} route from ${show(job.from)} to ${show(job.to)} drove [lon,lat] ${h.slice.map((p) => `${p[0] / 1e5},${p[1] / 1e5}`).join(' -> ')}`);
}
if (!showAll && list.length > 15) console.log(`  ... ${list.length - 15} more, use --all`);

if (showAll) for (const { r, from, to } of detoured) console.log(`  permitted turn not driven, next to relation ${r.id} ${r.kind}: ${show(from)} to ${show(to)}`);

const problems = [];
if (list.length) problems.push(`${list.length} restrictions violated`);
for (const [kind, k] of Object.entries(kinds)) {
  if (k.possible >= MIN_SAMPLE && k.exercised < k.possible * MIN_EXERCISED) problems.push(`${kind}: only ${k.exercised} of ${k.possible} exercised`);
  if (k.permitted >= MIN_SAMPLE && k.driven < k.permitted * MIN_PERMITTED) problems.push(`${kind}: only ${k.driven} of ${k.permitted} permitted turns driven`);
}
if (noRoute > MAX_NO_ROUTE) problems.push(`${pct(noRoute)} of requests got no route, limit ${pct(MAX_NO_ROUTE)}`);
console.log(problems.length ? `\nFAIL: ${problems.join('; ')}` : '\nPASS');
process.exitCode = problems.length ? 1 : 0;
