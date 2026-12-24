/**
 * 把 SVG 画成 Windows 的指针文件：不动的出 .cur，会动的出 .ani。
 * 每个文件里带好几个尺寸，系统按屏幕缩放和「指针大小」自己挑，不用拉伸。
 */
import { CURSORS, KITS, cursorSvg, type Cursor, type Kit } from './design'

/**
 * 图形的键 → 注册表里的名字。顺序就是 Windows 指针方案的顺序，不能乱
 * （方案存成一行，用逗号隔开，按位置认）。
 * 抓手和抓住不在里面：Windows 没有这两个位置，浏览器里的抓手是浏览器自带的图。
 */
export const ROLES: [string, string][] = [
  ['arrow', 'Arrow'], ['help', 'Help'], ['progress', 'AppStarting'], ['wait', 'Wait'],
  ['cross', 'Crosshair'], ['text', 'IBeam'], ['pen', 'NWPen'], ['no', 'No'],
  ['ns', 'SizeNS'], ['ew', 'SizeWE'], ['nwse', 'SizeNWSE'], ['nesw', 'SizeNESW'],
  ['move', 'SizeAll'], ['up', 'UpArrow'], ['link', 'Hand'], ['pin', 'Pin'], ['person', 'Person'],
]

const SIZES = [32, 48, 64, 96, 128]
const ANI_SIZES = [32, 48, 64, 96]

/** 一帧：停在动画哪一刻、停多久（单位 1/60 秒） */
type Frame = { t: number; hold: number }

/** 三个球长得一样，转三分之一圈就接上了，不用存一整圈 */
const BALLS: Frame[] = Array.from({ length: 13 }, (_, i) => ({ t: i / 13 / 3, hold: 2 }))
/** 沙子漏得慢，少存几帧；翻身快，存密一点 */
const GLASS: Frame[] = [
  ...Array.from({ length: 18 }, (_, i) => ({ t: (i / 18) * 0.68, hold: 6 })),
  ...Array.from({ length: 25 }, (_, i) => ({ t: 0.68 + ((i + 0.5) / 25) * 0.32, hold: 2 })),
]
const FRAMES: Record<string, Frame[]> = { wait: BALLS, progress: GLASS }

async function pixels(c: Cursor, kit: Kit, size: number, t?: number) {
  const [f, e] = KITS[kit]
  const img = new Image()
  img.src = `data:image/svg+xml,${encodeURIComponent(cursorSvg(c, f, e, { t, size }))}`
  await img.decode()
  const cv = document.createElement('canvas')
  cv.width = cv.height = size
  const x = cv.getContext('2d', { willReadFrequently: true })!
  x.drawImage(img, 0, 0, size, size)
  return x.getImageData(0, 0, size, size).data
}

/** 一张 .cur（多个尺寸）。像素是 32 位 BGRA，从下往上存，后面跟一张 1 位的透明遮罩 */
async function cur(c: Cursor, kit: Kit, sizes: number[], t?: number) {
  const imgs: Uint8Array[] = []
  for (const s of sizes) {
    const px = await pixels(c, kit, s, t)
    const maskRow = Math.ceil(s / 32) * 4
    const b = new Uint8Array(40 + s * s * 4 + maskRow * s)
    const v = new DataView(b.buffer)
    v.setUint32(0, 40, true); v.setInt32(4, s, true); v.setInt32(8, s * 2, true)
    v.setUint16(12, 1, true); v.setUint16(14, 32, true); v.setUint32(20, b.length - 40, true)
    for (let y = 0; y < s; y++) for (let x = 0; x < s; x++) {
      const i = (y * s + x) * 4, row = s - 1 - y, o = 40 + (row * s + x) * 4
      b[o] = px[i + 2]; b[o + 1] = px[i + 1]; b[o + 2] = px[i]; b[o + 3] = px[i + 3]
      if (!px[i + 3]) b[40 + s * s * 4 + row * maskRow + (x >> 3)] |= 0x80 >> (x & 7)
    }
    imgs.push(b)
  }
  const dir = 6 + 16 * sizes.length
  const out = new Uint8Array(dir + imgs.reduce((n, b) => n + b.length, 0))
  const v = new DataView(out.buffer)
  v.setUint16(2, 2, true); v.setUint16(4, sizes.length, true)
  let at = dir
  sizes.forEach((s, i) => {
    const o = 6 + 16 * i
    out[o] = s; out[o + 1] = s
    v.setUint16(o + 4, Math.round(c.hot[0] * s / 512), true)
    v.setUint16(o + 6, Math.round(c.hot[1] * s / 512), true)
    v.setUint32(o + 8, imgs[i].length, true); v.setUint32(o + 12, at, true)
    out.set(imgs[i], at); at += imgs[i].length
  })
  return out
}

function join(parts: Uint8Array[]) {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0))
  let at = 0
  for (const p of parts) { out.set(p, at); at += p.length }
  return out
}
const tag = (s: string) => new TextEncoder().encode(s)
const u32 = (...n: number[]) => new Uint8Array(new Uint32Array(n).buffer)
/** RIFF 的一块：名字、长度、内容，单数长度要补一个字节 */
const chunk = (name: string, body: Uint8Array) =>
  join([tag(name), u32(body.length), body, new Uint8Array(body.length % 2)])

async function ani(c: Cursor, kit: Kit, frames: Frame[]) {
  const icons: Uint8Array[] = []
  for (const f of frames) icons.push(chunk('icon', await cur(c, kit, ANI_SIZES, f.t)))
  const n = frames.length
  return chunk('RIFF', join([
    tag('ACON'),
    chunk('anih', u32(36, n, n, 0, 0, 0, 0, frames[0].hold, 1)),
    chunk('rate', u32(...frames.map(f => f.hold))),
    chunk('LIST', join([tag('fram'), ...icons])),
  ]))
}

/** 做出一只指针的文件 */
export async function buildCursor(k: string, kit: Kit): Promise<{ ext: 'cur' | 'ani'; data: Uint8Array }> {
  const c = CURSORS.find(x => x.k === k)!
  return FRAMES[k]
    ? { ext: 'ani', data: await ani(c, kit, FRAMES[k]) }
    : { ext: 'cur', data: await cur(c, kit, SIZES) }
}

/** 网页里拿来当指针用（预览时试手感） */
export function cssCursor(c: Cursor, kit: Kit) {
  const [f, e] = KITS[kit]
  const [x, y] = c.hot.map(v => Math.round(v * 48 / 512))
  return `url("data:image/svg+xml,${encodeURIComponent(cursorSvg(c, f, e, { id: 'c', size: 48 }))}") ${x} ${y}, auto`
}
