// Every language on the list has a file that says everything English says, with the same blanks.
import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import en, { LANGS } from '../web/lang/en.js'

const dir = new URL('../web/lang/', import.meta.url)
const blanks = s => (s.match(/\{\w+\}/g) || []).sort().join()

test('files and list match', () => {
  const files = fs.readdirSync(dir).filter(f => f.endsWith('.json')).map(f => f.slice(0, -5))
  assert.deepEqual(files.sort(), Object.keys(LANGS).filter(l => l !== 'en').sort())
})
for (const l of Object.keys(LANGS).filter(l => l !== 'en')) test(l, () => {
  const pack = JSON.parse(fs.readFileSync(new URL(l + '.json', dir)))
  for (const table of ['text', 'categories', 'shortcuts']) {
    assert.deepEqual(Object.keys(pack[table]).sort(), Object.keys(en[table]).sort(), table)
    for (const [k, v] of Object.entries(pack[table])) {
      assert.ok(v.trim(), `${k} is empty`)
      assert.equal(blanks(v), blanks(en[table][k]), k)
    }
  }
  assert.equal(Object.keys(pack.days).length, 10)
  // English needs no names for the days: OpenStreetMap already writes them that way.
})
test('the page uses only texts that exist', () => {
  const app = fs.readFileSync(new URL('../web/app.js', import.meta.url), 'utf8')
  for (const [, k] of app.matchAll(/\bt\('(\w+)'/g)) assert.ok(k in en.text, k)
})
