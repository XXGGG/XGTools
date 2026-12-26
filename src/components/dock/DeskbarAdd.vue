<script setup lang="ts">
/**
 * 往 Dock 栏里加东西：搜电脑上的软件点一下就进，再点一下拿走；打的是网址就加网址；也能挑文件和文件夹。
 */
import { computed, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { open as pickFile } from '@tauri-apps/plugin-dialog'
import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog'
import { useI18n } from '@/i18n'
import type { AppEntry } from '@/types'
import { allItems, asUrl, itemFromApp, itemFromPath, itemFromUrl, normalizeIcon, sameTarget, without, type DeskItem, type Deskbar } from '@/lib/deskbar'

type Known = { name: string; target: string; icon?: string | null }
const props = defineProps<{ group: string }>()
const emit = defineEmits<{ close: []; change: [] }>()
const d = defineModel<Deskbar>({ required: true })
const { t } = useI18n()

const q = ref('')
const busy = ref('')
const loading = ref(true)
const known = ref<Known[]>([])
const url = computed(() => asUrl(q.value))
const found = computed(() => {
  const k = q.value.trim().toLowerCase()
  return k ? known.value.filter(a => a.name.toLowerCase().includes(k)) : known.value
})
const all = computed(() => allItems(d.value))
const has = (target: string) => all.value.some(i => sameTarget(i.target, target))

function put(i: DeskItem) {
  if (has(i.target)) return
  (d.value.groups.find(g => g.id === props.group) ?? d.value.groups[0]).items.push(i)
  emit('change')
}
async function toggle(a: Known) {
  if (busy.value) return
  if (has(a.target)) {
    d.value.groups = without(d.value, i => sameTarget(i.target, a.target))
    emit('change')
    return
  }
  busy.value = a.target
  try { put(await itemFromApp(a.name, a.target, a.icon)) } finally { busy.value = '' }
}
async function addUrl() {
  if (!url.value || busy.value) return
  busy.value = url.value
  try { put(await itemFromUrl(url.value)); q.value = '' } finally { busy.value = '' }
}
async function browse(directory: boolean) {
  const r = await pickFile({ multiple: true, directory })
  for (const p of r ? [r].flat() : []) put(await itemFromPath(p))
}

onMounted(async () => {
  const merge = (list: Known[]) => {
    const out = [...known.value]
    for (const a of list) if (a.target && !out.some(o => sameTarget(o.target, a.target))) out.push(a)
    known.value = out
  }
  merge((await invoke<AppEntry[]>('get_apps').catch(() => [])).map(a => ({ name: a.name, target: a.path, icon: a.icon })))
  const cached = await invoke<Known[]>('get_start_menu_cache').catch(() => [])
  merge(cached)
  // 缓存可能是旧的：扫一遍开始菜单，新装的软件也找得到
  merge(await invoke<Known[]>('scan_start_menu').catch(() => []))
  loading.value = false
  for (const a of known.value) {
    const src = a.icon || await invoke<string>('file_icon', { path: a.target }).catch(() => null)
    if (src) a.icon = await normalizeIcon(src).catch(() => src)
  }
})
</script>

<template>
  <Dialog :open="true" @update:open="(o) => { if (!o) emit('close') }">
    <DialogContent class="sm:max-w-2xl gap-4 p-5" :show-close-button="false" :aria-describedby="undefined">
      <DialogTitle class="sr-only">{{ t('deskbar.add') }}</DialogTitle>
      <form class="flex items-center gap-2" @submit.prevent="addUrl">
        <label class="flex-1 h-11 rounded-xl bg-muted px-3.5 flex items-center gap-2.5 focus-within:outline-2 focus-within:-outline-offset-2 focus-within:outline-ring">
          <span class="size-4.5 text-muted-foreground" :class="busy && busy === url ? 'icon-[lucide--loader-circle] animate-spin' : url ? 'icon-[lucide--globe]' : 'icon-[lucide--search]'" />
          <input v-model="q" autofocus spellcheck="false" :placeholder="t('deskbar.search')" class="flex-1 min-w-0 bg-transparent outline-none">
        </label>
        <button v-if="url" type="submit" class="tip ib bg-primary text-primary-foreground" :data-tip="t('deskbar.addUrl')" :aria-label="t('deskbar.addUrl')"><span class="icon-[lucide--plus] size-5.5" /></button>
        <button type="button" class="tip ib" :data-tip="t('deskbar.pickFile')" :aria-label="t('deskbar.pickFile')" @click="browse(false)"><span class="icon-[lucide--file-plus] size-5.5" /></button>
        <button type="button" class="tip ib" :data-tip="t('deskbar.pickDir')" :aria-label="t('deskbar.pickDir')" @click="browse(true)"><span class="icon-[lucide--folder-plus] size-5.5" /></button>
        <button type="button" class="tip ib" :data-tip="t('deskbar.done')" :aria-label="t('deskbar.done')" @click="emit('close')"><span class="icon-[lucide--check] size-5.5" /></button>
      </form>
      <div class="h-[52vh] overflow-y-auto -mx-1 px-1 grid grid-cols-[repeat(auto-fill,minmax(92px,1fr))] gap-1 content-start">
        <button v-for="a in found" :key="a.target" class="app relative rounded-xl p-2 flex flex-col items-center gap-1.5 hover:bg-accent" :class="{ on: has(a.target) }" :aria-pressed="has(a.target)" @click="toggle(a)">
          <img v-if="a.icon" :src="a.icon" alt="" class="size-11 object-contain" :class="{ 'animate-pulse': busy === a.target }">
          <span v-else class="icon-[lucide--app-window] size-11 text-muted-foreground/60" />
          <span class="text-xs leading-tight line-clamp-2 break-words w-full text-center">{{ a.name }}</span>
          <span v-if="has(a.target)" class="absolute top-1.5 right-1.5 size-5 rounded-full bg-primary text-primary-foreground grid place-items-center"><span class="icon-[lucide--check] size-3.5" /></span>
        </button>
        <span v-if="loading && !known.length" class="col-span-full mx-auto mt-16 icon-[lucide--loader-circle] size-7 animate-spin text-muted-foreground" />
        <span v-else-if="!found.length && !url" class="col-span-full mx-auto mt-16 icon-[lucide--search-x] size-8 text-muted-foreground" />
      </div>
    </DialogContent>
  </Dialog>
</template>

<style scoped>
.ib { width: 44px; height: 44px; border-radius: 12px; display: grid; place-items: center; flex: none; transition: background .15s; }
.ib:not(.bg-primary):hover { background: var(--accent); }
.app.on { outline: 2px solid var(--primary); outline-offset: -2px; }
button:focus-visible { outline: 2px solid var(--ring); outline-offset: -2px; }
.tip { position: relative; }
.tip::before { content: attr(data-tip); position: absolute; left: 50%; top: calc(100% + 6px); z-index: 60; transform: translate(-50%, -4px); padding: 4px 9px; border-radius: 8px; background: var(--foreground); color: var(--background); font-size: 12px; line-height: 1.4; white-space: nowrap; opacity: 0; pointer-events: none; transition: opacity .12s, transform .18s; }
.tip:last-child::before { left: auto; right: 0; transform: translate(0, -4px); }
.tip:hover::before, .tip:focus-visible::before { opacity: 1; transform: translate(-50%, 0); transition-delay: .2s; }
.tip:last-child:hover::before, .tip:last-child:focus-visible::before { transform: none; }
</style>
