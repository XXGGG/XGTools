/**
 * 桌面边上的 Dock 栏：配置的读写、开关窗口、把拖进来的东西变成一格。
 *
 * 一格可以是软件、文件夹、文件，也可以是网址。分成几组，组和组之间隔开。
 * 画面在 src/deskbar/DeskbarWindow.vue，鼠标和遮挡由 src-tauri/src/deskbar.rs 盯着。
 */
import { emit } from '@tauri-apps/api/event'
import { invoke } from '@tauri-apps/api/core'
import { WebviewWindow } from '@tauri-apps/api/webviewWindow'
import { LazyStore } from '@tauri-apps/plugin-store'
import { ref } from 'vue'

export type DeskItem = {
  id: string
  name: string
  /** 程序 / 文件夹 / 文件的路径，或者网址 */
  target: string
  icon: string
  /** 浅色时换成这张；不填就一直用上面那张 */
  iconLight?: string
  /** 是文件夹：图标跟着文件夹自己的走，在「文件夹图标」里换了，这里也换 */
  dir?: boolean
  /** 图标是自己挑的图，别再跟着换 */
  own?: boolean
}
export type DeskGroup = { id: string; items: DeskItem[] }
/** 整条玻璃 / 一组一座小岛 / 没有底板 */
export type DeskStyle = 'glass' | 'island' | 'bare'
export const DESK_STYLES: DeskStyle[] = ['glass', 'island', 'bare']
/** 靠屏幕哪一边 */
export type DeskSide = 'bottom' | 'top' | 'left' | 'right'
export const DESK_SIDES: DeskSide[] = ['bottom', 'top', 'left', 'right']
/** 一直显示 / 被窗口挡住就让开 / 平时藏起来。前台是全屏的游戏、视频时三种都不出来 */
export type DeskMode = 'always' | 'dodge' | 'hide'
export const DESK_MODES: DeskMode[] = ['always', 'dodge', 'hide']

export type Deskbar = {
  on: boolean
  style: DeskStyle
  /** 图标背景：给没有方底板的图标垫一块 */
  tile: boolean
  /** 图标多大（像素） */
  size: number
  /** 鼠标滑过放大多少（百分之几），0 = 不放大 */
  zoom: number
  /** 图标和图标之间空多少（像素） */
  gap: number
  /** 图标到底板左右、上下边缘的距离（像素） */
  padX: number
  padY: number
  /** 上面三个一起调 */
  link: boolean
  /** 底板圆角，0 = 直角，100 = 两头全圆 */
  radius: number
  side: DeskSide
  mode: DeskMode
  /** 不在的时候，鼠标顶住屏幕边就出来 */
  reveal: boolean
  groups: DeskGroup[]
}
export const DESKBAR_DEFAULTS: Deskbar = { on: false, style: 'glass', tile: false, size: 54, zoom: 50, gap: 8, padX: 9, padY: 9, link: false, radius: 60, side: 'bottom', mode: 'dodge', reveal: true, groups: [{ id: 'g1', items: [] }] }
export const DESKBAR_LABEL = 'deskbar'

const store = new LazyStore('deskbar.json')
let ready: Promise<void> | null = null
const init = () => (ready ??= store.init())

export async function loadDeskbar(): Promise<Deskbar> {
  await init()
  await store.reload().catch(() => {})
  const d = { ...structuredClone(DESKBAR_DEFAULTS), ...(await store.get<Partial<Deskbar>>('deskbar')) }
  if (!d.groups.length) d.groups = [newGroup()]
  return d
}

export const newGroup = (items: DeskItem[] = []): DeskGroup => ({ id: id(), items })
export const allItems = (d: Deskbar) => d.groups.flatMap(g => g.items)
/** 从所有组里拿走一样东西 */
export const without = (d: Deskbar, gone: (i: DeskItem) => boolean): DeskGroup[] => d.groups.map(g => ({ ...g, items: g.items.filter(i => !gone(i)) }))

export async function saveDeskbar(d: Deskbar) {
  await init()
  await store.set('deskbar', d)
  await store.save()
  await emit('deskbar-changed')
}

/** 边拖滑块边看：只把样子发过去，不写盘 */
export type DeskLook = Pick<Deskbar, 'size' | 'zoom' | 'gap' | 'padX' | 'padY' | 'radius'> & { demo?: boolean }
export async function previewDeskbar(look: DeskLook) {
  await Promise.all([invoke('deskbar_peek', { ms: 1800 }), emit('deskbar-look', look)])
}

export async function openDeskbar() {
  if (await WebviewWindow.getByLabel(DESKBAR_LABEL)) return
  new WebviewWindow(DESKBAR_LABEL, {
    url: 'index.html',
    title: 'Dock',
    // 位置和大小由 deskbar.rs 摆，这里先放在屏幕外面，免得闪一下
    x: 0, y: -4000, width: 800, height: 200,
    decorations: false, transparent: true, shadow: false,
    skipTaskbar: true, alwaysOnTop: true, resizable: false,
    maximizable: false, minimizable: false, focus: false, visible: false,
  })
}

export async function closeDeskbar() {
  await (await WebviewWindow.getByLabel(DESKBAR_LABEL))?.destroy()
}

export async function restoreDeskbar() {
  if ((await loadDeskbar()).on) await openDeskbar()
}

/** 从 Dock 栏上点「设置」过来：多功能那一页要停在哪个标签 */
export const dockTabWanted = ref('')

/* ── 一格是怎么来的 ── */

export const isUrl = (s: string) => /^https?:\/\//i.test(s)
/** 输入框里打的像不像网址：xxx.com、localhost:8685 这种没写 http 的也认 */
export function asUrl(s: string) {
  const v = s.trim()
  if (!v || /\s/.test(v)) return ''
  if (isUrl(v)) return v
  if (/^(localhost|\d{1,3}(\.\d{1,3}){3})(:\d+)?(\/.*)?$/i.test(v)) return `http://${v}`
  return /^[\w-]+(\.[\w-]+)*\.[a-z]{2,}(:\d+)?(\/.*)?$/i.test(v) ? `https://${v}` : ''
}

export const sameTarget = (a: string, b: string) =>
  a.replace(/\//g, '\\').replace(/\\+$/, '').toLowerCase() === b.replace(/\//g, '\\').replace(/\\+$/, '').toLowerCase()

const PX = 192
/**
 * 图标统一成 192 见方的 PNG。有的老软件只有小图标，系统会把它摆在 256 画布的左上角，
 * 剩下全是空的 —— 那种把空边裁掉再放大，不然在栏里只剩一小点。
 */
export async function normalizeIcon(src: string): Promise<string> {
  const img = await loadImage(src)
  const c = document.createElement('canvas')
  c.width = c.height = PX
  const g = c.getContext('2d', { willReadFrequently: true })!
  g.imageSmoothingQuality = 'high'
  const w = img.naturalWidth || PX, h = img.naturalHeight || PX
  const k = PX / Math.max(w, h)
  g.drawImage(img, (PX - w * k) / 2, (PX - h * k) / 2, w * k, h * k)
  const box = alphaBox(g)
  if (box && Math.max(box.w, box.h) < PX * 0.55) {
    const s = Math.max(box.w, box.h) * 1.08, m = Math.max(w, h)
    const cx = (box.x + box.w / 2) / PX * m - (m - w) / 2, cy = (box.y + box.h / 2) / PX * m - (m - h) / 2, r = s / PX * m
    g.clearRect(0, 0, PX, PX)
    g.drawImage(img, cx - r / 2, cy - r / 2, r, r, 0, 0, PX, PX)
  }
  return c.toDataURL('image/png')
}

function alphaBox(g: CanvasRenderingContext2D) {
  const d = g.getImageData(0, 0, PX, PX).data
  let l = PX, t = PX, r = -1, b = -1
  for (let y = 0; y < PX; y++) for (let x = 0; x < PX; x++) {
    if (d[(y * PX + x) * 4 + 3] < 16) continue
    l = Math.min(l, x); r = Math.max(r, x); t = Math.min(t, y); b = Math.max(b, y)
  }
  return r < 0 ? null : { x: l, y: t, w: r - l + 1, h: b - t + 1 }
}

function loadImage(src: string) {
  return new Promise<HTMLImageElement>((ok, no) => {
    const i = new Image()
    i.onload = () => ok(i)
    i.onerror = () => no(new Error('图片打不开'))
    i.src = src
  })
}

/** 图标是不是自己就带一整块方底板：四边中点都是实的。顺便看它是不是黑白灰的 */
export async function tileOf(src: string): Promise<'none' | 'gray' | 'color'> {
  const img = await loadImage(src)
  const c = document.createElement('canvas')
  c.width = c.height = 48
  const g = c.getContext('2d', { willReadFrequently: true })!
  g.drawImage(img, 0, 0, 48, 48)
  const at = (x: number, y: number) => g.getImageData(x, y, 1, 1).data
  const edge = [at(24, 3), at(24, 44), at(3, 24), at(44, 24), at(8, 8), at(39, 8), at(8, 39), at(39, 39)]
  if (edge.some(p => p[3] < 200)) return 'none'
  return edge.every(p => Math.max(p[0], p[1], p[2]) - Math.min(p[0], p[1], p[2]) < 26) ? 'gray' : 'color'
}

const id = () => crypto.randomUUID().slice(0, 8)
const baseName = (p: string) => p.replace(/[\\/]+$/, '').split(/[\\/]/).pop()!.replace(/\.(exe|lnk|url)$/i, '')

/** 文件夹的图标：自己换过的直接读那张，没换过的用系统的。不是文件夹就返回 null */
export async function folderIcon(path: string): Promise<string | null> {
  const own = await invoke<string | null>('deskbar_folder', { path }).catch(() => undefined)
  if (own === undefined) return null
  return normalizeIcon(own ?? await invoke<string>('file_icon', { path })).catch(() => '')
}

export async function itemFromPath(path: string): Promise<DeskItem> {
  let target = path, name = baseName(path)
  if (/\.lnk$/i.test(path)) {
    // 快捷方式记它指向的程序，这样才看得出开没开着；认不出来就原样留着快捷方式
    const r = await invoke<[string, string]>('resolve_lnk', { lnkPath: path }).catch(() => null)
    if (r?.[0]) target = r[0]
  }
  const folder = await folderIcon(target)
  if (folder !== null) return { id: id(), name, target, icon: folder, dir: true }
  const icon = await invoke<string>('file_icon', { path: target })
    .catch(() => invoke<string>('file_icon', { path })).then(normalizeIcon).catch(() => '')
  return { id: id(), name, target, icon }
}

export async function itemFromApp(name: string, target: string, icon?: string | null): Promise<DeskItem> {
  // 列表里的图标是缓存，软件换过图标就旧了，所以重新取一次
  const src = await invoke<string>('file_icon', { path: target }).catch(() => icon || '')
  return { id: id(), name, target, icon: src ? await normalizeIcon(src).catch(() => src) : '' }
}

export async function itemFromUrl(url: string): Promise<DeskItem> {
  const s = await invoke<{ title: string; icon: string | null }>('deskbar_site', { url }).catch(() => null)
  const host = new URL(url).host.replace(/^www\./, '')
  // 网页标题常带一长串副标题，只留最前面那截
  const name = s?.title.split(/\s*[|｜·—–]\s*|\s+-\s+/)[0].trim() || host
  return { id: id(), name, target: url, icon: s?.icon ? await normalizeIcon(s.icon).catch(() => '') : '' }
}
