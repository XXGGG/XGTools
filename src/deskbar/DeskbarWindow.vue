<script setup lang="ts">
/**
 * 桌面边上的 Dock 栏（窗口 label: deskbar）。
 *
 * 窗口贴着屏幕的一边、从头到尾一整条，只有栏那一块接鼠标，什么时候接、什么时候出来都由 deskbar.rs 说了算；
 * 这里管画面：滑过放大、名字、点开、右键、把文件拖进来。
 */
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { emit, listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { disableSettingsPersist, loadSettings } from '@/composables/useAppSettings'
import { useI18n } from '@/i18n'
import { DESKBAR_DEFAULTS, allItems, folderIcon, itemFromPath, loadDeskbar, sameTarget, saveDeskbar, type DeskItem, type DeskLook, type Deskbar, without } from '@/lib/deskbar'
import { REACH, fitSize, isUpright, layout, metrics, type Shape } from './layout'
import DeskbarStrip from './DeskbarStrip.vue'

type Rect = { l: number; t: number; r: number; b: number }
type Area = { screen: Rect; work: Rect; scale: number }

const { t } = useI18n()
/** 底板能不能用真的亚克力；系统关了透明效果就退回糊好的壁纸 */
const glass = ref(false)
const cfg = ref<Deskbar>({ ...DESKBAR_DEFAULTS })
const area = ref<Area | null>(null)
const light = ref(false)
const shown = ref(false)
const open = ref<string[]>([])
const paperImg = shallowRef<HTMLImageElement | null>(null)
const offs: UnlistenFn[] = []
/** 右键点开的是第几格 */
const menu = ref(-1)

/** 底板离屏幕边（或任务栏）多远 */
const LIFT = 12
/** 窗口厚度定死成最大用得到的：拖滑块时窗口不用跟着改大小，改一次就要重画一整条，会卡 */
const THICK = { flat: 340, upright: 460 }
/** 空着的组不画 */
const groups = computed(() => cfg.value.groups.filter(g => g.items.length))
const counts = computed(() => groups.value.map(g => g.items.length))
const items = computed(() => groups.value.flatMap(g => g.items))
const side = computed(() => cfg.value.side)
const upright = computed(() => isUpright(side.value))
const box = computed(() => {
  const a = area.value
  if (!a) return { x: 0, y: 0, w: innerWidth, h: innerHeight }
  const w = (a.work.r - a.work.l) / a.scale, h = (a.work.b - a.work.t) / a.scale
  const l = (a.work.l - a.screen.l) / a.scale, t = (a.work.t - a.screen.t) / a.scale
  if (upright.value) return { x: side.value === 'left' ? l : l + w - THICK.upright, y: t, w: THICK.upright, h }
  return { x: l, y: side.value === 'top' ? t : t + h - THICK.flat, w, h: THICK.flat }
})
/** 沿着栏的方向有多长 */
const len = computed(() => (upright.value ? box.value.h : box.value.w))
/** 壁纸按整个屏幕对齐 */
const paper = computed(() => {
  const a = area.value
  return !glass.value && paperImg.value && a
    ? { img: paperImg.value, x: -box.value.x, y: -box.value.y, w: (a.screen.r - a.screen.l) / a.scale, h: (a.screen.b - a.screen.t) / a.scale }
    : null
})

/* ── 动起来的几个数：都朝目标慢慢靠过去，一帧一帧走 ── */
type Num = Shape & { zoom: number }
const NEAR: Num = { size: 0.05, zoom: 0.2, gap: 0.05, padX: 0.05, padY: 0.05, radius: 0.2 }
const goal = computed<Num>(() => {
  const { size, zoom, gap, padX, padY, radius, style } = cfg.value, s = { size, gap, padX, padY, radius }
  return { ...s, zoom, size: fitSize(s, counts.value, style, side.value, zoom / 100, len.value - 16) }
})
const now = ref<Num>({ size: 0, zoom: 0, gap: 0, padX: 0, padY: 0, radius: 0 })
const m = computed(() => metrics(now.value, cfg.value.style, side.value))
/** 图标元素按多大摆：停下来才更新，拖的过程中只缩放 */
const full = ref(54)
/** 鼠标真正在哪；画面上用的 mouse 会晚一点点跟上，快速划过才顺 */
let aim: number | null = null
const mouse = ref<number | null>(null)
const ease = ref(0)
const hovering = ref(false)
/** 露出来多少：0 = 缩在屏幕外面，1 = 在位 */
const slide = ref(0)
const AWAY = 110
let raf = 0
const calm = matchMedia('(prefers-reduced-motion: reduce)').matches
const lay = computed(() => layout(counts.value, m.value, cfg.value.style, len.value / 2, mouse.value, ease.value * now.value.zoom / 100))
const active = computed(() => {
  if (!hovering.value || mouse.value === null) return -1
  const h = m.value.gap / 2, x = mouse.value
  return lay.value.cells.findIndex(c => x >= c.x - h && x < c.x + c.w + h)
})
let last = 0
function step(t: number) {
  const dt = Math.min(48, t - last)
  last = t
  let busy = false
  const to = (v: number, target: number, ms: number, near: number) => {
    if (calm || Math.abs(target - v) < near) return target
    busy = true
    return v + (target - v) * (1 - Math.exp(-dt / ms))
  }
  const g = goal.value, n = now.value
  const next = { ...n }
  for (const k of Object.keys(NEAR) as (keyof Num)[]) next[k] = to(n[k], g[k], 55, NEAR[k])
  if (Object.keys(NEAR).some(k => next[k as keyof Num] !== n[k as keyof Num])) now.value = next
  // 进来 0.14 秒左右放大到位，离开稍微慢一点
  ease.value = to(ease.value, hovering.value ? 1 : 0, hovering.value ? 48 : 70, 0.004)
  if (aim !== null && mouse.value !== null) mouse.value = to(mouse.value, aim, 28, 0.1)
  slide.value = to(slide.value, shown.value ? 1 : 0, 60, 0.003)
  if (busy) { raf = requestAnimationFrame(step); return }
  raf = 0
  if (!hovering.value) mouse.value = null
  full.value = Math.ceil(g.size * (1 + g.zoom / 100))
}
function run() {
  if (raf) return
  last = performance.now()
  raf = requestAnimationFrame(step)
}
watch([goal, shown], run)

/* ── 亚克力：底板挪到哪，后端那几块玻璃跟到哪 ── */
const shift = computed(() => (1 - slide.value) * (calm ? 0 : AWAY))
const panes = computed(() => {
  const k = area.value?.scale ?? 1, { thick, radius } = m.value, d = LIFT - shift.value
  const rects = lay.value.panels.map((p) => {
    const v = side.value === 'bottom' ? box.value.h - d - thick : side.value === 'right' ? box.value.w - d - thick : d
    return (upright.value ? [v, p.x, thick, p.w] : [p.x, v, p.w, thick]).map(n => n * k)
  })
  return { rects, radius: Math.min(radius, thick / 2) * k, opacity: slide.value }
})
let sending = false, again = false
async function glaze() {
  if (sending) { again = true; return }
  sending = true
  do {
    again = false
    glass.value = await invoke<boolean>('deskbar_glass', panes.value).catch(() => false)
  } while (again)
  sending = false
}
watch(panes, glaze)
const railStyle = computed(() => {
  const s = shift.value * (side.value === 'bottom' || side.value === 'right' ? 1 : -1)
  return { transform: `translate${upright.value ? 'X' : 'Y'}(${s}px)`, opacity: slide.value }
})
function hover(x: number | null) {
  hovering.value = x !== null
  aim = x
  if (x !== null) mouse.value ??= x
  else menu.value = -1
  run()
}
/** 鼠标在栏的哪个位置、离靠着的边多远 */
function spot(x: number, y: number) {
  return { u: upright.value ? y : x, v: side.value === 'bottom' ? box.value.h - y : side.value === 'top' ? y : side.value === 'left' ? x : box.value.w - x }
}
/** 指着图标（连同它的边距），点下去才算点中 */
const onIcon = ref(false)
function onMove(e: MouseEvent) {
  if (!inside) return
  const p = spot(e.clientX, e.clientY)
  hover(p.u)
  const c = lay.value.cells[active.value]
  onIcon.value = !!c && p.v < LIFT + m.value.pad * 2 + c.w
}
let inside = false

/* ── 告诉后端这条栏占屏幕哪一块 ── */
function report() {
  const a = area.value
  if (!a) return
  const { size, zoom } = goal.value
  const k = metrics(goal.value, cfg.value.style, side.value)
  const rest = layout(items.value.length ? counts.value : [1], k, cfg.value.style, len.value / 2, null, 0)
  const from = rest.cells[0].x - k.ends, to = rest.cells[rest.cells.length - 1].x + size + k.ends
  const grow = size * zoom / 100
  // 沿着栏 [u1, u2]、离边 [v1, v2] 的一块 → 屏幕上的物理像素
  const px = (u1: number, u2: number, v1: number, v2: number): Rect => {
    const { x, y, w, h } = box.value
    const [l, t, r, b] = side.value === 'bottom' ? [u1, h - v2, u2, h - v1] : side.value === 'top' ? [u1, v1, u2, v2]
      : side.value === 'left' ? [v1, u1, v2, u2] : [w - v2, u1, w - v1, u2]
    return {
      l: Math.round((x + l) * a.scale) + a.screen.l, t: Math.round((y + t) * a.scale) + a.screen.t,
      r: Math.round((x + r) * a.scale) + a.screen.l, b: Math.round((y + b) * a.scale) + a.screen.t,
    }
  }
  const spread = grow * REACH + 8
  void invoke('deskbar_zone', {
    rest: px(from, to, LIFT, LIFT + k.thick),
    hot: px(from - spread, to + spread, 0, LIFT + k.thick + grow + (menu.value >= 0 ? (upright.value ? 100 : 58) : 4)),
  })
}

/** 摆窗口：换了靠哪边、怎么待着，或者屏幕变了才要 */
async function fit() {
  const { side, mode, reveal } = cfg.value
  area.value = await invoke<Area>('deskbar_start', { side, mode, reveal, thick: isUpright(side) ? THICK.upright : THICK.flat })
  report()
}
async function loadPaper() {
  const src = await invoke<string | null>('deskbar_backdrop').catch(() => null)
  if (!src) { paperImg.value = null; return }
  const img = new Image()
  img.src = src
  await img.decode().then(() => { paperImg.value = img }, () => { paperImg.value = null })
}
async function reload() {
  cfg.value = await loadDeskbar()
  if (!now.value.size) now.value = { ...goal.value }
  await invoke('deskbar_targets', {
    paths: items.value.map(i => i.target).filter(p => /\.exe$/i.test(p)),
    folders: items.value.filter(i => i.dir && !i.own).map(i => i.target),
  })
  await fit()
}

/** 文件夹换过图标：重新取一遍，变了的才存 */
async function freshFolders() {
  const got = new Map<string, string>()
  for (const i of items.value) if (i.dir && !i.own) {
    const icon = await folderIcon(i.target)
    if (icon && icon !== i.icon) got.set(i.id, icon)
  }
  if (!got.size) return
  const d = await loadDeskbar()
  for (const i of allItems(d)) if (got.has(i.id)) i.icon = got.get(i.id)!
  await saveDeskbar(d)
}

/* ── 点开 ── */
const jump = ref<Record<string, boolean>>({})
const failed = shallowRef<DeskItem | null>(null)
async function launch(i: DeskItem) {
  menu.value = -1
  try {
    const fresh = await invoke<boolean>('deskbar_open', { target: i.target })
    if (!fresh || !/\.exe$/i.test(i.target)) return
    // 新打开的跳几下，直到程序起来
    jump.value = { ...jump.value, [i.id]: true }
    const until = performance.now() + 4000
    const timer = window.setInterval(() => {
      if (performance.now() < until && !open.value.includes(i.target.replace(/\//g, '\\').toLowerCase())) return
      window.clearInterval(timer)
      const { [i.id]: _, ...rest } = jump.value
      jump.value = rest
    }, 620)
  } catch {
    failed.value = i
    window.setTimeout(() => { failed.value = null }, 2200)
  }
}

/* ── 右键：移走 / 去设置 ── */
watch(menu, report)
function openMenu() { if (onIcon.value) menu.value = menu.value === active.value ? -1 : active.value }
function press() { if (onIcon.value && items.value[active.value]) void launch(items.value[active.value]) }
/** 名字和右键小条：在图标背着屏幕边的那一侧 */
const beside = (k: number, gap: number) => {
  const c = lay.value.cells[k], u = `${c.x + c.w / 2}px`, v = `${LIFT + m.value.pad + c.w + gap}px`
  return upright.value ? { top: u, [side.value]: v } : { left: u, [side.value]: v }
}
async function remove(k: number) {
  const i = items.value[k]
  menu.value = -1
  const d = await loadDeskbar()
  await saveDeskbar({ ...d, groups: without(d, x => x.id === i.id) })
}
async function setup() {
  menu.value = -1
  await emit('deskbar-settings')
  await invoke('tray_show_main')
}

/* ── 把软件、文件夹拖进来 ── */
/** 拖到第几组上面了（只数有东西的组） */
const over = ref<number | null>(null)
function groupAt(x: number) {
  let k = 0, first = 0
  for (let g = 0; g < counts.value.length; g++) {
    if (g && x > lay.value.cells[first].x - m.value.split / 2) k = g
    first += counts.value[g]
  }
  return k
}
async function drop(paths: string[], x: number) {
  const g = groupAt(x), group = groups.value[g]
  const from = counts.value.slice(0, g).reduce((a, b) => a + b, 0)
  const at = lay.value.cells.slice(from, from + (counts.value[g] ?? 0)).filter(c => c.x + c.w / 2 < x).length
  const fresh: DeskItem[] = []
  for (const p of paths) {
    const i = await itemFromPath(p)
    if (!items.value.concat(fresh).some(o => sameTarget(o.target, i.target))) fresh.push(i)
  }
  if (!fresh.length) return
  const d = await loadDeskbar()
  const into = d.groups.find(o => o.id === group?.id) ?? d.groups[0]
  into.items.splice(at, 0, ...fresh)
  await saveDeskbar(d)
}

/** 在设置里拖滑块：边拖边变；调放大幅度时栏中间假装有鼠标 */
let demo = 0
function showLook({ demo: show, ...l }: DeskLook) {
  cfg.value = { ...cfg.value, ...l }
  report()
  if (!show) return
  const c = lay.value.cells[Math.floor((items.value.length - 1) / 2)]
  if (!c) return
  hover(aim ?? c.x + c.w / 2)
  window.clearTimeout(demo)
  demo = window.setTimeout(() => { if (!inside) hover(null) }, 1300)
}

onMounted(async () => {
  document.documentElement.style.background = 'transparent'
  document.body.classList.add('deskbar-window')
  disableSettingsPersist()
  await loadSettings()
  light.value = await invoke<boolean>('taskbar_is_light').catch(() => false)
  offs.push(
    await listen<string>('taskbar-icon-theme', (e) => { light.value = e.payload === 'light' }),
    await listen<boolean>('deskbar-shown', (e) => { shown.value = e.payload; if (!e.payload) hover(null) }),
    await listen<boolean>('deskbar-hover', (e) => { inside = e.payload; if (!inside) { over.value = null; onIcon.value = false; hover(null) } }),
    await listen<string[]>('deskbar-open', (e) => { open.value = e.payload }),
    await listen<Area>('deskbar-area', () => { void fit(); void loadPaper() }),
    await listen('deskbar-paper', () => { void loadPaper() }),
    await listen('deskbar-folders', () => { void freshFolders() }),
    await listen('deskbar-changed', () => { void reload() }),
    await listen<DeskLook>('deskbar-look', (e) => showLook(e.payload)),
    await getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload
      if (p.type === 'leave') { over.value = null; hover(null); return }
      const k = area.value?.scale ?? 1
      const x = spot(p.position.x / k, p.position.y / k).u
      if (p.type === 'drop') { over.value = null; void drop(p.paths, x); return }
      over.value = groupAt(x)
      hover(x)
    }),
  )
  await reload()
  await loadPaper()
  await glaze()
})
onBeforeUnmount(() => { offs.forEach(f => f()); cancelAnimationFrame(raf) })
</script>

<template>
  <div class="fixed inset-0 overflow-hidden select-none" :class="{ 'cursor-pointer': onIcon }" @mousemove="onMove" @click="press" @contextmenu.prevent="openMenu">
    <div class="rail absolute inset-0" :class="side" :style="railStyle">
      <DeskbarStrip v-if="area" :groups="groups" :look="cfg.style" :tile="cfg.tile" :side="side" :light="light" :m="m" :lay="lay" :lift="LIFT"
        :max="full" :paper="paper" :glass="glass" :box-w="box.w" :box-h="box.h" :open="open" :jump="jump" :over="over" />

      <button v-if="area && !items.length" class="empty" :class="light ? 'light' : 'night'" :aria-label="t('deskbar.add')"
        :style="{ [upright ? 'top' : 'left']: `${len / 2 - m.thick / 2}px`, [side]: `${LIFT}px`, width: `${m.thick}px`, height: `${m.thick}px`, borderRadius: `${m.radius}px` }"
        @click.stop="setup"><span class="icon-[lucide--plus] size-6" /></button>

      <div v-if="menu >= 0 && lay.cells[menu]" class="bubble menu" :class="light ? 'light' : 'night'" :style="beside(menu, 8)" @click.stop @contextmenu.stop.prevent>
        <button :aria-label="t('deskbar.settings')" @click="setup"><span class="icon-[lucide--settings-2]" /></button>
        <button :aria-label="t('deskbar.remove')" @click="remove(menu)"><span class="icon-[lucide--trash-2]" /></button>
      </div>
      <div v-else-if="active >= 0 && ease > 0.5" class="bubble" :class="light ? 'light' : 'night'" :style="beside(active, 9)">
        {{ failed === items[active] ? t('deskbar.failed') : items[active].name }}
      </div>
    </div>
  </div>
</template>

<style scoped>
.bubble { position: absolute; padding: 5px 12px; border-radius: 9px; font-size: 13.5px; line-height: 20px; white-space: nowrap; pointer-events: none; }
.bottom > .bubble, .top > .bubble { transform: translateX(-50%); }
.left > .bubble, .right > .bubble { transform: translateY(-50%); }
.bubble.night { background: rgb(36 37 43 / .95); color: #fff; box-shadow: inset 0 0 0 1px rgb(255 255 255 / .14), 0 4px 12px rgb(0 0 0 / .28); }
.bubble.light { background: rgb(255 255 255 / .97); color: #16171a; box-shadow: 0 3px 12px rgb(0 0 0 / .2); }
.menu { padding: 4px; display: flex; gap: 2px; border-radius: 13px; pointer-events: auto; }
.menu button { cursor: pointer; width: 36px; height: 36px; border-radius: 9px; display: grid; place-items: center; }
.menu button > span { width: 18px; height: 18px; }
.night.menu button:hover { background: rgb(255 255 255 / .14); }
.light.menu button:hover { background: rgb(0 0 0 / .08); }
.empty { position: absolute; cursor: pointer; display: grid; place-items: center; }
.empty.night { background: rgb(44 46 54 / .92); color: #fff; box-shadow: inset 0 0 0 1px rgb(255 255 255 / .16); }
.empty.light { background: rgb(240 241 245 / .94); color: #222; box-shadow: inset 0 0 0 1px rgb(0 0 0 / .08); }
</style>
