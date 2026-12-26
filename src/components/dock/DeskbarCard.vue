<script setup lang="ts">
/**
 * 多功能 → 桌面 → Dock 栏：开关、四款样式、图标大小、滑过放大多少、放哪些东西。
 * 拖滑块时桌面上那条跟着变，并且假装有鼠标在上面，直接看得到放大的样子。
 */
import { computed, onBeforeUnmount, onMounted, ref, shallowRef } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { open as pickFile } from '@tauri-apps/plugin-dialog'
import { readFile } from '@tauri-apps/plugin-fs'
import { VueDraggable } from 'vue-draggable-plus'
import { Switch } from '@/components/ui/switch'
import { Slider } from '@/components/ui/slider'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { useI18n } from '@/i18n'
import {
  DESKBAR_DEFAULTS, DESK_MODES, DESK_SIDES, DESK_STYLES, closeDeskbar, itemFromPath, itemFromUrl, isUrl, loadDeskbar, normalizeIcon,
  allItems, newGroup, openDeskbar, previewDeskbar, saveDeskbar, without, type DeskGroup, type DeskItem, type DeskLook, type Deskbar,
} from '@/lib/deskbar'
import { layout, metrics } from '@/deskbar/layout'
import DeskbarStrip from '@/deskbar/DeskbarStrip.vue'
import DeskbarAdd from './DeskbarAdd.vue'

const { t } = useI18n()
const d = ref<Deskbar>({ ...DESKBAR_DEFAULTS })
const light = ref(false)
const paper = shallowRef<HTMLImageElement | null>(null)
const adding = ref<string | null>(null)
const editing = ref('')
const offs: UnlistenFn[] = []

/* ── 三款小样：用自己的图标画，两边各两个 ── */
const BOX = { w: 208, h: 88 }
const PAPER = { x: -208, y: 88 - 351, w: 624, h: 351 }
const demo = computed<DeskGroup[]>(() => {
  const own = d.value.groups.filter(g => g.items.length)
  return [0, 1].map(n => ({ id: `${n}`, items: [0, 1].map(k => own[n]?.items[k] ?? { id: `${n}${k}`, name: '', target: '', icon: '' }) }))
})
const minis = computed(() => DESK_STYLES.map((s) => {
  const m = metrics({ size: 32, gap: 5, padX: 6, padY: 6, radius: d.value.radius }, s)
  return { s, m, lay: layout([2, 2], m, s, BOX.w / 2, null, 0) }
}))
const paperAt = computed(() => paper.value && { img: paper.value, ...PAPER })

const save = () => saveDeskbar(d.value)
async function toggle(on: boolean) {
  d.value.on = on
  await save()
  if (!on) return closeDeskbar()
  await openDeskbar()
  if (!allItems(d.value).length) adding.value = d.value.groups[0].id
}
/** 换样式、位置、存在方式：先亮出来让人看见挪到哪了 */
async function put(patch: Partial<Deskbar>) {
  Object.assign(d.value, patch)
  await save()
  await invoke('deskbar_peek', { ms: 1800 })
}
const SIDE_ICON = { bottom: 'icon-[lucide--panel-bottom]', top: 'icon-[lucide--panel-top]', left: 'icon-[lucide--panel-left]', right: 'icon-[lucide--panel-right]' }
let timer = 0
type Dial = keyof DeskLook & keyof Deskbar
const DIALS: { k: Dial; min: number; max: number; step: number }[] = [
  { k: 'size', min: 36, max: 80, step: 1 }, { k: 'zoom', min: 0, max: 100, step: 5 }, { k: 'radius', min: 0, max: 100, step: 5 },
]
/** 三种空隙放在一起，锁上就一起动 */
const SPACE: Dial[] = ['gap', 'padX', 'padY']
function slide(k: Dial, v?: number[]) {
  if (!v) return
  for (const x of d.value.link && SPACE.includes(k) ? SPACE : [k]) d.value[x] = v[0]
  const { size, zoom, gap, padX, padY, radius } = d.value
  void previewDeskbar({ size, zoom, gap, padX, padY, radius, demo: k === 'zoom' })
  window.clearTimeout(timer)
  timer = window.setTimeout(() => { timer = 0; void save() }, 600)
}
function link() {
  d.value.link = !d.value.link
  if (d.value.link) slide('padX', [d.value.padX])
  else void save()
}

/* ── 小岛 ── */
function addGroup() {
  const g = newGroup()
  d.value.groups.push(g)
  adding.value = g.id
}
/** 拿掉一座：空的直接没了，有东西的并到前一座，不丢 */
function dropGroup(n: number) {
  const [g] = d.value.groups.splice(n, 1)
  if (g.items.length) d.value.groups[Math.max(0, n - 1)].items.push(...g.items)
  void save()
}

function drop(i: DeskItem) {
  editing.value = ''
  d.value.groups = without(d.value, x => x.id === i.id)
  void save()
}
async function swapIcon(i: DeskItem, key: 'icon' | 'iconLight') {
  const p = await pickFile({ multiple: false, filters: [{ name: t('deskbar.image'), extensions: ['png', 'svg', 'ico', 'webp', 'jpg', 'jpeg'] }] })
  if (typeof p !== 'string') return
  const type = /\.svg$/i.test(p) ? 'image/svg+xml' : /\.ico$/i.test(p) ? 'image/x-icon' : 'image/*'
  const url = URL.createObjectURL(new Blob([await readFile(p)], { type }))
  try { i[key] = await normalizeIcon(url); if (key === 'icon') i.own = true; await save() } finally { URL.revokeObjectURL(url) }
}
async function resetIcon(i: DeskItem) {
  const fresh = isUrl(i.target) ? await itemFromUrl(i.target) : await itemFromPath(i.target)
  if (fresh.icon) i.icon = fresh.icon
  delete i.iconLight
  delete i.own
  if ('dir' in fresh) i.dir = fresh.dir
  await save()
}

const reload = async () => { d.value = await loadDeskbar() }
onMounted(async () => {
  await reload()
  light.value = await invoke<boolean>('taskbar_is_light').catch(() => false)
  offs.push(await listen<string>('taskbar-icon-theme', (e) => { light.value = e.payload === 'light' }))
  // 在 Dock 栏上拖进来、右键移走的，这里也跟着变（正开着编辑小窗就别打断）
  offs.push(await listen('deskbar-changed', () => { if (!editing.value && !timer) void reload() }))
  const src = await invoke<string | null>('deskbar_backdrop').catch(() => null)
  if (!src) return
  const img = new Image()
  img.src = src
  await img.decode().then(() => { paper.value = img }, () => {})
})
onBeforeUnmount(() => { offs.forEach(f => f()); if (timer) { window.clearTimeout(timer); void save() } })
</script>

<template>
  <div class="p-4 border rounded-lg space-y-4">
    <div class="flex items-center justify-between">
      <div class="flex items-center gap-3">
        <div class="flex items-center justify-center w-9 h-9 rounded-md text-muted-foreground">
          <span class="icon-[lucide--dock] w-5 h-5" />
        </div>
        <h3 class="font-medium">{{ t('deskbar.title') }}</h3>
      </div>
      <Switch :model-value="d.on" :aria-label="t('deskbar.title')" @update:model-value="toggle" />
    </div>

    <template v-if="d.on">
      <div class="grid grid-cols-3 gap-3" role="radiogroup" :aria-label="t('deskbar.style')">
        <button v-for="{ s, m, lay } in minis" :key="s" role="radio" :aria-checked="d.style === s" class="group text-center" @click="put({ style: s })">
          <div class="look relative rounded-xl overflow-hidden mx-auto" :class="{ on: d.style === s }"
            :style="{ height: `${BOX.h}px`, backgroundImage: paper ? `url(${paper.src})` : undefined }">
            <div class="absolute left-1/2 top-0 -translate-x-1/2" :style="{ width: `${BOX.w}px`, height: `${BOX.h}px` }">
              <DeskbarStrip :groups="demo" :look="s" :tile="d.tile" side="bottom" :light="light" :m="m" :lay="lay" :lift="(BOX.h - m.thick) / 2" :max="32" :box-w="BOX.w" :box-h="BOX.h" :paper="paperAt" />
            </div>
          </div>
          <div class="mt-1.5 text-sm" :class="d.style === s ? 'font-medium' : 'text-muted-foreground'">{{ t(`deskbar.${s}`) }}</div>
        </button>
      </div>

      <div class="grid grid-cols-[auto_1fr] items-center gap-x-4 gap-y-3 text-sm">
        <span>{{ t('deskbar.tile') }}</span>
        <Switch :model-value="d.tile" :aria-label="t('deskbar.tile')" @update:model-value="(v: boolean) => put({ tile: v })" />
        <span>{{ t('deskbar.side') }}</span>
        <div class="seg w-fit" role="radiogroup" :aria-label="t('deskbar.side')">
          <button v-for="s in DESK_SIDES" :key="s" role="radio" class="tip w-12" :aria-checked="d.side === s" :aria-label="t(`deskbar.${s}`)" :data-tip="t(`deskbar.${s}`)" @click="put({ side: s })">
            <span class="size-5" :class="SIDE_ICON[s]" />
          </button>
        </div>
        <span>{{ t('deskbar.mode') }}</span>
        <div class="seg w-fit" role="radiogroup" :aria-label="t('deskbar.mode')">
          <button v-for="o in DESK_MODES" :key="o" role="radio" class="px-3.5" :aria-checked="d.mode === o" @click="put({ mode: o })">{{ t(`deskbar.${o}`) }}</button>
        </div>
        <!-- 一直显示时用不上，平时藏起来时必须开着，所以只有「让开」能改 -->
        <span :class="{ 'opacity-45': d.mode !== 'dodge' }">{{ t('deskbar.reveal') }}</span>
        <Switch :model-value="d.mode === 'hide' || (d.mode === 'dodge' && d.reveal)" :disabled="d.mode !== 'dodge'" :aria-label="t('deskbar.reveal')" @update:model-value="(v: boolean) => put({ reveal: v })" />
      </div>

      <div class="grid grid-cols-[auto_1fr_3.5rem_auto] items-center gap-x-4 gap-y-3 text-sm">
        <template v-for="x in DIALS" :key="x.k">
          <!-- 没有底板就没有圆角可调 -->
          <span :class="{ 'opacity-45': x.k === 'radius' && d.style === 'bare' }">{{ t(`deskbar.${x.k}`) }}</span>
          <Slider :model-value="[d[x.k]]" :min="x.min" :max="x.max" :step="x.step" :disabled="x.k === 'radius' && d.style === 'bare'" :aria-label="t(`deskbar.${x.k}`)" @update:model-value="(v) => slide(x.k, v)" />
          <span class="text-right tabular-nums text-muted-foreground">{{ x.k === 'size' ? d.size : x.k === 'zoom' && !d.zoom ? t('deskbar.off') : `${d[x.k]}%` }}</span>
          <span />
        </template>
        <template v-for="(k, n) in SPACE" :key="k">
          <span>{{ t(`deskbar.${k}`) }}</span>
          <Slider :model-value="[d[k]]" :min="0" :max="32" :step="1" :aria-label="t(`deskbar.${k}`)" @update:model-value="(v) => slide(k, v)" />
          <span class="text-right tabular-nums text-muted-foreground">{{ d[k] }}</span>
          <div v-if="!n" class="row-span-3 self-stretch flex items-center" :class="{ linked: d.link }">
            <span class="brace" />
            <button class="tip size-9 rounded-lg grid place-items-center hover:bg-accent" :class="d.link ? 'text-foreground' : 'text-muted-foreground'" :aria-pressed="d.link" :aria-label="t('deskbar.link')" :data-tip="t('deskbar.link')" @click="link">
              <span class="size-4.5" :class="d.link ? 'icon-[lucide--link]' : 'icon-[lucide--unlink]'" />
            </button>
          </div>
        </template>
      </div>

      <div class="space-y-2">
        <div v-for="(g, n) in d.groups" :key="g.id" class="group/isle relative rounded-xl bg-muted/50">
          <!-- 容器得是实打实的一块（不能 display: contents），不然拖不到另一组去；加号不参加排序 -->
          <VueDraggable v-model="g.items" group="deskbar" draggable=".item" :animation="150" :force-fallback="true" ghost-class="opacity-30"
            class="p-2 flex flex-wrap content-start gap-1" :class="{ 'pr-12': d.groups.length > 1 }" @end="save">
              <!-- 每格外面必须有一层真的元素：Popover 自己没有根元素，直接拿来排序，拖到另一组会留个残影 -->
              <div v-for="i in g.items" :key="i.id" class="item">
                <Popover :open="editing === i.id" @update:open="(o) => { editing = o ? i.id : '' }">
                  <PopoverTrigger as-child>
                    <button class="tip size-12 rounded-xl p-1.5 hover:bg-accent" :aria-label="i.name" :data-tip="i.name">
                      <img v-if="i.icon" :src="light && i.iconLight || i.icon" alt="" draggable="false" class="w-full h-full object-contain">
                      <span v-else :class="isUrl(i.target) ? 'icon-[lucide--globe]' : i.dir ? 'icon-[lucide--folder]' : 'icon-[lucide--app-window]'" class="size-7 text-muted-foreground" />
                    </button>
                  </PopoverTrigger>
                  <PopoverContent class="w-64 space-y-3 p-3">
                    <input v-model="i.name" :aria-label="t('deskbar.name')" class="w-full h-9 rounded-lg bg-muted px-3 text-sm outline-none focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring" @change="save">
                    <div class="flex items-center gap-2">
                      <button v-for="k in (['icon', 'iconLight'] as const)" :key="k" class="tip relative size-14 rounded-xl p-2" :class="k === 'icon' ? 'bg-[#2c2e36]' : 'bg-[#eceef3]'"
                        :data-tip="t(k === 'icon' ? 'deskbar.iconDark' : 'deskbar.iconLight')" :aria-label="t(k === 'icon' ? 'deskbar.iconDark' : 'deskbar.iconLight')" @click="swapIcon(i, k)">
                        <img v-if="i[k] || i.icon" :src="i[k] || i.icon" alt="" class="w-full h-full object-contain" :class="{ 'opacity-40': k === 'iconLight' && !i.iconLight }">
                        <span class="absolute right-0.5 bottom-0.5 size-4" :class="k === 'icon' ? 'icon-[lucide--moon] bg-white' : 'icon-[lucide--sun] bg-black'" />
                      </button>
                      <span class="flex-1" />
                      <button class="tip size-9 rounded-lg grid place-items-center text-muted-foreground hover:bg-accent hover:text-foreground" :data-tip="t('deskbar.resetIcon')" :aria-label="t('deskbar.resetIcon')" @click="resetIcon(i)">
                        <span class="icon-[lucide--rotate-ccw] size-4.5" />
                      </button>
                      <button class="tip size-9 rounded-lg grid place-items-center text-muted-foreground hover:bg-accent hover:text-destructive" :data-tip="t('deskbar.remove')" :aria-label="t('deskbar.remove')" @click="drop(i)">
                        <span class="icon-[lucide--trash-2] size-4.5" />
                      </button>
                    </div>
                  </PopoverContent>
                </Popover>
              </div>
            <button class="tip size-12 rounded-xl grid place-items-center text-muted-foreground hover:bg-accent hover:text-foreground" :data-tip="t('deskbar.add')" :aria-label="t('deskbar.add')" @click="adding = g.id">
              <span class="icon-[lucide--plus] size-5" />
            </button>
          </VueDraggable>
          <div v-if="d.groups.length > 1" class="absolute right-2.5 top-3.5">
            <button class="tip size-9 rounded-lg grid place-items-center text-muted-foreground opacity-0 group-hover/isle:opacity-100 focus-visible:opacity-100 hover:bg-accent hover:text-foreground"
              :data-tip="t(!g.items.length ? 'deskbar.remove' : n ? 'deskbar.mergePrev' : 'deskbar.mergeNext')" :aria-label="t(!g.items.length ? 'deskbar.remove' : n ? 'deskbar.mergePrev' : 'deskbar.mergeNext')" @click="dropGroup(n)">
              <span class="size-4.5" :class="g.items.length ? 'icon-[lucide--combine]' : 'icon-[lucide--x]'" />
            </button>
          </div>
        </div>
        <button class="tip w-full h-11 rounded-xl grid place-items-center border border-dashed text-muted-foreground hover:bg-accent hover:text-foreground" :data-tip="t('deskbar.addGroup')" :aria-label="t('deskbar.addGroup')" @click="addGroup">
          <span class="icon-[lucide--between-horizontal-start] size-5" />
        </button>
      </div>
    </template>

    <DeskbarAdd v-if="adding" v-model="d" :group="adding" @close="adding = null" @change="save" />
  </div>
</template>

<style scoped>
.look { background: linear-gradient(160deg, #4b5268, #1b2036); background-size: 624px 351px; background-position: 50% 100%; }
.seg { display: flex; padding: 3px; gap: 2px; border-radius: 11px; background: color-mix(in srgb, var(--foreground) 7%, transparent); }
.seg button { height: 32px; border-radius: 8px; display: grid; place-items: center; color: var(--muted-foreground); transition: background .15s, color .15s; }
.seg button:hover { color: var(--foreground); }
.seg button[aria-checked=true] { background: var(--foreground); color: var(--background); }
.brace { width: 7px; height: 78%; border: 1.5px solid var(--border); border-left: 0; border-radius: 0 7px 7px 0; margin-right: 4px; transition: border-color .15s; }
.linked .brace { border-color: var(--foreground); }
.look::after { content: ''; position: absolute; inset: 0; border-radius: inherit; pointer-events: none; outline: 0 solid var(--primary); }
.look.on::after { outline-width: 2.5px; outline-offset: -2.5px; }
button:focus-visible { outline: 2px solid var(--ring); outline-offset: -2px; }
.tip { position: relative; }
.tip::before { content: attr(data-tip); position: absolute; left: 50%; bottom: calc(100% + 6px); z-index: 60; transform: translate(-50%, 4px); padding: 4px 9px; border-radius: 8px; background: var(--foreground); color: var(--background); font-size: 12px; line-height: 1.4; white-space: nowrap; opacity: 0; pointer-events: none; transition: opacity .12s, transform .18s; }
.tip:hover::before, .tip:focus-visible::before { opacity: 1; transform: translate(-50%, 0); transition-delay: .2s; }
</style>
