// Black-box acceptance test of the HTTP contract in docs/DESIGN.md.
//
// THIS WRITES ROAD REPORTS. Run it against a server with a throwaway reports file:
//   target/release/map2log serve --port 7070 --reports "$(mktemp -d)/reports.jsonl"
//   MAP2LOG_URL=http://127.0.0.1:7070 node --test tests/acceptance.mjs
// It refuses to start if the server already has active reports, votes its own reports
// away, and gives them a 5 minute lifetime in case it is killed half way.
import { afterEach, describe, test } from 'node:test';
import assert from 'node:assert/strict';

const URL_ = (process.env.MAP2LOG_URL ?? 'http://127.0.0.1:7070').replace(/\/$/, '');

// Positions from OpenStreetMap (Nominatim, 2026-12-22).
const TOWER = { lat: 51.12829, lon: 71.43046 }; // way 230401645, name:ru Байтерек, name:en Bayterek
const MALL = { lat: 51.1325, lon: 71.40386 }; // way 460703779, Хан Шатыр / Khan Shatyr
const MOSQUE = { lat: 51.12545, lon: 71.47214 }; // Hazrat Sultan mosque
const ALMATY = { lat: 43.238, lon: 76.945 }; // about 970 km outside the city

const KINDS = ['accident', 'jam', 'hazard', 'roadwork', 'police', 'closure'];
const MANEUVERS = ['depart', 'straight', 'slight_left', 'left', 'sharp_left', 'slight_right',
  'right', 'sharp_right', 'uturn', 'roundabout', 'arrive'];

function metres(a, b) {
  const r = Math.PI / 180;
  const h = Math.sin(((b.lat - a.lat) * r) / 2) ** 2 +
    Math.cos(a.lat * r) * Math.cos(b.lat * r) * Math.sin(((b.lon - a.lon) * r) / 2) ** 2;
  return 2 * 6371008.8 * Math.asin(Math.sqrt(h));
}
const point = ([lon, lat]) => ({ lat, lon });

// A string body is sent as is, for JSON that JSON.stringify cannot produce.
async function call(tool, body) {
  const res = await fetch(`${URL_}/api/${tool}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: typeof body === 'string' ? body : JSON.stringify(body),
    signal: AbortSignal.timeout(10_000),
  });
  const text = await res.text();
  let json;
  try { json = JSON.parse(text); } catch { assert.fail(`${tool}: HTTP ${res.status}, reply is not JSON: ${text.slice(0, 200)}`); }
  return { status: res.status, json };
}

function noNulls(value, path) {
  assert.notEqual(value, null, `${path} is null; unknown fields must be omitted`);
  if (typeof value === 'object') for (const [k, v] of Object.entries(value)) noNulls(v, `${path}.${k}`);
}

async function ok(tool, body) {
  const { status, json } = await call(tool, body);
  assert.equal(status, 200, `${tool} ${JSON.stringify(body)}: ${JSON.stringify(json)}`);
  noNulls(json, tool);
  return json;
}

async function rejects(tool, body) {
  const { status, json } = await call(tool, body);
  if (tool === 'report' && json?.id) await voteAway(json.id); // wrongly accepted: do not leave it behind
  assert.equal(status, 400, `${tool} should be refused, got ${JSON.stringify(json).slice(0, 200)}`);
  assert.ok(typeof json.error === 'string' && json.error, 'a 400 needs a non-empty error text');
}

async function get(path) {
  const res = await fetch(URL_ + path, { signal: AbortSignal.timeout(10_000) });
  assert.equal(res.status, 200, path);
  return res.json();
}

function checkPlace(p) {
  assert.match(p.id, /^[nwr]\d+$/);
  assert.equal(typeof p.name, 'string');
  assert.equal(typeof p.category, 'string');
  assert.ok(Number.isFinite(p.lat) && Number.isFinite(p.lon));
}

const ascending = (xs) => xs.every((x, i) => i === 0 || xs[i - 1] <= x);

// A report goes once denies >= confirms + 2.
async function voteAway(id) {
  for (let i = 0; i < 20; i++) {
    const r = await ok('vote_report', { id, still_there: false });
    if (r.removed === true) return;
    assert.ok(r.denies < r.confirms + 2, `${id} should be gone: ${r.denies} denies, ${r.confirms} confirms`);
  }
  assert.fail(`report ${id} is still there after 20 denials`);
}

const live = new Set();
async function createReport(args) {
  const r = await ok('report', { ttl_min: 5, ...args });
  live.add(r.id);
  return r;
}
async function removeReport(id) {
  await voteAway(id);
  live.delete(id);
}

const health = await get('/api/health').catch((e) => {
  throw new Error(`no map2log server at ${URL_}: ${e.cause?.message ?? e.message}`);
});
const existing = await ok('reports', { bbox: health.bbox });
if (existing.reports.length) {
  throw new Error(`${URL_} already has ${existing.reports.length} active reports. Use a throwaway reports file.`);
}

describe('map2log', { concurrency: true }, () => {
  describe('meta', () => {
    test('health describes a loaded city', () => {
      const [w, s, e, n] = health.bbox;
      assert.equal(typeof health.area, 'string');
      assert.ok(w < TOWER.lon && TOWER.lon < e && s < TOWER.lat && TOWER.lat < n, `bbox ${health.bbox}`);
      for (const k of ['places', 'nodes', 'edges']) assert.ok(health[k] > 0, k);
    });
    test('tools lists every tool', async () => {
      const body = await get('/api/tools');
      const names = (Array.isArray(body) ? body : body.tools).map((t) => t.name).sort();
      assert.deepEqual(names, ['cities', 'install_city', 'place', 'report', 'reports', 'reverse', 'route', 'search', 'vote_report']);
    });
  });

  describe('search', { concurrency: true }, () => {
    // Same-named decoys (a station, a bus stop) are 240 m or more away, so 150 m tells them apart.
    for (const [query, where] of [['Байтерек', TOWER], ['Baiterek', TOWER], ['Хан Шатыр', MALL], ['Khan Shatyr', MALL]]) {
      test(`"${query}" finds the landmark`, async () => {
        const { results } = await ok('search', { query });
        results.forEach(checkPlace);
        assert.ok(results.some((p) => metres(p, where) < 150), `not within 150 m: ${JSON.stringify(results.map((p) => [p.name, p.category, p.lat, p.lon]))}`);
      });
    }

    test('category + near + radius_m: inside the radius, nearest first', async () => {
      const ids = [];
      for (const radius_m of [600, 2000]) {
        const { results } = await ok('search', { category: 'cafe', near: TOWER, radius_m, limit: 50 });
        assert.ok(results.length > 0, `no cafe within ${radius_m} m of the tower`);
        for (const p of results) {
          checkPlace(p);
          assert.equal(p.category, 'cafe');
          const d = metres(TOWER, p);
          assert.ok(d <= radius_m * 1.01 + 2, `${p.id} is ${d} m away, radius ${radius_m}`);
          assert.ok(Math.abs(p.distance_m - d) <= d * 0.01 + 2, `${p.id} distance_m ${p.distance_m}, really ${d}`);
        }
        assert.ok(ascending(results.map((p) => p.distance_m)), 'not ordered by distance');
        ids.push(results.map((p) => p.id));
      }
      assert.ok(ids[0].every((id) => ids[1].includes(id)), 'a larger radius lost a nearer cafe');
    });

    test('limit defaults to 10 and is capped at 50', async () => {
      const count = async (limit) => (await ok('search', { category: 'cafe', limit })).results.length;
      assert.equal(await count(undefined), 10);
      assert.equal(await count(3), 3);
      assert.equal(await count(50), 50);
      assert.equal(await count(1000), 50);
    });
  });

  test('place returns what search returned', async () => {
    const { results } = await ok('search', { query: 'Khan Shatyr', limit: 5 });
    assert.ok(results.length > 0);
    for (const { distance_m, ...found } of results) {
      const { distance_m: _, ...place } = await ok('place', { id: found.id });
      assert.deepEqual(place, found);
    }
  });

  test('reverse describes a point', async () => {
    const r = await ok('reverse', MALL);
    assert.ok(r.address || r.road, 'no address and no road in the city centre');
    assert.ok(r.nearest.length > 0);
    r.nearest.forEach(checkPlace);
    const d = r.nearest.map((p) => metres(MALL, p));
    assert.ok(d[0] < 300, `nearest place is ${d[0]} m away`);
    assert.ok(d.every((x, i) => i === 0 || d[i - 1] <= x + 5), `not nearest first: ${d}`);
  });

  // Mistakes found by trying real questions.
  describe('real queries', { concurrency: true }, () => {
    for (const [query, category] of [
      ['Astana airport', 'aerodrome'], ['аэропорт', 'aerodrome'], ['Байтерек', 'monument'], ['Khan Shatyr', 'mall'],
      ['Назарбаев университет', 'university'], ['Palace of Peace', 'community_centre'], ['проспект Республики', 'street'],
    ]) {
      test(`${query} finds the ${category} first`, async () => {
        const { results } = await ok('search', { query });
        assert.equal(results[0].category, category, results[0].name);
      });
    }
    test('a route never goes to a half-matched place', () =>
      rejects('route', { from: 'Байтерек', to: 'Зелёный базар' }));
  });

  describe('bad input is a 400 with an error', { concurrency: true }, () => {
    const A = JSON.stringify(TOWER);
    const cases = [
      ['unknown tool', 'no_such_tool', {}],
      ['malformed JSON', 'search', '{"query":'],
      ['body is an array', 'search', '[]'],
      ['search without query or category', 'search', {}],
      ['search: query is a number', 'search', { query: 5 }],
      ['search: limit is text', 'search', { query: 'cafe', limit: 'ten' }],
      ['search: near is text', 'search', { category: 'cafe', near: 'here' }],
      ['search: near.lat out of range', 'search', { category: 'cafe', near: { lat: 91, lon: 71 } }],
      ['place without id', 'place', {}],
      ['place: unknown id', 'place', { id: 'n1' }],
      ['reverse: NaN literal', 'reverse', '{"lat":NaN,"lon":71.4}'],
      ['reverse: null (a stringified NaN)', 'reverse', { lat: NaN, lon: 71.4 }],
      ['reverse: "NaN" text', 'reverse', { lat: 'NaN', lon: 71.4 }],
      ['reverse: infinite', 'reverse', '{"lat":1e999,"lon":71.4}'],
      ['reverse: lat out of range', 'reverse', { lat: 91, lon: 71.4 }],
      ['reverse: lon out of range', 'reverse', { lat: 51.1, lon: 181 }],
      ['reverse: lon missing', 'reverse', { lat: 51.1 }],
      ['route: NaN literal', 'route', `{"from":{"lat":NaN,"lon":71.4},"to":${A}}`],
      ['route: out of range', 'route', { from: TOWER, to: { lat: 51.1, lon: 999 } }],
      ['route: far outside the city', 'route', { from: TOWER, to: ALMATY }],
      ['route: to missing', 'route', { from: TOWER }],
      ['route: from is a number', 'route', { from: 7, to: TOWER }],
      ['route: unknown mode', 'route', { from: TOWER, to: MALL, mode: 'plane' }],
      ['route: geometry is text', 'route', { from: TOWER, to: MALL, geometry: 'yes' }],
      ['vote_report: unknown id', 'vote_report', { id: 'no-such-report', still_there: false }],
      ['vote_report: still_there is text', 'vote_report', { id: 'no-such-report', still_there: 'no' }],
    ];
    for (const [name, tool, body] of cases) test(name, () => rejects(tool, body));
  });

  // Reports change routes, so everything that creates one or compares routes is in this serial group.
  describe('routes and reports', { concurrency: false }, () => {
    // A failed test must not leave its report in the way of the next one.
    afterEach(async () => { for (const id of live) await removeReport(id); });

    const trip = { from: MALL, to: MOSQUE };
    const straight = metres(MALL, MOSQUE);

    for (const [mode, minKmh, maxKmh] of [['car', 10, 90], ['bike', 7, 30], ['foot', 2.5, 7]]) {
      test(`${mode} route is sane`, async () => {
        const r = await ok('route', { ...trip, mode, geometry: true });
        assert.equal(r.mode, mode);
        const line = r.geometry.map(point); // [lon, lat]: swapped axes land in another country
        assert.ok(metres(line[0], MALL) < 300, `starts ${metres(line[0], MALL)} m from the origin`);
        assert.ok(metres(line.at(-1), MOSQUE) < 300, `ends ${metres(line.at(-1), MOSQUE)} m from the destination`);
        // Snapping moves the ends, so the lower bound is between the real ends.
        assert.ok(r.distance_m >= metres(line[0], line.at(-1)) * 0.99 - 2, `${r.distance_m} m is shorter than a straight line`);
        assert.ok(r.distance_m < straight * 3, `${r.distance_m} m for ${straight} m straight`);
        const drawn = line.slice(1).reduce((sum, p, i) => sum + metres(line[i], p), 0);
        assert.ok(Math.abs(drawn - r.distance_m) < r.distance_m * 0.05 + 50, `geometry is ${drawn} m, distance_m ${r.distance_m}`);
        const kmh = (r.distance_m / r.duration_s) * 3.6;
        assert.ok(kmh > minKmh && kmh < maxKmh, `${kmh} km/h by ${mode}`);
        assert.equal(r.delay_s, 0);
        assert.deepEqual(r.reports_on_route, []);
      });
    }

    test('steps start with depart, end with arrive and add up', async () => {
      const r = await ok('route', trip);
      assert.equal(r.mode, 'car', 'car is the default mode');
      assert.equal(r.steps[0].maneuver, 'depart');
      assert.equal(r.steps.at(-1).maneuver, 'arrive');
      for (const s of r.steps) {
        assert.ok(MANEUVERS.includes(s.maneuver), `maneuver ${s.maneuver}`);
        assert.ok(s.instruction && Number.isFinite(s.lat) && Number.isFinite(s.lon) && s.duration_s >= 0);
        if ('exit' in s) assert.ok(s.maneuver === 'roundabout' && Number.isInteger(s.exit) && s.exit >= 1, `exit ${s.exit}`);
      }
      const total = r.steps.reduce((sum, s) => sum + s.distance_m, 0);
      assert.ok(Math.abs(total - r.distance_m) < r.distance_m * 0.02 + r.steps.length, `steps ${total} m, route ${r.distance_m} m`);
    });

    test('geometry is absent by default', async () => {
      assert.ok(!('geometry' in (await ok('route', trip))));
      assert.ok(!('geometry' in (await ok('route', { ...trip, geometry: false }))));
    });

    test('foot differs from car', async () => {
      const [car, foot] = await Promise.all(['car', 'foot'].map((mode) => ok('route', { ...trip, mode })));
      assert.ok(foot.duration_s > car.duration_s, `foot ${foot.duration_s} s, car ${car.duration_s} s`);
      assert.notEqual(foot.distance_m, car.distance_m);
    });

    test('endpoints can be text or a place id', async () => {
      const { results } = await ok('search', { query: 'Khan Shatyr' });
      const mall = results.find((p) => metres(p, MALL) < 150);
      assert.ok(mall, 'mall not found');
      const byText = await ok('route', { from: 'Хан Шатыр', to: MOSQUE });
      assert.ok(metres(byText.from, MALL) < 1000, `text start resolved to ${JSON.stringify(byText.from)}`);
      assert.ok(byText.from.name, 'a text endpoint should say what it matched');
      const byId = await ok('route', { from: mall.id, to: MOSQUE });
      assert.ok(metres(byId.from, MALL) < 300, `id start resolved to ${JSON.stringify(byId.from)}`);
      await rejects('route', { from: 'zzqxjvwk qqqqzzzz', to: MOSQUE });
    });

    test('a report can be created, listed, confirmed and voted away', async () => {
      const t0 = Date.now() / 1000;
      const r = await createReport({ kind: 'hazard', ...TOWER, note: 'acceptance test' });
      assert.equal(r.kind, 'hazard');
      assert.equal(r.note, 'acceptance test');
      assert.ok(metres(r, TOWER) < 300);
      assert.ok(Math.abs(r.created_at - t0) < 60, 'created_at is not unix seconds now');
      assert.ok(Math.abs(r.expires_at - r.created_at - 300) <= 1, 'ttl_min was not used');

      const has = async (args) => (await ok('reports', args)).reports.some((x) => x.id === r.id);
      const box = (p) => [p.lon - 0.01, p.lat - 0.01, p.lon + 0.01, p.lat + 0.01];
      assert.ok(await has({ near: TOWER, radius_m: 500 }), 'not listed near its position');
      assert.ok(await has({ bbox: box(TOWER) }), 'not listed in its bbox');
      assert.ok(!(await has({ near: MOSQUE, radius_m: 500 })), 'listed 2.9 km away');
      assert.ok(!(await has({ bbox: box(MOSQUE) })), 'listed in a bbox it is not in');

      const confirmed = await ok('vote_report', { id: r.id, still_there: true });
      assert.equal(confirmed.confirms, r.confirms + 1);
      await removeReport(r.id);
      assert.ok(!(await has({ near: TOWER, radius_m: 500 })), 'still listed after removal');
    });

    test('every kind is accepted', async () => {
      for (const kind of KINDS) {
        const r = await createReport({ kind, ...TOWER });
        assert.equal(r.kind, kind);
        await removeReport(r.id);
      }
    });

    // Halfway along the line, in the middle of a segment and so on an edge, not at a junction.
    function halfway(r) {
      const line = r.geometry.map(point);
      let left = line.slice(1).reduce((sum, p, i) => sum + metres(line[i], p), 0) / 2;
      for (let i = 1; i < line.length; i++) {
        left -= metres(line[i - 1], line[i]);
        if (left <= 0) return { lat: (line[i - 1].lat + line[i].lat) / 2, lon: (line[i - 1].lon + line[i].lon) / 2 };
      }
      assert.fail('route has no length');
    }

    for (const report of [{ kind: 'closure' }, { kind: 'jam', speed_kmh: 3 }]) {
      test(`a ${report.kind} mid-route changes a car route, voting it away restores it`, async () => {
        const ask = { ...trip, geometry: true };
        const before = await ok('route', ask);
        assert.equal(before.delay_s, 0);
        const r = await createReport({ ...report, ...halfway(before) });

        const during = await ok('route', ask);
        if (JSON.stringify(during.geometry) === JSON.stringify(before.geometry)) {
          assert.ok(during.delay_s > 0, 'same route and no delay: the report had no effect');
          assert.ok(during.duration_s > before.duration_s, 'duration_s must include delay_s');
          assert.ok(during.reports_on_route.some((x) => x.id === r.id), 'report missing from reports_on_route');
        }
        const ignoring = await ok('route', { ...ask, avoid_reports: false });
        assert.deepEqual(ignoring.geometry, before.geometry, 'avoid_reports=false must not detour');

        await removeReport(r.id);
        assert.deepEqual(await ok('route', ask), before);
      });
    }

    test('a closure does not affect foot routes', async () => {
      const ask = { ...trip, mode: 'foot', geometry: true };
      const before = await ok('route', ask);
      const r = await createReport({ kind: 'closure', ...halfway(before) });
      const during = await ok('route', ask);
      assert.deepEqual([during.geometry, during.duration_s, during.delay_s], [before.geometry, before.duration_s, 0]);
      await removeReport(r.id);
    });

    for (const [name, body] of [
      ['unknown kind', { kind: 'ufo', ...TOWER }],
      ['kind missing', { ...TOWER }],
      ['oversized note', { kind: 'hazard', ...TOWER, note: 'x'.repeat(20_000) }],
      ['note is a number', { kind: 'hazard', ...TOWER, note: 5 }],
      ['speed is text', { kind: 'jam', ...TOWER, speed_kmh: 'slow' }],
      ['NaN literal', `{"kind":"hazard","lat":NaN,"lon":71.4}`],
      ['out of range', { kind: 'hazard', lat: 51.1, lon: 181 }],
      ['far outside the city', { kind: 'hazard', ...ALMATY }],
    ]) test(`report refused: ${name}`, () => rejects('report', body));

    test('no reports are left behind', async () => {
      assert.deepEqual((await ok('reports', { bbox: health.bbox })).reports, []);
    });
  });
});
