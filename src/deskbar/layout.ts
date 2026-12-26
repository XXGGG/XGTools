/**
 * Dock 栏的尺寸和放大算法，窗口和设置页的小样共用。
 *
 * 全部按「沿着栏的方向」算一条线上的位置：靠上靠下时这条线是横的，靠左靠右时是竖的。
 *
 * 放大照苹果的做法：离鼠标越近放得越大，旁边的跟着让开；
 * 整条栏往两边长，但**鼠标底下那一点不动**，不然图标会从手底下溜走。
 */
import type { DeskSide, DeskStyle } from '@/lib/deskbar'

export type Metrics = ReturnType<typeof metrics>
export const isUpright = (side: DeskSide) => side === 'left' || side === 'right'

/** 决定一条栏长什么样的几个数 */
export type Shape = { size: number; gap: number; padX: number; padY: number; radius: number }

/** padX / padY 是眼睛看到的左右、上下边距，竖过来以后哪个算两头、哪个算两侧要对调 */
export function metrics({ size, gap, padX, padY, radius }: Shape, style: DeskStyle, side: DeskSide = 'bottom') {
  const [ends, pad] = isUpright(side) ? [padY, padX] : [padX, padY]
  const thick = size + pad * 2
  return {
    size, gap, ends, pad,
    /** 底板有多厚 */
    thick,
    radius: thick / 2 * radius / 100,
    /** 两组图标之间空多少（不含图标自己的间距） */
    split: style === 'island' ? ends * 2 + 12 - gap : style === 'bare' ? size * 0.42 : size * 0.36,
  }
}

export type Layout = {
  /** 每个图标从哪开始、多大 */
  cells: { x: number; w: number }[]
  /** 底板：一整块，或者一组一座岛 */
  panels: { x: number; w: number }[]
  /** 分割线在哪 */
  lines: number[]
}

/** 影响到旁边几个 */
export const REACH = 2.6

/** 图标太多放不下时，最大能用多大的图标。连放大时往两头长出去的也算上，免得头尾被屏幕切掉 */
export function fitSize(s: Shape, counts: number[], style: DeskStyle, side: DeskSide, zoom: number, room: number) {
  const n = counts.reduce((a, b) => a + b, 0)
  let size = s.size
  while (size > 20) {
    const m = metrics({ ...s, size }, style, side)
    if (n * (size + m.gap) + Math.max(0, counts.length - 1) * m.split + m.ends * 2 - m.gap + size * zoom * REACH <= room) break
    size--
  }
  return size
}

/**
 * @param counts 每组几个图标，空的组不要传进来
 * @param center 整条栏的中线
 * @param mouse  鼠标在哪；null = 不放大
 * @param zoom   鼠标正下方那个放大到几倍再减一（0.5 = 1.5 倍），已经乘好进出的过渡
 */
export function layout(counts: number[], m: Metrics, style: DeskStyle, center: number, mouse: number | null, zoom: number): Layout {
  /** 每个图标在第几组 */
  const of = counts.flatMap((c, g) => Array<number>(c).fill(g))
  const n = of.length
  const cell = m.size + m.gap
  const total = n * cell + Math.max(0, counts.length - 1) * m.split + m.ends * 2 - m.gap
  const left = center - total / 2
  const half = m.gap / 2
  // 不放大时每格从哪开始（格 = 图标 + 两侧各半个间距）
  const restX = (i: number) => left + m.ends - half + i * cell + of[i] * m.split

  const grow = Array.from({ length: n }, (_, i) => {
    if (mouse === null || !zoom) return 0
    const d = Math.abs(mouse - (restX(i) + cell / 2)) / cell
    return d < REACH ? m.size * zoom * Math.cos((d / REACH) * (Math.PI / 2)) ** 2 : 0
  })

  // 鼠标前面一共长出来多少：前面的整格算全部，鼠标正压着的那格按压在哪个位置算
  let before = 0
  if (mouse !== null) for (let i = 0; i < n; i++) before += grow[i] * Math.min(1, Math.max(0, (mouse - restX(i)) / cell))

  const cells: Layout['cells'] = []
  let x = left - before
  const start = x
  x += m.ends - half
  const lines: number[] = []
  for (let i = 0; i < n; i++) {
    if (i && of[i] !== of[i - 1]) { lines.push(x + m.split / 2); x += m.split }
    const w = m.size + grow[i]
    cells.push({ x: x + half, w })
    x += w + m.gap
  }
  const end = x - half + m.ends

  if (style === 'bare' || !n) return { cells, panels: [], lines: [] }
  if (style === 'glass') return { cells, panels: [{ x: start, w: end - start }], lines }
  const cut = 6, from = [start, ...lines.map(l => l + cut)], to = [...lines.map(l => l - cut), end]
  return { cells, panels: from.map((x, k) => ({ x, w: to[k] - x })), lines: [] }
}
