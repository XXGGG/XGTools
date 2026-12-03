/**
 * 本机大模型（Ollama）的设置：连哪、用哪个模型、每个功能开不开思考。
 *
 * 设置页「大模型」改这里，存在 llm.json。用到它的地方：
 *  - 翻译：翻译引擎链里的本机 AI 引擎，开不开思考看 think.translate（默认关，开了一句话要想十几秒）
 *  - 提示词：Anima 打磨，think.prompt
 *  - 笔记：改写、续写这些，think.notes
 *  - 翻译设置里的「AI 自定义接口」和这里是同一个本机模型，两边改了互相同步（syncTranslateCustom / fromTranslateCustom）
 * 本机没装 Ollama 或者没有这个模型时，这些功能自己退回原来的做法（翻译链、直译），不报错。
 */
import { LazyStore } from '@tauri-apps/plugin-store'
import { invoke } from '@tauri-apps/api/core'

export type LlmFeature = 'translate' | 'prompt' | 'notes'

export type LlmCfg = {
  url: string
  model: string
  /**
   * 翻译单独用的模型，空 = 跟上面那个一样。
   * 翻译可以换成专门的翻译模型（比如腾讯 Hy-MT3），提示词、笔记还用通用模型
   */
  translateModel: string
  think: Record<LlmFeature, boolean>
}

export const LLM_DEFAULTS: LlmCfg = {
  url: 'http://127.0.0.1:11434',
  model: 'qwen3.5:9b',
  translateModel: '',
  think: { translate: false, prompt: false, notes: false },
}

const store = new LazyStore('llm.json')
let cache: LlmCfg | null = null

export async function loadLlm(): Promise<LlmCfg> {
  if (cache) return cache
  await store.init()
  const saved = (await store.get<Partial<LlmCfg>>('config')) ?? {}
  cache = { ...LLM_DEFAULTS, ...saved, think: { ...LLM_DEFAULTS.think, ...(saved.think ?? {}) } }
  return cache
}

export async function saveLlm(c: LlmCfg) {
  cache = c
  await store.set('config', c)
  await store.save()
}

/* ── 和翻译设置里的「AI 自定义接口」对齐：那边存的是 OpenAI 兼容地址（Ollama 是 <地址>/v1） ── */

const settingsStore = new LazyStore('settings.json')
type AiConfig = { api_key: string; api_url: string; model: string }

/** 「大模型」改了：把翻译的「AI 自定义接口」也指到同一个本机模型（提前给翻译配好，不用再填一遍） */
export async function syncTranslateCustom(c: LlmCfg) {
  await settingsStore.init()
  const cfgs = (await settingsStore.get<Record<string, AiConfig>>('translate_ai_configs')) ?? {}
  const cur = cfgs.custom ?? { api_key: '', api_url: '', model: '' }
  cfgs.custom = { api_key: cur.api_key || 'ollama', api_url: `${c.url.replace(/\/+$/, '')}/v1`, model: c.translateModel || c.model }
  await settingsStore.set('translate_ai_configs', cfgs)
  await settingsStore.save()
}

/** 翻译那边改了「AI 自定义接口」、而且指的是本机：反过来更新「大模型」 */
export async function fromTranslateCustom(cfg: AiConfig) {
  const base = cfg.api_url.trim().replace(/\/+$/, '').replace(/\/chat\/completions$/, '').replace(/\/v1$/, '')
  if (!/^https?:\/\/(localhost|127\.0\.0\.1|\[::1\])(:\d+)?$/i.test(base)) return
  const c = await loadLlm()
  const m = cfg.model || c.model
  // 翻译这边换的模型只算「翻译用的模型」，不去动提示词、笔记用的那个
  const translateModel = m === c.model ? '' : m
  if (c.url === base && c.translateModel === translateModel) return
  await saveLlm({ ...c, url: base, translateModel })
}

/** 某个功能要不要开思考（模型不支持思考时永远是关） */
export async function thinkFor(f: LlmFeature) {
  return (await loadLlm()).think[f]
}

export type LocalModel = { name: string; size: number; think: boolean; vision: boolean }

/**
 * 问本机 Ollama 一次，走 Rust 转发（ollama_call）而不是网页里 fetch：
 * 正式版页面的来源是 http://tauri.localhost，Ollama 默认不认，直接 403（开发版不受影响，所以以前没发现）。
 */
async function ollama(url: string, path: string, body?: unknown): Promise<{ ok: boolean; status: number; json: any }> {
  const [status, json] = await invoke<[number, any]>('ollama_call', { url, path, body: body ?? null })
  return { ok: status >= 200 && status < 300, status, json }
}

/** 列出本机 Ollama 里的模型，顺便看每个支不支持思考、看图；连不上返回 null */
export async function listLocalModels(url: string): Promise<LocalModel[] | null> {
  try {
    const r = await ollama(url, '/api/tags')
    if (!r.ok) return null
    const { models = [] } = r.json as { models?: { name: string; size: number }[] }
    return await Promise.all(models.map(async (m) => {
      const caps = await capabilities(url, m.name)
      return { name: m.name, size: m.size, think: caps.includes('thinking'), vision: caps.includes('vision') }
    }))
  }
  catch {
    return null
  }
}

async function capabilities(url: string, model: string): Promise<string[]> {
  try {
    const r = await ollama(url, '/api/show', { model })
    return r.ok ? (r.json.capabilities ?? []) : []
  }
  catch {
    return []
  }
}

type Msg = { role: 'system' | 'user' | 'assistant'; content: string }

/**
 * 问本机模型一次（不流式）。feature 决定开不开思考；json=true 时要求它只回 JSON。
 * 连不上 / 没这个模型就抛错，调用方自己决定退回什么。
 */
export async function askLocal(feature: LlmFeature, messages: Msg[], opts: { json?: boolean; temperature?: number } = {}): Promise<string> {
  const c = await loadLlm()
  const r = await ollama(c.url, '/api/chat', {
    model: c.model, messages, stream: false, think: c.think[feature], keep_alive: '30m',
    ...(opts.json ? { format: 'json' } : {}),
    options: { temperature: opts.temperature ?? 0.3, num_ctx: 8192 },
  })
  if (!r.ok) throw new Error(`本机模型没响应（${r.status}）：${JSON.stringify(r.json).slice(0, 120)}`)
  return (r.json?.message?.content ?? '').trim()
}
