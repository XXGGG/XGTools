<script setup lang="ts">
/**
 * 多功能 → 鼠标指针：三选一，点一下整台电脑的指针就换掉（src-tauri/src/cursor_commands.rs）。
 * 只在 Windows 上有这一页，macOS 不让软件换系统指针。
 */
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { useI18n } from '@/i18n'
import { ANIM, CURSORS, KITS, cursorSvg, type Cursor, type Kit } from '@/lib/cursors/design'
import { ROLES, buildCursor, cssCursor } from '@/lib/cursors/build'

const { t } = useI18n()

type Choice = Kit | 'original'
const now = ref<Choice>('original')
const busy = ref<Choice | null>(null)
const error = ref('')
/** 下面那一格格预览用哪套颜色：换回原来的之后，停在最后看的那套 */
const look = ref<Kit>('white')

const choices = computed(() => [
  { id: 'original' as const, name: t('dock.cursorOriginal') },
  { id: 'white' as const, name: t('dock.cursorWhite') },
  { id: 'black' as const, name: t('dock.cursorBlack') },
])
const system = ROLES.map(([k]) => CURSORS.find(c => c.k === k)!)
const by = (k: string) => CURSORS.find(c => c.k === k)!

/* 会动的两只：只在这一页开着时跑 */
const clock = ref(0)
let raf = 0
const tick = (ms: number) => { clock.value = ms; raf = requestAnimationFrame(tick) }
function draw(c: Cursor, kit: Kit, id: string) {
  const a = c.parts.find(p => p.anim)?.anim
  return cursorSvg(c, KITS[kit][0], KITS[kit][1], { id, t: a && clock.value ? clock.value / ANIM[a][0] % 1 : undefined })
}

function b64(u: Uint8Array) {
  let s = ''
  for (let i = 0; i < u.length; i += 0x8000) s += String.fromCharCode(...u.subarray(i, i + 0x8000))
  return btoa(s)
}

async function refresh() {
  now.value = (await invoke<Kit | null>('cursor_status')) ?? 'original'
  if (now.value !== 'original') look.value = now.value
}

async function pick(id: Choice) {
  if (busy.value || id === now.value) return
  busy.value = id
  error.value = ''
  try {
    if (id === 'original') await invoke('cursor_restore')
    else {
      look.value = id
      const files = []
      for (const [k, role] of ROLES) {
        const f = await buildCursor(k, id)
        files.push({ role, ext: f.ext, b64: b64(f.data) })
      }
      await invoke('cursor_apply', { set: id, name: `XGTools ${t(id === 'white' ? 'dock.cursorWhite' : 'dock.cursorBlack')}`, files })
    }
  } catch (e) { error.value = String(e) }
  await refresh().catch(e => { error.value = String(e) })
  busy.value = null
}

onMounted(() => {
  refresh().catch(e => { error.value = String(e) })
  if (!matchMedia('(prefers-reduced-motion: reduce)').matches) raf = requestAnimationFrame(tick)
})
onBeforeUnmount(() => cancelAnimationFrame(raf))
</script>

<template>
  <div class="flex-1 overflow-y-auto space-y-5 w-full p-1">
    <div class="grid grid-cols-3 gap-3" role="radiogroup" :aria-label="t('dock.tabCursor')">
      <button v-for="c in choices" :key="c.id" role="radio" :aria-checked="now === c.id" :disabled="!!busy"
        class="rounded-2xl border p-3 flex flex-col gap-2 transition-colors"
        :class="now === c.id ? 'border-primary bg-primary/10' : 'hover:bg-accent/50'" @click="pick(c.id)">
        <div class="h-28 rounded-xl flex items-center justify-center gap-3"
          :class="c.id === 'black' ? 'bg-[#1b1c20]' : c.id === 'white' ? 'bg-[#efeee9]' : 'bg-muted'">
          <span v-if="c.id === 'original'" class="icon-[lucide--mouse-pointer-2] size-10 text-muted-foreground" />
          <template v-else>
            <span v-for="k in ['arrow', 'link', 'wait']" :key="k" class="cur size-14" v-html="draw(by(k), c.id, `${c.id}-${k}`)" />
          </template>
        </div>
        <div class="flex items-center justify-center gap-1.5 text-sm font-medium">
          <span v-if="busy === c.id" class="icon-[lucide--loader-circle] size-4 animate-spin" />
          <span v-else-if="now === c.id" class="icon-[lucide--circle-check] size-4 text-primary" />
          {{ c.name }}
        </div>
      </button>
    </div>

    <p v-if="error" class="text-sm text-destructive">{{ error }}</p>

    <div class="grid grid-cols-[repeat(auto-fill,minmax(104px,1fr))] gap-3">
      <div v-for="c in system" :key="c.k" class="space-y-1.5 text-center" :style="{ cursor: cssCursor(c, look) }">
        <div class="h-20 rounded-xl flex items-center justify-center" :class="look === 'black' ? 'bg-[#1b1c20]' : 'bg-[#efeee9]'">
          <span class="cur size-14" v-html="draw(c, look, `g-${c.k}`)" />
        </div>
        <div class="text-xs text-muted-foreground">{{ t(`dock.cur_${c.k}`) }}</div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.cur :deep(svg) { width: 100%; height: 100%; overflow: visible; display: block; }
</style>
