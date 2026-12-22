import * as gl from './vendor/maplibre/maplibre-gl.js'
import en, { LANGS } from './lang/en.js'
gl.setWorkerUrl(new URL('./vendor/maplibre/maplibre-gl-worker.js', import.meta.url).href)

/* ---------- languages ---------- */
const store = {
  get: k => { try { return localStorage[k] || '' } catch { return '' } },
  set: (k, v) => { try { localStorage[k] = v } catch { /* private mode */ } },
}
const KINDS = ['accident', 'jam', 'hazard', 'roadwork', 'police', 'closure']
let lang = 'en', pack = en
// Languages added in this browser. English is always there.
const added = () => Object.keys(LANGS).filter(l => l === 'en' || `${store.get('langs')},${store.get('lang')}`.split(',').includes(l))
// What the browser asks for, if it is on the list and not added yet.
const wished = navigator.languages.map(l => l.split('-')[0]).find(l => Object.hasOwn(LANGS, l))
const suggested = () => added().includes(wished) ? null : wished
async function loadLang(l) {
  const res = l === 'en' ? null : await fetch(`/lang/${l}.json`, { signal: AbortSignal.timeout(5000) })
  if (res && !res.ok) throw new Error(res.status)
  pack = res ? await res.json() : en
  lang = l
}
try { if (Object.hasOwn(LANGS, store.get('lang'))) await loadLang(store.get('lang')) } catch { /* English works */ }
// Anything a language file lacks shows in English.
const own = (table, key) => [pack, en].map(p => p[table]).find(x => x && Object.hasOwn(x, key))?.[key] ?? null
const t = (key, vars = {}) => own('text', key).replace(/\{(\w+)\}/g, (_, k) => vars[k])
const cat = c => own('categories', c) || String(c || '').replaceAll('_', ' ')
// A name in letters the reader may not know gives way to the English one.
const SCRIPT = { ru: /\p{sc=Cyrl}/u, kk: /\p{sc=Cyrl}/u, ja: /[\p{sc=Han}\p{sc=Hira}\p{sc=Kana}]/u, zh: /\p{sc=Han}/u }
const reads = name => !name || !/\p{L}/u.test(name) || /\p{sc=Latn}/u.test(name) || !!SCRIPT[lang]?.test(name)
// A place without a name comes back named after its category.
const nameOf = p => p.name && p.name === p.category?.replaceAll('_', ' ') ? cat(p.category) : p['name_' + lang] || (reads(p.name) ? p.name : p.name_en || p.name) || p.address || t('point')
const kindName = k => KINDS.includes(k) ? t(k) : String(k)

const dist = m => m < 995 ? `${Math.round(m / 10) * 10} ${t('m')}` : `${(m / 1000).toLocaleString(lang, { maximumFractionDigits: m < 9950 ? 1 : 0 })} ${t('km')}`
const dur = s => { const n = Math.max(1, Math.round(s / 60)), h = Math.floor(n / 60); return [h && `${h} ${t('hr')}`, (n % 60 || !h) && `${n % 60} ${t('min')}`].filter(Boolean).join(' ') }
const ago = ts => { const s = Date.now() / 1000 - ts; return s < 60 ? t('now') : t('ago', { t: dur(s) }) }
const hours = s => s.split(';').map(x => x.trim().replace(/24\/7|\b(Mo|Tu|We|Th|Fr|Sa|Su|PH|off)\b/g, d => own('days', d) || d)).filter(Boolean)
// API strings are untrusted: only these two functions may produce an href.
const webHref = s => { try { const u = new URL(s); return /^https?:$/.test(u.protocol) ? u.href : null } catch { return null } }
const telHref = s => { const n = s.replace(/[^\d+]/g, ''); return n.length > 2 ? 'tel:' + n : null }
console.assert(webHref('javascript:alert(1)') === null && webHref('example.kz') === null && webHref('https://a.kz') && telHref('+7 (717) 2-1') === 'tel:+771721', 'link helpers')

/* ---------- DOM helpers ---------- */
const $ = id => document.getElementById(id)
function h(tag, props, ...kids) {
  const el = document.createElement(tag)
  for (const [k, v] of Object.entries(props || {})) {
    if (v == null || v === false) continue
    if (k.startsWith('on')) el.addEventListener(k.slice(2), v)
    else el.setAttribute(k, v === true ? '' : v)
  }
  el.append(...kids.flat().filter(k => k != null && k !== false))
  return el
}
const NS = 'http://www.w3.org/2000/svg'
function s(tag, attrs, ...kids) {
  const el = document.createElementNS(NS, tag)
  for (const k in attrs) el.setAttribute(k, attrs[k])
  el.append(...kids)
  return el
}
const icon = (id, cls = '') => s('svg', { class: cls, 'aria-hidden': 'true' }, s('use', { href: '#' + id }))
const sign = kind => icon(KINDS.includes(kind) ? kind : 'hazard', 'sign')
const btn = (label, onclick, main, extra) => h('button', { type: 'button', class: 'btn' + (main ? ' main' : ''), 'data-k': label, onclick, ...extra }, label)
const mobile = matchMedia('(max-width:767px)')
let toastTimer
function toast(text) { $('toast').textContent = text; clearTimeout(toastTimer); toastTimer = setTimeout(() => { $('toast').textContent = '' }, 5000) }

/* ---------- API: a new call on a channel cancels the older one ---------- */
const running = {}
async function api(tool, body, channel) {
  running[channel]?.abort()
  const ctl = running[channel] = new AbortController()
  try {
    let res, data
    try {
      res = await fetch('/api/' + tool, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(S.city ? { city: S.city, ...body } : body), signal: ctl.signal })
      data = await res.json()
    } catch (e) { throw e.name === 'AbortError' ? e : new Error(t('offline'), { cause: 'offline' }) }
    if (!res.ok || data.error) throw new Error(data.error || `HTTP ${res.status}`)
    return data
  } finally { if (running[channel] === ctl) delete running[channel] }
}
const cancel = ch => running[ch]?.abort()
const stale = e => e.name === 'AbortError'
const errText = (e, key = 'failed') => e.cause === 'offline' ? e.message : t(key, { e: e.message })

/* ---------- state ---------- */
const S = {
  view: 'home', prev: 'home', city: null, area: '', cities: null, cityQ: '', wanted: null, find: null, place: null, report: null, kind: null, note: '', sending: false,
  routing: false, ends: { from: null, to: null }, mode: 'car', editing: null, ideas: null, route: null,
  reports: new Map(), reportsAt: 0, reportsErr: false, voted: new Set(), bbox: [71.2, 51, 71.7, 51.3], moved: false,
}

/* ---------- map ---------- */
const PAINT = [ // quiet base, so that route, pins and signs are the only strong colours
  [/^background$/, { 'background-color': '#f1f4f6' }],
  [/^landuse_residential$/, { 'fill-color': '#eaeef1' }],
  [/^landuse_(school|hospital|pitch|track|cemetery)$/, { 'fill-color': '#e3eae6' }],
  [/^(park|landcover_(wood|grass))$/, { 'fill-color': '#cfe3cf' }],
  [/^water$/, { 'fill-color': '#b5d6e3' }], [/^waterway_(tunnel|river|other)$/, { 'line-color': '#b5d6e3' }],
  [/_(trunk_primary|motorway)_casing$/, { 'line-color': '#a3b1c0' }], [/_casing$/, { 'line-color': '#c6d0d9' }],
  [/_(trunk_primary|motorway)$/, { 'line-color': '#fff' }], [/_(link|minor|street|secondary_tertiary|service_track)$/, { 'line-color': '#fff' }],
  [/^building$/, { 'fill-color': '#dde3e8', 'fill-outline-color': '#cbd4dc' }],
  [/^(highway-name|poi_r|label_)/, { 'text-color': '#4a566b' }], [/^label_(city|town)/, { 'text-color': '#16213a' }],
]
const labelExpr = () => ['coalesce', ['get', 'name:' + lang], ...SCRIPT[lang] ? [] : [['get', 'name:latin']], ['get', 'name']]
const hasName = l => JSON.stringify(l.layout?.['text-field'] || '').includes('name')
const line = coords => ({ type: 'Feature', properties: {}, geometry: { type: 'LineString', coordinates: coords } })
function buildStyle(base) {
  const layers = (base?.layers || [{ id: 'background', type: 'background', paint: { 'background-color': '#f1f4f6' } }])
    .filter(l => !/natural_earth|building-3d|shield.*us|road_shield_us/.test(l.id) || l.id === 'highway-shield-non-us')
  for (const l of layers) {
    const hit = PAINT.find(([re]) => re.test(l.id))
    if (hit) Object.assign(l.paint ||= {}, hit[1])
    if (/^label_city/.test(l.id)) l.maxzoom = 14
    if (hasName(l)) l.layout['text-field'] = labelExpr()
  }
  const path = (id, color, width) => ({ id, type: 'line', source: 'route', layout: { 'line-cap': 'round', 'line-join': 'round' }, paint: { 'line-color': color, 'line-width': width } })
  const at = layers.findIndex(l => hasName(l))
  layers.splice(at < 0 ? layers.length : at, 0, path('route-edge', '#fff', 11), path('route', '#1b3a94', 6))
  return { version: 8, ...base, sources: { ...base?.sources, route: { type: 'geojson', data: line([]) } }, layers }
}
let map
try {
  map = new gl.Map({ container: 'map', style: buildStyle(), center: [30, 30], zoom: 1.5, attributionControl: false, dragRotate: false, pitchWithRotate: false, touchPitch: false, maxPitch: 0 })
} catch (e) { $('mapmsg').hidden = false; $('mapmsg').textContent = t('webgl'); throw e }
map.touchZoomRotate.disableRotation()
map.keyboard.disableRotation()
map.addControl(new gl.NavigationControl({ showCompass: false }))
const geo = new gl.GeolocateControl({ positionOptions: { enableHighAccuracy: true }, trackUserLocation: false })
geo.on('error', () => toast(t('noGeo')))
geo.on('outofmaxbounds', () => toast(t('outside')))
map.addControl(geo)
function labelMap() {
  for (const layer of map.getStyle()?.layers || []) if (hasName(layer)) map.setLayoutProperty(layer.id, 'text-field', labelExpr())
}
map.on('style.load', () => { labelMap(); drawRoute() }) // the language may change while the style loads
map.on('error', e => console.warn('map:', e.error?.message))
async function loadBase() {
  $('mapmsg').hidden = true
  try {
    const res = await fetch('https://tiles.openfreemap.org/styles/liberty', { signal: AbortSignal.timeout(10000) })
    if (!res.ok) throw new Error(res.status)
    map.setStyle(buildStyle(await res.json()), { diff: false })
  } catch {
    $('mapmsg').replaceChildren(h('span', {}, t('tiles')), btn(t('retry'), loadBase))
    $('mapmsg').hidden = false
  }
}
function pad() {
  if (!mobile.matches) return { top: 70, bottom: 90, left: 60, right: 70 }
  const H = innerHeight, top = $('bar').offsetHeight + 30
  return { top, bottom: Math.min($('panel').offsetHeight + 40, H - top - 80), left: 40, right: 40 }
}
// Centre of the map area that is not under the bar or sheet.
function aim() {
  const r = $('map').getBoundingClientRect()
  if (!mobile.matches) return [r.width / 2, r.height / 2]
  return [r.width / 2, ($('bar').offsetHeight + innerHeight - $('panel').offsetHeight) / 2]
}
const here = () => { const c = map.unproject(aim()); return { lat: c.lat, lon: c.lng } }
function fit(points, maxZoom = 16) {
  if (!points.length) return
  const b = new gl.LngLatBounds()
  points.forEach(p => b.extend(Array.isArray(p) ? p : [p.lon, p.lat]))
  map.fitBounds(b, { padding: pad(), maxZoom, duration: 600 })
}
const inView = p => { const q = map.project([p.lon, p.lat]), a = pad(), r = $('map').getBoundingClientRect(); return q.x > a.left / 2 && q.y > a.top / 2 && q.x < r.width - a.right / 2 && q.y < r.height - a.bottom }
const show = p => { if (!inView(p) || map.getZoom() < 14) fit([p]) }

function drawRoute() {
  map.getSource('route')?.setData(line((S.routing && S.route?.data?.geometry) || []))
}
let pins = []
const signs = new Map()
function marker(el, p) { return new gl.Marker({ element: el }).setLngLat([p.lon, p.lat]).addTo(map) }
function drawPins() {
  pins.forEach(p => p.remove())
  pins = []
  // Pins repeat what the panel lists, so they stay out of the tab order.
  const pin = (p, cls, mark, onclick) => pins.push(marker(h('button', { type: 'button', class: 'pin ' + cls, tabindex: -1, 'data-pin': p.id, 'aria-label': nameOf(p), onclick: () => S.kind || onclick?.(),
    onmouseenter: () => hot(p.id, true), onmouseleave: () => hot(p.id, false) }, h('i', {}, mark || ''), h('span', {}, nameOf(p))), p))
  if (S.view === 'find') S.find.results?.forEach(p => pin(p, '', '', () => openPlace(p)))
  if (S.view === 'place') pin(S.place, 'hot')
  if (S.routing) for (const [k, m] of [['from', 'A'], ['to', 'B']]) if (S.ends[k]) pin(S.ends[k], 'end', m, () => edit(k))
}
function hot(id, on) {
  if (!id) return
  for (const el of document.querySelectorAll('[data-pin],[data-row]')) if ((el.dataset.pin || el.dataset.row) === id) {
    el.classList.toggle('hot', on)
    if (on && el.dataset.row && el.parentElement.matches('li') && !el.matches(':hover,:focus')) el.scrollIntoView({ block: 'nearest' })
  }
}
function drawSigns() {
  for (const [id, m] of signs) if (!S.reports.has(id)) { m.remove(); signs.delete(id) }
  for (const r of S.reports.values()) {
    if (!signs.has(r.id)) signs.set(r.id, marker(h('button', { type: 'button', class: 'sgn', onclick: () => { if (!S.kind) openReport(r.id) } }, sign(r.kind)), r))
    const el = signs.get(r.id).getElement()
    el.setAttribute('aria-label', [kindName(r.kind), r.road].filter(Boolean).join(', '))
    el.classList.toggle('hot', S.view === 'report' && S.report === r.id)
  }
}

/* One click handler, in priority order: place a report, set a route end, look up the point. */
map.on('click', e => {
  if (!S.kind && e.originalEvent.target.closest('.maplibregl-marker')) return
  act({ lat: e.lngLat.lat, lon: e.lngLat.lng })
})
map.getCanvas().addEventListener('keydown', e => { if (e.key === 'Enter') act(here()) })
for (const ev of ['focus', 'blur']) map.getCanvas().addEventListener(ev, () => layout())
function act(p) {
  if (!S.city) return
  if (S.kind) return sendReport(p)
  if (S.routing && S.view === 'route' && (S.editing || !S.ends.from || !S.ends.to)) return pickPoint(S.editing || (S.ends.from ? 'to' : 'from'), p)
  openPoint(p)
}
map.on('moveend', e => {
  if (!e.originalEvent || S.view !== 'find' || S.moved) return
  S.moved = true
  render()
})

/* ---------- actions ---------- */
function go(view, focus = true) {
  if (['place', 'report'].includes(view) && !['place', 'report', 'kinds'].includes(S.view)) S.prev = S.view
  S.view = view
  $('toast').textContent = ''
  size('half')
  render()
  $('body').scrollTop = 0
  if (focus) $('body').querySelector('h2')?.focus({ preventScroll: true })
}
const goBack = () => { if (S.prev === 'route' && !S.routing) S.prev = 'home'; go(S.prev) }

let typing
function typed(run) { clearTimeout(typing); typing = setTimeout(run, 180) }
async function find(args, move) {
  cancel('search')
  const f = S.find = { args, busy: true, results: S.find?.results }
  S.moved = false
  if (S.view !== 'find') go('find', false); else render()
  if (mobile.matches && document.activeElement === $('q')) size('full')
  try {
    f.results = (await api('search', { ...args, near: here(), limit: 30 }, 'search')).results
    f.error = null
    if (S.view === 'find' && f.results.length && (move || !f.results.some(inView))) { if (move) size('half'); fit(f.results.slice(0, 12)) }
  } catch (e) {
    if (stale(e)) return
    f.error = errText(e); f.results = null
  }
  if (S.find !== f) return
  f.busy = false
  render()
}
function openPlace(p) { S.place = p; go('place'); show(p) }
async function openPoint(p) {
  const place = { ...p, busy: true }
  S.place = place
  go('place')
  try {
    const r = await api('reverse', p, 'reverse')
    Object.assign(place, { name: r.address || r.road, sub: r.address && r.road, nearest: r.nearest || [] })
  } catch (e) { if (stale(e)) return; place.error = errText(e) }
  place.busy = false
  if (S.place === place) render()
}

function startRoute(ends) {
  S.routing = true
  if (ends) S.ends = { ...S.ends, ...ends }
  S.editing = null
  go('route', false)
  if (S.ends.from && S.ends.to) loadRoute()
  else edit(S.ends.from ? 'to' : 'from')
}
function edit(k) {
  S.editing = k; S.ideas = null
  if (S.view !== 'route') go('route', false)
  render()
  $(k).focus(); $(k).select()
}
function setEnd(k, p) {
  cancel('ideas')
  S.ends[k] = p; S.editing = null; S.ideas = null
  S.route = null
  const other = k === 'from' ? 'to' : 'from'
  if (!S.ends[other]) return edit(other)
  if (document.activeElement === $(k)) $(k).blur()
  loadRoute()
}
async function pickPoint(k, p) {
  const end = { ...p }
  setEnd(k, end)
  try { const r = await api('reverse', p, 'name-' + k); end.name = r.address || r.road; if (S.ends[k] === end) render() } catch { /* the point works without a name */ }
}
function myPlace(k) {
  if (!navigator.geolocation) return toast(t('noGeo'))
  navigator.geolocation.getCurrentPosition(({ coords: c }) => {
    const [w, so, e, n] = S.bbox
    if (c.longitude < w || c.longitude > e || c.latitude < so || c.latitude > n) return toast(t('outside'))
    setEnd(k, { lat: c.latitude, lon: c.longitude, mine: true })
  }, () => toast(t('noGeo')), { enableHighAccuracy: true, timeout: 10000 })
}
async function ideas(k, query) {
  S.editing = k
  if (S.view !== 'route') go('route', false)
  if (!query) { cancel('ideas'); S.ideas = null; return render() }
  const cur = S.ideas = { busy: true, results: S.ideas?.results, query }
  render()
  if (mobile.matches) size('full')
  try { cur.results = (await api('search', { query, near: here(), limit: 10 }, 'ideas')).results } catch (e) { if (stale(e)) return; cur.error = errText(e); cur.results = null }
  if (S.ideas !== cur) return
  cur.busy = false
  render()
}
/* ---------- cities ---------- */
async function loadCities() {
  try { S.cities = await api('cities', { query: S.cityQ, limit: 1000 }, 'cities'); S.cities.error = null }
  catch (e) { if (stale(e)) return; S.cities = { installed: [], installing: [], available: [], error: errText(e) } }
  const done = S.wanted && S.cities.installed.find(c => c.id === S.wanted)
  if (done) { S.wanted = null; toast(t('installed', { c: done.name })); if (S.view === 'cities') return openCity(done.id) }
  paintCities()
  clearTimeout(loadCities.next)
  if (S.cities.installing.some(c => !c.error)) loadCities.next = setTimeout(loadCities, 1000)
}
function paintCities() {
  if (S.view !== 'cities' || !$('cities')) return
  const key = $('cities').contains(document.activeElement) && document.activeElement.dataset.k
  $('cities').replaceChildren(...cityRows().flat(3).filter(Boolean))
  if (key) [...$('cities').querySelectorAll('[data-k]')].find(e => e.dataset.k === key)?.focus({ preventScroll: true })
}
function cityRows() {
  const c = S.cities
  if (!c) return busy(t('loading'))
  if (c.error) return [problem(c.error, loadCities)]
  const row = (x, sub, onclick, end) => h('button', { type: 'button', class: 'row', 'data-k': 'c' + x.id, disabled: !onclick, onclick }, h('span', {}, h('b', {}, x.name), sub), end)
  const working = c.installing.some(x => !x.error)
  return [
    list(c.installing.map(x => x.error ? row(x, h('small', {}, t('notInstalled', { e: x.error })), () => install(x), icon('get', 'get'))
      : row(x, [h('small', { role: 'status' }, t(x.stage, { n: x.percent })), h('progress', { 'aria-label': x.name, max: 100, value: x.stage === 'download' ? x.percent : null })]))),
    c.installed.length > 0 && !S.cityQ && [h('h3', {}, t('onDevice')), list(c.installed.map(x => row(x, null, () => openCity(x.id))))],
    c.available.length > 0 ? [h('h3', {}, t('canAdd')), list(c.available.filter(x => !c.installing.some(i => i.id === x.id))
      .map(x => row(x, h('small', {}, t('mb', { n: x.download_mb })), working ? null : () => install(x), icon('get', 'get'))))] : h('p', { class: 'msg', role: 'status' }, t('empty')),
  ]
}
async function install(c) {
  S.wanted = c.id
  try { await api('install_city', { city: c.id }, 'install') } catch (e) { S.wanted = null; toast(errText(e)) }
  loadCities()
}
function showCities() {
  if (S.kind) disarm()
  if (S.routing) endRoute()
  S.cityQ = ''; S.cities = null
  go('cities'); size('full'); loadCities()
}
async function openCity(id) {
  try {
    const res = await fetch('/api/health?city=' + encodeURIComponent(id), { signal: AbortSignal.timeout(5000) }), info = await res.json()
    if (!res.ok) throw new Error(info.error)
    for (const k of Object.keys(running)) cancel(k)
    store.set('city', id)
    Object.assign(S, { city: id, area: info.area, version: info.version, bbox: info.bbox, center: info.center, reports: new Map(), find: null, place: null, report: null, prev: 'home', ends: { from: null, to: null }, route: null, routing: false })
  } catch (e) { return toast(errText(e)) }
  $('q').value = ''
  const [w, so, e, n] = S.bbox
  map.setMaxBounds(null)
  map.jumpTo({ center: S.center, zoom: 12 })
  map.panBy([0, $('map').offsetHeight / 2 - aim()[1]], { duration: 0 }) // keep the city above the sheet
  map.setMaxBounds([[w - 0.5, so - 0.3], [e + 0.5, n + 0.3]])
  relabel(); go('home', false); poll()
}

/* ---------- telling the makers about a problem ---------- */
const REPO = 'https://github.com/Lameda12/map2log', MAIL = 'asabitt29@gmail.com'
function tellUs() {
  const version = 'map2log ' + (S.version || ''), where = 'Web page' + (S.area ? ', ' + S.area : '')
  const issue = REPO + '/issues/new?' + new URLSearchParams({ template: 'problem.yml', where, version })
  // The makers read this, so it stays in English. Nothing is sent until the person sends it.
  const letter = `Hi,\n\nI found a problem in map2log.\n\nWhat went wrong:\n\n\nMy idea for a fix, or how I can help (optional):\n\n\nWhere: ${where}\nVersion: ${version}\n`
  const mail = `mailto:${MAIL}?subject=${encodeURIComponent('map2log: problem found')}&body=${encodeURIComponent(letter.replace(/\n/g, '\r\n'))}`
  return [h('h3', {}, t('problem')), h('p', { class: 'sub' }, t('problemSub')),
    h('div', { class: 'acts' }, h('a', { class: 'btn', href: issue, target: '_blank', rel: 'noopener' }, t('github')), h('a', { class: 'btn', href: mail }, t('email')))]
}

/* ---------- picking a language ---------- */
function showLangs() {
  if (S.kind) disarm()
  if (S.routing) endRoute()
  go('langs'); size('full')
}
const leaveLangs = () => S.city ? go('home') : showCities()
async function pickLang(l) {
  const first = !added().includes(l)
  try { await loadLang(l) } catch (e) { return toast(t('notInstalled', { e: errText(e) })) }
  store.set('langs', [...added(), l].join()); store.set('lang', l)
  leaveLangs(); relabel()
  if (first) toast(t('installed', { c: LANGS[l] }))
}
const langRow = l => h('button', { type: 'button', class: 'row', lang: l, 'data-k': 'l' + l, 'aria-current': l === lang ? 'true' : null, onclick: () => pickLang(l) }, h('span', {}, h('b', {}, LANGS[l])), added().includes(l) ? null : icon('get', 'get'))

const reportKey = () => [...S.reports.keys()].sort().join()
async function loadRoute() {
  const { from, to } = S.ends
  if (!from || !to) return
  const r = S.route = { busy: true }
  size('half'); render(); drawRoute()
  const arg = p => p.id || { lat: p.lat, lon: p.lon }
  try {
    r.data = await api('route', { from: arg(from), to: arg(to), mode: S.mode, geometry: true }, 'route')
    r.key = reportKey(); r.at = Date.now()
  } catch (e) { if (stale(e)) return; r.error = errText(e, 'noRoute') }
  if (S.route !== r) return
  r.busy = false
  render(); drawRoute()
  if (S.view === 'route' && document.activeElement === document.body) $('body').querySelector('h2')?.focus({ preventScroll: true })
  if (r.data && S.view === 'route') fit(r.data.geometry?.length ? r.data.geometry : [from, to])
}
function endRoute() {
  cancel('route'); cancel('ideas')
  Object.assign(S, { routing: false, route: null, editing: null, ideas: null, ends: { from: null, to: null } })
  drawRoute(); go('home', false); $('q').focus()
}

const setReports = list => { S.reports = new Map(list.filter(r => r.expires_at > Date.now() / 1000).map(r => [r.id, r])) }
async function poll() {
  if (document.hidden || !S.city) return
  const before = JSON.stringify([...S.reports.values()]), bad = S.reportsErr
  try {
    setReports((await api('reports', { bbox: S.bbox }, 'reports')).reports)
    S.reportsAt = Date.now() / 1000; S.reportsErr = false
  } catch (e) { if (stale(e)) return; S.reportsErr = true }
  if (before !== JSON.stringify([...S.reports.values()]) || bad !== S.reportsErr || S.view === 'home') {
    // Other views do not show reports; redrawing them could disturb someone typing a note.
    if (['home', 'route', 'report'].includes(S.view)) render(); else drawSigns()
  }
}
function openReport(id) { S.report = id; go('report'); const r = S.reports.get(id); if (r && !inView(r)) fit([r], 15) }
function arm(kind) {
  S.kind = kind; S.note = ''
  go('kinds')
}
function disarm() { S.kind = null; S.sending = false; goBack() }
async function sendReport(p) {
  if (S.sending) return
  S.sending = true; render()
  try {
    const r = await api('report', { kind: S.kind, ...p, ...(S.note.trim() && { note: S.note.trim() }) }, 'report')
    cancel('reports')
    S.reports.set(r.id, r)
    S.kind = null; S.sending = false
    openReport(r.id); toast(t('sent'))
  } catch (e) { S.sending = false; render(); toast(errText(e)) }
}
async function vote(id, yes) {
  if (S.voted.has(id)) return
  S.voted.add(id); render()
  try {
    const r = await api('vote_report', { id, still_there: yes }, 'vote')
    cancel('reports')
    if (r.removed) { S.reports.delete(id); if (S.view === 'report' && S.report === id) goBack(); toast(t('removed')) }
    else { S.reports.set(id, r); toast(t('voted')) }
  } catch (e) { S.voted.delete(id); toast(errText(e)) }
  render()
}

/* ---------- views: each returns the children of the panel ---------- */
const title = text => h('h2', { tabindex: -1 }, text)
const head = (text, sub, back, lead) => h('div', { class: 'head' }, back && h('button', { type: 'button', class: 'ico', 'aria-label': t('back'), 'data-k': 'back', onclick: back }, icon('back')), h('div', {}, title(text), sub && h('p', { class: 'sub' }, sub)), lead)
const busy = text => [h('div', { class: 'busy' }), h('p', { class: 'sub' }, text)]
const problem = (text, retry) => h('div', { class: 'msg', role: 'alert' }, h('p', {}, text), retry && btn(t('retry'), retry))
const list = (items, cls = '') => h('ul', { class: 'list ' + cls }, items.map(i => h('li', {}, i)))
const placeRow = (p, onclick) => h('button', { type: 'button', class: 'row', 'data-row': p.id, 'data-k': p.id, onclick,
  onmouseenter: () => hot(p.id, true), onmouseleave: () => hot(p.id, false), onfocus: () => hot(p.id, true), onblur: () => hot(p.id, false) },
  h('span', {}, h('b', {}, nameOf(p)), h('small', {}, [p.category && p.category !== 'address' && cat(p.category), p.address !== nameOf(p) && p.address].filter(Boolean).join(', '))), p.distance_m != null && h('em', {}, dist(p.distance_m)))
const reportRow = r => h('button', { type: 'button', class: 'row', 'data-k': 'r' + r.id, onclick: () => openReport(r.id) }, sign(r.kind),
  h('span', {}, h('b', {}, kindName(r.kind)), h('small', {}, [r.road, r.note].filter(Boolean).join('. '))), h('em', {}, ago(r.created_at)))
const staleNote = () => S.reportsErr && h('p', { class: 'msg', role: 'alert' }, t('stale', { t: S.reportsAt ? ago(S.reportsAt) : t('never') }))

const views = {
  langs() {
    const known = l => navigator.languages.some(n => n.split('-')[0] === l) // these come first
    const more = Object.keys(LANGS).filter(l => !added().includes(l)).sort((a, b) => known(b) - known(a))
    return [head(t('language'), t('langSub'), leaveLangs), list(added().map(langRow)), more.length > 0 && [h('h3', {}, t('canAdd')), list(more.map(langRow))]]
  },
  cities() {
    const type = e => { S.cityQ = e.target.value.trim(); typed(loadCities) }
    return [head(t(S.city ? 'cities' : 'firstCity'), t('citySub'), S.city && (() => go('home'))),
      !S.city && suggested() && langRow(suggested()),
      h('input', { class: 'box', type: 'search', value: S.cityQ, placeholder: t('cityFind'), 'aria-label': t('cityFind'), autocomplete: 'off', spellcheck: 'false', 'data-k': 'cityQ', oninput: type }),
      h('div', { id: 'cities' }, cityRows().flat(3).filter(Boolean))]
  },
  home() {
    const rs = [...S.reports.values()].sort((a, b) => b.created_at - a.created_at)
    return [title(t('nearby')), h('div', { class: 'cats', style: 'margin-top:14px' }, Object.keys(en.shortcuts).map(c => h('button', { type: 'button', 'data-k': c, onclick: () => { $('q').value = own('shortcuts', c); find({ category: c }, true) } }, icon(c), own('shortcuts', c)))),
      h('h3', {}, t('reports')), staleNote(), rs.length ? list(rs.map(reportRow)) : !S.reportsErr && h('p', { class: 'sub' }, t('noReports')), tellUs()]
  },
  find() {
    const { args, busy: wait, results, error } = S.find
    if (error) return [problem(error, () => find(args))]
    if (!results) return busy(t('loading'))
    return [wait && h('div', { class: 'busy' }), h('div', { role: 'status' }, results.length ? [title(t('found', { n: results.length })), h('p', { class: 'sub' }, t('foundSub'))] : wait ? t('loading') : t('empty')),
      S.moved && h('div', { class: 'acts' }, btn(t('again'), () => find(args))), list(results.map(p => placeRow(p, () => openPlace(p))))]
  },
  place() {
    const p = S.place, web = p.website && webHref(p.website)
    const facts = [
      p.address && p.address !== nameOf(p) && [t('address'), p.address],
      p.phone && [t('phone'), p.phone.split(/[;,]/).map(x => x.trim()).filter(Boolean).map(x => { const href = telHref(x); return h('div', {}, href ? h('a', { href }, x) : x) })],
      p.hours && [t('hours'), hours(p.hours).map(x => h('div', {}, x))],
      p.website && [t('website'), web ? h('a', { href: web, target: '_blank', rel: 'noopener noreferrer nofollow' }, p.website.replace(/^https?:\/\/(www\.)?|\/$/g, '')) : p.website],
    ].filter(Boolean)
    const real = p.id && !['address', 'street', 'building'].includes(p.category)
    return [head(p.busy ? t('point') : nameOf(p), p.category ? cat(p.category) : p.sub, goBack), p.busy && busy(t('loading')),
      h('div', { class: 'acts' }, btn(t('dirHere'), () => startRoute({ to: p }), true), btn(t('dirFrom'), () => startRoute({ from: p }))),
      p.error && problem(p.error, () => openPoint({ lat: p.lat, lon: p.lon })),
      facts.length > 0 && h('dl', {}, facts.map(([k, v]) => h('div', {}, h('dt', {}, k), h('dd', {}, v)))),
      real && !p.phone && !p.hours && !p.website && h('p', { class: 'sub' }, t('noInfo')),
      p.nearest?.length > 0 && [h('h3', {}, t('around')), list(p.nearest.map(n => placeRow(n, () => openPlace(n))))]]
  },
  route() {
    const mine = k => h('button', { type: 'button', class: 'row', 'data-k': 'mine', onclick: () => myPlace(k) }, h('span', {}, h('b', {}, t('mine'))))
    if (S.editing) {
      const k = S.editing, i = S.ideas
      return [h('p', { class: 'sub' }, t('pick')), i?.busy && h('div', { class: 'busy' }), i?.error && problem(i.error, () => ideas(k, i.query)),
        i?.results && !i.results.length && !i.busy && h('p', { class: 'msg', role: 'status' }, t('empty')),
        list([...(i?.results || []).map(p => placeRow(p, () => setEnd(k, p))), mine(k)])]
    }
    const r = S.route
    if (!r) return [h('p', { class: 'sub' }, t('pick'))]
    if (r.busy) return busy(t('routing'))
    if (r.error) return [problem(r.error, loadRoute)]
    const d = r.data, late = Math.round((d.delay_s || 0) / 60) > 0
    const at = new Date(r.at + d.duration_s * 1000).toLocaleTimeString(lang, { hour: 'numeric', minute: '2-digit' })
    return [h('div', { class: 'eta', role: 'status' }, title(dur(d.duration_s)), h('span', {}, dist(d.distance_m)), h('span', { class: 'sub' }, t('arrive', { t: at }))),
      late && h('p', { class: 'late' }, t('delay', { t: dur(d.delay_s) })),
      r.key !== reportKey() && h('div', { class: 'msg', role: 'status' }, h('p', {}, t('changed')), btn(t('update'), loadRoute)),
      d.reports_on_route?.length > 0 && [h('h3', {}, t('onRoute')), list(d.reports_on_route.map(reportRow))],
      h('h3', {}, t('steps')), h('ol', { class: 'list steps' }, (d.steps || []).map((x, i) => h('li', {}, h('button', { type: 'button', class: 'row', 'data-k': 's' + i, onclick: () => { if (mobile.matches) size('half'); fit([x], 17) } },
        turn(x), h('span', {}, h('b', {}, stepText(x)), x.road && h('small', {}, x.road)), x.maneuver !== 'arrive' && h('em', {}, dist(x.distance_m))))))]
  },
  kinds() {
    if (!S.kind) return [head(t('what'), t('whatSub'), goBack), h('div', { class: 'kinds' }, KINDS.map(k => h('button', { type: 'button', 'data-k': k, onclick: () => arm(k) }, sign(k), t(k)))), tellUs()]
    return [head(t(S.kind), S.sending ? t('sending') : t('whereTap'), null, sign(S.kind)),
      h('div', { class: 'acts' }, btn(t('placeHere'), () => sendReport(here()), true, { disabled: S.sending }), btn(t('cancel'), disarm)),
      h('label', { class: 'note' }, t('note'), h('input', { maxlength: 200, value: S.note, 'data-k': 'note', autocomplete: 'off', oninput: e => { S.note = e.target.value } }))]
  },
  report() {
    const r = S.reports.get(S.report)
    if (!r) return [head(t('removed'), null, goBack)]
    const done = S.voted.has(r.id)
    return [head(kindName(r.kind), [r.road, ago(r.created_at)].filter(Boolean).join(', '), goBack, sign(r.kind)),
      r.note && h('p', {}, r.note), r.speed_kmh != null && h('p', {}, t('speed', { n: r.speed_kmh })),
      h('div', { class: 'acts' }, btn(t('still'), () => vote(r.id, true), true, { disabled: done }), btn(t('gone'), () => vote(r.id, false), false, { disabled: done })),
      h('p', { class: 'sub' }, t('votes', { a: r.confirms, b: r.denies }))]
  },
}
const stepText = x => x.maneuver === 'arrive' ? t('arriveStep') : x.maneuver === 'roundabout' && x.exit ? t('roundaboutN', { n: x.exit }) : own('text', x.maneuver) || x.instruction
const ANGLE = { depart: 0, straight: 0, slight_left: -40, left: -90, sharp_left: -135, slight_right: 40, right: 90, sharp_right: 135 }
function turn(x) {
  const draw = (...kids) => s('svg', { viewBox: '0 0 24 24', 'aria-hidden': 'true' }, ...kids)
  if (x.maneuver === 'arrive') return draw(s('path', { d: 'M6 21V4h12l-3 4 3 4H6' }))
  if (x.maneuver === 'uturn') return draw(s('path', { d: 'M17 21V9a5 5 0 0 0-10 0v8M3 13l4 4 4-4' }))
  if (x.maneuver === 'roundabout') { const n = s('text', { x: 12, y: 16 }); n.textContent = x.exit || ''; return draw(s('circle', { cx: 12, cy: 12, r: 9 }), n) }
  const a = ANGLE[x.maneuver] ?? 0
  return draw(s('path', { d: a ? 'M12 21v-9' : 'M12 21V12' }), s('path', { d: 'M12 12V3M8 7l4-4 4 4', transform: `rotate(${a} 12 12)` }))
}

/* ---------- render ---------- */
function render() {
  const key = document.activeElement?.dataset?.k, wasIn = $('body').contains(document.activeElement)
  $('body').replaceChildren(...views[S.view]().flat(3).filter(Boolean))
  if (wasIn && key) [...$('body').querySelectorAll('[data-k]')].find(e => e.dataset.k === key && !e.disabled)?.focus({ preventScroll: true })
  if (wasIn && document.activeElement === document.body) $('body').querySelector('h2')?.focus({ preventScroll: true })
  document.body.classList.toggle('routing', S.routing)
  document.body.classList.toggle('armed', !!S.kind)
  document.body.classList.toggle('nocity', !S.city)
  $('find').hidden = S.routing; $('ends').hidden = !S.routing
  $('clear').hidden = !$('q').value
  for (const k of ['from', 'to']) if (document.activeElement !== $(k) || !S.editing) { const p = S.ends[k]; $(k).value = p ? (p.mine ? t('mine') : nameOf(p)) : '' }
  for (const b of document.querySelectorAll('[data-mode]')) b.setAttribute('aria-pressed', b.dataset.mode === S.mode)
  drawPins(); drawSigns(); layout()
}
function layout() {
  const root = document.documentElement.style
  root.setProperty('--barh', $('bar').offsetHeight + 'px')
  root.setProperty('--sheet', $('panel').offsetHeight + 'px')
  $('aim').hidden = !S.kind && !map.getCanvas().matches(':focus-visible')
  const [x, y] = aim()
  $('aim').style.left = x + 'px'; $('aim').style.top = y + 'px'
}
new ResizeObserver(layout).observe($('panel'))
addEventListener('resize', layout)

function relabel() {
  document.documentElement.lang = lang
  document.title = S.city ? 'map2log. ' + t('title', { c: S.area }) : 'map2log'
  $('city').textContent = S.area; $('city').hidden = !S.city; $('city').setAttribute('aria-label', `${t('cities')}: ${S.area}`)
  const name = (id, key) => { $(id).setAttribute('aria-label', t(key)); $(id).title = t(key) }
  name('clear', 'clear'); name('go', 'directions'); name('swap', 'swap'); name('quit', 'quit'); name('grab', 'sheet')
  for (const [id, k] of [['q', 'search'], ['from', 'from'], ['to', 'to']]) { $(id).placeholder = t(k); $(id).setAttribute('aria-label', t(k)) }
  $('lang').textContent = LANGS[lang]; $('lang').setAttribute('aria-label', `${t('language')}: ${LANGS[lang]}`); $('modes').setAttribute('aria-label', t('modes'))
  $('report').textContent = t('report')
  map.getCanvas().setAttribute('aria-label', t('title', { c: S.area }))
  for (const b of document.querySelectorAll('[data-mode]')) b.textContent = t(b.dataset.mode)
  for (const [c, k] of [['zoom-in', 'zoomIn'], ['zoom-out', 'zoomOut'], ['geolocate', 'mine']]) { const b = document.querySelector('.maplibregl-ctrl-' + c); if (b) { b.title = t(k); b.setAttribute('aria-label', t(k)) } }
  if (S.find?.args.category) $('q').value = own('shortcuts', S.find.args.category)
  labelMap()
  render()
}

/* ---------- controls ---------- */
const SIZES = ['peek', 'half', 'full']
function size(v) { $('panel').dataset.size = v; $('grab').setAttribute('aria-expanded', v === 'full'); layout() }
let dragY = null, dragged = false
$('grab').addEventListener('pointerdown', e => { dragY = e.clientY; dragged = false; $('grab').setPointerCapture(e.pointerId) })
$('grab').addEventListener('pointerup', e => {
  const d = e.clientY - dragY
  if (Math.abs(d) > 24) { dragged = true; size(SIZES[Math.max(0, Math.min(2, SIZES.indexOf($('panel').dataset.size) + (d < 0 ? 1 : -1)))]) }
})
$('grab').addEventListener('click', () => { if (!dragged) size($('panel').dataset.size === 'half' ? 'full' : 'half'); dragged = false })

$('clear').append(icon('close')); $('go').append(icon('route')); $('swap').append(icon('swap-ends')); $('quit').append(icon('close'))
const query = () => $('q').value.trim()
$('q').addEventListener('input', () => {
  $('clear').hidden = !$('q').value
  if (!query()) { clearTimeout(typing); cancel('search'); S.find = null; return go('home', false) }
  typed(() => find({ query: query() }))
})
$('find').addEventListener('submit', e => { e.preventDefault(); clearTimeout(typing); if (query()) { find({ query: query() }, true); if (mobile.matches) $('q').blur() } })
$('clear').addEventListener('click', () => { $('q').value = ''; $('q').dispatchEvent(new Event('input')); $('q').focus() })
$('go').addEventListener('click', () => startRoute(S.view === 'place' ? { to: S.place } : null))
for (const k of ['from', 'to']) {
  $(k).addEventListener('focus', () => { if (S.editing !== k || S.view !== 'route') { S.editing = k; S.ideas = null; if (S.view === 'route') render(); else go('route', false); $(k).select() } })
  $(k).addEventListener('input', () => typed(() => ideas(k, $(k).value.trim())))
}
$('ends').addEventListener('submit', e => e.preventDefault())
$('ends').addEventListener('keydown', e => { if (e.key === 'Enter' && e.target.matches('input') && S.ideas?.results?.[0] && !S.ideas.busy) { e.preventDefault(); setEnd(e.target.id, S.ideas.results[0]) } })
$('swap').addEventListener('click', () => { S.ends = { from: S.ends.to, to: S.ends.from }; S.route = null; S.editing = null; go('route', false); drawRoute(); loadRoute() })
$('quit').addEventListener('click', endRoute)
$('modes').addEventListener('click', e => { const m = e.target.dataset.mode; if (m) { S.mode = m; S.editing = null; if (S.view !== 'route') go('route', false); render(); loadRoute() } })
$('lang').addEventListener('click', () => S.view === 'langs' ? leaveLangs() : showLangs())
$('report').addEventListener('click', () => { if (!['place', 'report', 'kinds'].includes(S.view)) S.prev = S.view; go('kinds') })

addEventListener('keydown', e => {
  const down = { ArrowDown: 1, ArrowUp: -1 }[e.key], el = document.activeElement
  if (down && (el.matches('#bar input') || el.matches('.row'))) {
    const rows = [...$('body').querySelectorAll('.row')], i = rows.indexOf(el) + down
    if (i < 0 && el.matches('.row')) $(S.routing ? S.editing || 'from' : 'q').focus(); else if (rows[i]) rows[i].focus()
    e.preventDefault()
  } else if (e.key === 'Escape') {
    if (S.kind) disarm()
    else if (S.view === 'route' && S.editing && S.ends.from && S.ends.to) { S.editing = null; el.blur(); render(); if (!S.route) loadRoute() }
    else if (S.routing && S.view === 'route') endRoute()
    else if (S.view === 'find') { $('clear').click() }
    else if (S.view !== 'home') goBack()
  }
})

/* ---------- start ---------- */
relabel()
loadBase()
$('city').onclick = showCities
await loadCities()
const have = S.cities.installed.map(c => c.id)
if (S.cities.error) { poll(); S.reportsErr = true; render() }
else if (!have.length) showCities()
else {
  const last = store.get('city')
  await openCity(have.includes(last) ? last : have[0])
}
setInterval(poll, 15000)
document.addEventListener('visibilitychange', poll)
