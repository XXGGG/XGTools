// 提示词词库几个项目共用同一份，总词库是本项目这份。平时改这里；在别的项目里改了也行，跑一下就收进总词库：
// pnpm words
//   改过的那份版本号加一、写上修改时间，别的项目换成一样的；谁也没改过，就把旧的换成最新的。
//   pnpm words --dry            只看会怎么换，不写
//   pnpm words --from <项目名>   两边都改过、对不上时，指定以谁为准（一般是总词库）
// 哪些项目：和本项目放在同一个文件夹里、下面两种位置有词库的都算。
import { createHash } from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const SPOTS = [
  ['src/lib/prompt/promptData.ts', 'src/lib/prompt/promptSynonyms.ts'],
  ['src/data/prompt-data.ts', 'src/data/prompt-synonyms.ts'],
]
const args = process.argv.slice(2)
const dry = args.includes('--dry')
const from = args.includes('--from') ? args[args.indexOf('--from') + 1] : ''
const die = (s) => { console.error(s); process.exit(1) }

const HEAD = /^(?:\/\/.*\n)*export const promptLib = (\{.*\})\n+/
/** 图标的写法各项目不一样，比较和存放时先换成同一种 */
const plain = s => s.replace(/icon: '(?:icon-\[tabler--([\w-]+)\]|i-tabler-([\w-]+))'/g, (_, a, b) => `icon: 'icon-[tabler--${a || b}]'`)
const hashOf = (...s) => createHash('sha1').update(s.join('\0')).digest('hex').slice(0, 8)
function wordsOf(body) {
  const out = new Map()
  for (const m of body.matchAll(/label: '((?:\\.|[^'\\])*)',\s*value: '((?:\\.|[^'\\])*)'/g))
    out.set(m[2].replace(/\\(.)/g, '$1'), m[1].replace(/\\(.)/g, '$1'))
  return out
}

function load(root) {
  for (const [d, s] of SPOTS) {
    const file = path.join(root, d), syn = path.join(root, s)
    if (!fs.existsSync(file) || !fs.existsSync(syn))
      continue
    const raw = fs.readFileSync(file, 'utf8'), rawSyn = fs.readFileSync(syn, 'utf8')
    const text = raw.replace(/\r\n/g, '\n'), head = text.match(HEAD)
    const body = plain(head ? text.slice(head[0].length) : text), synBody = rawSyn.replace(/\r\n/g, '\n')
    // eslint-disable-next-line no-new-func
    const lib = head ? new Function(`return ${head[1]}`)() : { version: 0, updated: '', words: 0, hash: '' }
    return { name: path.basename(root), file, syn, body, synBody, lib, raw, rawSyn, hash: hashOf(body, synBody), uno: text.includes('\'i-tabler-') }
  }
}

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..'), home = path.dirname(root)
/** 总词库 */
const MAIN = path.basename(root)
const all = fs.readdirSync(home, { withFileTypes: true }).filter(d => d.isDirectory()).map(d => load(path.join(home, d.name))).filter(Boolean)
if (!all.length)
  die('没找到词库')

// ---------- 以谁为准 ----------
const top = Math.max(...all.map(p => p.lib.version))
const edited = all.filter(p => p.hash !== p.lib.hash)
let src
if (from) {
  src = all.find(p => p.name.toLowerCase() === from.toLowerCase()) ?? die(`没有叫 ${from} 的项目：${all.map(p => p.name).join('、')}`)
}
else if (edited.length) {
  const kinds = new Set(edited.map(p => p.hash))
  const stale = edited.filter(p => p.lib.version < top)
  if (kinds.size > 1 || (stale.length && top > 0)) {
    for (const p of edited) console.error(`  ${p.name}：在 v${p.lib.version} 上改过，${wordsOf(p.body).size} 个词`)
    if (edited.length > 1) diff(edited[0], edited[1], console.error)
    die(`这几份各改各的，对不上。先把改动合到总词库 ${MAIN} 里，再跑 pnpm words --from ${MAIN}`)
  }
  src = edited[0]
}
else {
  src = all.find(p => p.lib.version === top)
}

// ---------- 查一遍再写 ----------
const words = wordsOf(src.body), total = [...src.body.matchAll(/\bvalue: '/g)].length
const seen = new Set(), twice = []
for (const m of src.body.matchAll(/\bvalue: '((?:\\.|[^'\\])*)'/g)) {
  const k = m[1].toLowerCase()
  if (seen.has(k)) twice.push(m[1])
  seen.add(k)
}
if (twice.length)
  die(`${src.name} 的词库里有重复的词，没有更新：${twice.join('、')}`)
if (words.size !== total)
  die(`${src.name} 的词库有 ${total - words.size} 个词写法不对，没有更新`)

const fresh = src.hash !== src.lib.hash || (from && src.lib.version < top)
const d = new Date(), p2 = n => String(n).padStart(2, '0')
const lib = fresh
  ? { version: top + 1, updated: `${d.getFullYear()}-${p2(d.getMonth() + 1)}-${p2(d.getDate())} ${p2(d.getHours())}:${p2(d.getMinutes())}`, words: words.size, hash: src.hash }
  : src.lib
const headText = `// 几个项目共用的提示词词库，总词库在 ${MAIN}。改完在项目里跑 pnpm words：版本号和修改时间自动更新，别的项目跟着换成一样的
export const promptLib = { version: ${lib.version}, updated: '${lib.updated}', words: ${lib.words}, hash: '${lib.hash}' }

`

function diff(a, b, say = console.log) {
  const x = wordsOf(a.body), y = wordsOf(b.body)
  const list = (t, l) => l.length && say(`    ${t} ${l.length}：${l.slice(0, 12).join('、')}${l.length > 12 ? ' …' : ''}`)
  list('多了', [...y].filter(([v]) => !x.has(v)).map(([v, l]) => `${l}(${v})`))
  list('少了', [...x].filter(([v]) => !y.has(v)).map(([v, l]) => `${l}(${v})`))
  list('改了中文', [...y].filter(([v, l]) => x.has(v) && x.get(v) !== l).map(([v, l]) => `${x.get(v)} → ${l}`))
}
function put(file, text, old) {
  if (old.includes('\r\n')) text = text.replace(/\n/g, '\r\n')
  if (text === old) return false
  if (!dry) { fs.writeFileSync(`${file}.tmp`, text); fs.renameSync(`${file}.tmp`, file) }
  return true
}

console.log(`词库 v${lib.version}，${lib.updated}，${lib.words} 个词${fresh ? `（以 ${src.name} 为准）` : ''}`)
for (const p of all) {
  const body = p.uno ? src.body.replace(/icon-\[tabler--([\w-]+)\]/g, 'i-tabler-$1') : src.body
  const a = put(p.file, headText + body, p.raw), b = put(p.syn, src.synBody, p.rawSyn)
  console.log(`  ${p.name}：${a || b ? (p.hash === src.hash ? '只更新版本号' : `v${p.lib.version} 换成 v${lib.version}`) : '已经是最新'}`)
  if (p !== src && p.hash !== src.hash) diff(p, src)
}
if (dry)
  console.log('（只是看看，什么都没写）')
