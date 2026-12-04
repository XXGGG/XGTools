<script setup lang="ts">
/**
 * 截图翻译 → 识字语言：中英文随安装包带着，其他文字体系（俄、日、韩、拉丁语系）按需下载 / 删除。
 * 装了哪些，截图识字时就自动用哪些，不用手动切换。下载和挑结果的规则都在后端 ocr_packs.rs。
 */
import { onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { Button } from '@/components/ui/button'
import InfoTip from '@/components/InfoTip.vue'
import { useI18n } from '@/i18n'

const { t } = useI18n()

type Pack = { id: string; size: number; installed: boolean }
const packs = ref<Pack[]>([])
const busy = ref<string | null>(null)
const progress = ref(0)
const error = ref('')

const NAME: Record<string, string> = {
  ru: 'shot.ocrRu', ja: 'shot.ocrJa', ko: 'shot.ocrKo', latin: 'shot.ocrLatin',
}
const mb = (n: number) => `${(n / 1024 / 1024).toFixed(0)} MB`

async function refresh() {
  packs.value = await invoke<Pack[]>('ocr_packs_list')
}

async function install(id: string) {
  busy.value = id
  progress.value = 0
  error.value = ''
  try {
    await invoke('ocr_pack_install', { id })
  } catch (e) {
    error.value = String(e)
  } finally {
    busy.value = null
    await refresh()
  }
}

async function remove(id: string) {
  busy.value = id
  error.value = ''
  try {
    await invoke('ocr_pack_remove', { id })
  } catch (e) {
    error.value = String(e)
  } finally {
    busy.value = null
    await refresh()
  }
}

let un: UnlistenFn | null = null
onMounted(async () => {
  await refresh()
  un = await listen<{ id: string; loaded: number; total: number }>('ocr-pack-progress', (e) => {
    if (e.payload.id === busy.value && e.payload.total) progress.value = Math.round((e.payload.loaded / e.payload.total) * 100)
  })
})
onUnmounted(() => un?.())
</script>

<template>
  <div class="p-4 border rounded-lg space-y-3">
    <div class="flex items-center gap-3">
      <div class="flex items-center justify-center w-9 h-9 rounded-md text-muted-foreground">
        <span class="icon-[lucide--scan-text] w-5 h-5" />
      </div>
      <h3 class="font-medium flex items-center gap-1.5">{{ t('shot.ocrLangs') }}<InfoTip :text="t('shot.ocrLangsHint')" /></h3>
    </div>
    <div class="rounded-lg border divide-y">
      <div class="flex items-center gap-3 px-3 py-2.5 text-sm">
        <span class="flex-1">{{ t('shot.ocrZhEn') }}</span>
        <span class="text-xs text-muted-foreground">{{ t('shot.ocrBuiltin') }}</span>
      </div>
      <div v-for="p in packs" :key="p.id" class="flex items-center gap-3 px-3 py-2.5 text-sm">
        <span class="flex-1">{{ t(NAME[p.id] ?? p.id) }}</span>
        <span class="text-xs text-muted-foreground tabular-nums">{{ mb(p.size) }}</span>
        <Button v-if="!p.installed" size="sm" variant="outline" class="min-w-20" :disabled="!!busy" @click="install(p.id)">
          {{ busy === p.id ? t('shot.ocrDownloading', { pct: progress }) : t('shot.ocrDownload') }}
        </Button>
        <Button v-else size="sm" variant="ghost" class="min-w-20 text-muted-foreground" :disabled="!!busy" @click="remove(p.id)">
          {{ busy === p.id ? '…' : t('shot.ocrRemove') }}
        </Button>
      </div>
    </div>
    <p v-if="error" class="text-xs text-red-500 wrap-break-word">{{ error }}</p>
  </div>
</template>
