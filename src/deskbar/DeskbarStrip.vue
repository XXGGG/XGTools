<script setup lang="ts">
/**
 * 只管画 Dock 栏：底板、分割线、图标、开着的小点。桌面上那条和设置页的小样都用它。
 * 坐标由 layout.ts 算好传进来，这里不碰鼠标。
 *
 * 底板用画布画，不用 div：浏览器会把 div 的边凑到整数像素，图标却是按小数挪的，
 * 放大时底板就一格一格地跳，看着卡。画布能停在半个像素上，跟图标完全同步。
 */
import { computed, onMounted, ref, watch } from 'vue'
import { tileOf, type DeskGroup, type DeskItem, type DeskSide, type DeskStyle } from '@/lib/deskbar'
import { isUpright, type Layout, type Metrics } from './layout'

const props = defineProps<{
  /** 只传有东西的组 */
  groups: DeskGroup[]
  look: DeskStyle
  tile: boolean
  side: DeskSide
  light: boolean
  m: Metrics
  lay: Layout
  /** 底板离靠着的那条边多远 */
  lift: number
  /** 图标最大会画到多大：元素按这个尺寸摆、再缩小显示，放大时才不会糊 */
  max: number
  /** 这块区域多大 */
  boxW: number
  boxH: number
  /** 糊好的壁纸，摆在这块区域的哪里、铺多大 */
  paper?: { img: HTMLImageElement; x: number; y: number; w: number; h: number } | null
  /** 底下垫着真的亚克力，这里只画一层淡颜色 */
  glass?: boolean
  /** 开着的程序，路径小写 */
  open?: string[]
  /** 正在启动、要跳一跳的那几格 */
  jump?: Record<string, boolean>
  /** 文件拖到哪一组上面了 */
  over?: number | null
}>()

const items = computed(() => props.groups.flatMap(g => g.items))
const src = (i: DeskItem) => (props.light && i.iconLight) || i.icon

/* 「图标背景」：都垫一块，只有自己就是黑白灰方块的不垫，免得两层 */
const kinds = ref<Record<string, 'none' | 'gray' | 'color'>>({})
watch(items, (list) => {
  for (const i of list) if (i.icon && !kinds.value[i.icon]) {
    tileOf(i.icon).then((k) => { kinds.value = { ...kinds.value, [i.icon]: k } }).catch(() => {})
  }
}, { immediate: true })
/** 别家的图标大多顶着边画，自己这套四周留了一点空，一样大摆在一起就显得别家的大。文件夹本来就矮，不缩 */
const fit = (i: DeskItem) => (i.dir || kinds.value[i.icon] === 'gray' ? 1 : 0.88)
const tiled = (i: DeskItem) => props.tile && kinds.value[i.icon] !== 'gray'
const isOpen = (i: DeskItem) => !!props.open?.includes(i.target.replace(/\//g, '\\').toLowerCase())

/* ── 底板 ── */
/** 底板四周留给影子的地方 */
const HALO = 32
const upright = computed(() => isUpright(props.side))
/** 画布只比底板厚一圈，沿着栏的方向铺满 */
const plate = computed(() => {
  const deep = props.lift + props.m.thick + HALO
  return upright.value
    ? { x: props.side === 'left' ? 0 : props.boxW - deep, y: 0, w: deep, h: props.boxH }
    : { x: 0, y: props.side === 'top' ? 0 : props.boxH - deep, w: props.boxW, h: deep }
})
const canvas = ref<HTMLCanvasElement>()
const dpr = window.devicePixelRatio || 1

function draw() {
  const c = canvas.value, g = c?.getContext('2d')
  if (!c || !g) return
  const { m, light, paper, lay } = props, box = plate.value
  const W = Math.round(box.w * dpr), H = Math.round(box.h * dpr)
  if (c.width !== W || c.height !== H) { c.width = W; c.height = H }
  g.setTransform(dpr, 0, 0, dpr, 0, 0)
  g.clearRect(0, 0, box.w, box.h)
  // 底板离画布那条边：靠上靠左是 lift，靠下靠右是影子那圈
  const off = props.side === 'top' || props.side === 'left' ? props.lift : HALO
  const rect = (u: number, v: number, du: number, dv: number) => (upright.value ? [v, u, dv, du] : [u, v, du, dv]) as [number, number, number, number]

  lay.panels.forEach((p, k) => {
    const [x, y, w, h] = rect(p.x, off, p.w, m.thick)
    if (w <= 0 || h <= 0) return
    const r = Math.min(m.radius, w / 2, h / 2)
    const shape = new Path2D()
    shape.roundRect(x, y, w, h, r)
    // 影子只画在底板外面，不然半透明的底板会透出一层黑
    g.save()
    const outside = new Path2D()
    outside.rect(0, 0, box.w, box.h)
    outside.addPath(shape)
    g.clip(outside, 'evenodd')
    g.shadowColor = light ? 'rgb(0 0 0 / .18)' : 'rgb(0 0 0 / .32)'
    g.shadowBlur = 22 * dpr
    g.shadowOffsetY = 8 * dpr
    g.fillStyle = '#000'
    g.fill(shape)
    g.restore()

    g.save()
    g.clip(shape)
    if (paper) {
      g.imageSmoothingQuality = 'high'
      g.drawImage(paper.img, paper.x - box.x, paper.y - box.y, paper.w, paper.h)
    }
    const hot = props.over != null && (lay.panels.length < 2 || props.over === k)
    g.fillStyle = light
      ? hot ? 'rgb(255 255 255 / .86)' : props.glass ? 'rgb(255 255 255 / .42)' : paper ? 'rgb(255 255 255 / .62)' : 'rgb(240 241 245 / .94)'
      : hot ? 'rgb(150 154 176 / .5)' : props.glass ? 'rgb(36 38 46 / .32)' : paper ? 'rgb(84 87 102 / .4)' : 'rgb(44 46 54 / .92)'
    g.fillRect(x, y, w, h)
    g.restore()

    // 往里一像素的亮边
    const rim = new Path2D()
    rim.roundRect(x + 0.5, y + 0.5, w - 1, h - 1, Math.max(0, r - 0.5))
    g.strokeStyle = light ? 'rgb(255 255 255 / .6)' : 'rgb(255 255 255 / .18)'
    g.lineWidth = 1
    g.stroke(rim)
  })

  for (const at of lay.lines) {
    const line = new Path2D()
    line.roundRect(...rect(at - 0.75, off + m.pad + m.size * 0.14, 1.5, m.size * 0.72), 0.75)
    g.fillStyle = light ? 'rgb(0 0 0 / .2)' : 'rgb(255 255 255 / .28)'
    g.fill(line)
  }
}
onMounted(draw)
watch(() => [props.lay, props.m, props.light, props.paper, props.glass, props.over, props.side, props.lift, props.boxW, props.boxH], draw, { flush: 'post' })

/* ── 图标 ── */
const cellStyle = (c: { x: number; w: number }) => ({
  width: `${props.max}px`,
  height: `${props.max}px`,
  [props.side]: `${props.lift + props.m.pad}px`,
  transform: `${upright.value ? 'translateY' : 'translateX'}(${c.x}px) scale(${c.w / props.max})`,
})
const dotStyle = (c: { x: number; w: number }) => ({
  [props.side]: `${props.lift + Math.max(1, props.m.pad / 2 - 2.5)}px`,
  transform: `${upright.value ? 'translateY' : 'translateX'}(${c.x + c.w / 2 - 2}px)`,
})
</script>

<template>
  <div class="strip absolute inset-0" :class="[light ? 'light' : 'night', side]">
    <canvas ref="canvas" class="absolute pointer-events-none" :style="{ left: `${plate.x}px`, top: `${plate.y}px`, width: `${plate.w}px`, height: `${plate.h}px` }" />
    <template v-for="(i, k) in items" :key="i.id">
      <div v-if="lay.cells[k]" class="cell" :class="{ bare: look === 'bare' }" :style="cellStyle(lay.cells[k])">
        <div class="pic" :class="{ jump: jump?.[i.id] }">
          <div v-if="tiled(i)" class="tile"><img v-if="src(i)" :src="src(i)" draggable="false" alt=""><span v-else class="icon-[lucide--app-window]" /></div>
          <img v-else-if="src(i)" :src="src(i)" :style="{ transform: `scale(${fit(i)})` }" draggable="false" alt="">
          <div v-else class="tile"><span :class="i.target.startsWith('http') ? 'icon-[lucide--globe]' : 'icon-[lucide--app-window]'" /></div>
        </div>
      </div>
      <i v-if="lay.cells[k] && isOpen(i)" class="dot" :style="dotStyle(lay.cells[k])" />
    </template>
  </div>
</template>

<style scoped>
/* 每个图标自己一层，放大时显卡直接缩放，不用每帧重画影子 */
.cell { position: absolute; will-change: transform; }
.bottom .cell { left: 0; transform-origin: 0 100%; --jump: translateY(-26%); }
.top .cell { left: 0; transform-origin: 0 0; --jump: translateY(26%); }
.left .cell { top: 0; transform-origin: 0 0; --jump: translateX(26%); }
.right .cell { top: 0; transform-origin: 100% 0; --jump: translateX(-26%); }
.pic { width: 100%; height: 100%; }
.pic > img { width: 100%; height: 100%; object-fit: contain; display: block; filter: drop-shadow(0 3px 5px rgb(0 0 0 / .24)); }
.bare .pic > img, .bare .tile { filter: drop-shadow(0 6px 10px rgb(0 0 0 / .42)); }
.tile { width: 100%; height: 100%; transform: scale(.96); border-radius: 23.5%; display: grid; place-items: center; }
.night .tile { background: linear-gradient(155deg, #fcfcfd, #d9dae0); box-shadow: 0 3px 5px rgb(0 0 0 / .24), inset 0 0 0 1px rgb(0 0 0 / .1); color: #3a3b41; }
.light .tile { background: linear-gradient(155deg, #4a4b52, #17181b); box-shadow: 0 3px 5px rgb(0 0 0 / .3), inset 0 0 0 1px rgb(255 255 255 / .12); color: #e8e9ee; }
.tile > img { width: 66%; height: 66%; object-fit: contain; }
.tile > span { width: 52%; height: 52%; }
.dot { position: absolute; width: 4px; height: 4px; border-radius: 2px; }
.bottom .dot, .top .dot { left: 0; }
.left .dot, .right .dot { top: 0; }
.night .dot { background: rgb(255 255 255 / .92); box-shadow: 0 0 2px rgb(0 0 0 / .45); }
.light .dot { background: rgb(20 21 25 / .7); }
.night .bare + .dot, .light .bare + .dot { background: #fff; box-shadow: 0 0 3px rgb(0 0 0 / .6); }
.jump { animation: jump .62s cubic-bezier(.3, 0, .5, 1) infinite; }
@keyframes jump { 0%, 100% { transform: none; } 42% { transform: var(--jump); } }
@media (prefers-reduced-motion: reduce) { .jump { animation: none; opacity: .6; } }
</style>
