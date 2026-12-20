/*
  中文描述 → Anima 提示词（用大模型打磨）。

  Anima（CircleStone Labs × Comfy Org 的动漫底模）同时吃 Danbooru 标签和英文自然语言，
  官方写法见 huggingface.co/circlestone-labs/Anima 的 README，要点：
  - 标签全小写、用空格不用下划线；顺序 = 质量/年代/安全 → 人数 → 角色 → 作品 → @画师 → 其他
  - 自然语言至少写两句，太短会出怪图；标签和句子可以混写
  - 画师要加 @ 前缀；权重要比 SDXL 给得重（如 (chibi:2)）
  - Aesthetic / Turbo 版别用 score_ 标签；Turbo 的负面提示词无效
  社区同类做法（Tomiigo/anima-prompt-pipeline、NeuralBooru、Civitai 上的 Anima system prompt）
  的共识是：低温度、只做「转写」不做「创作」、标签和句子都把属性绑在主语上。

  这里让模型只出「安全标签 + 人数 + 内容标签」和「英文句子」，质量前缀由程序按底模版本拼，
  免得模型乱加 score_ 或者漏掉。模型还要给一份中文回译，用户一眼能看出有没有被改意思。
*/
import { thinkFor } from '@/lib/llm'
import { invoke } from '@tauri-apps/api/core'
import { engineMeta, loadAiConfigs, loadChain, translateChain } from '@/lib/translateChain'
import type { PromptTag } from '@/lib/prompt/promptData'

export type AnimaVariant = 'base' | 'aesthetic' | 'turbo'

/** 质量前缀：Base 用官方推荐的那串；Aesthetic / Turbo 官方说别带 score_ */
export const ANIMA_PREFIX: Record<AnimaVariant, string> = {
  base: 'masterpiece, best quality, score_7',
  aesthetic: 'masterpiece, best quality',
  turbo: 'masterpiece, best quality',
}

/** 负面提示词：Turbo 是 CFG 1，负面不起作用，给空 */
export const ANIMA_NEGATIVE: Record<AnimaVariant, string> = {
  base: 'worst quality, low quality, score_1, score_2, score_3, artist name, blurry, jpeg artifacts, chromatic aberration',
  aesthetic: 'worst quality, low quality, artist name, blurry, jpeg artifacts, chromatic aberration',
  turbo: '',
}

// 2026-12-20 用户：描述不一定是人，也可能是物、场景、动作，所以规则和例子都不能默认「有个女孩」；
// 以前最后一个例子是「女孩握着红蜡烛」，小模型会把蜡烛抄进不相干的描述里，例子一律换成和人物无关、互不相干的
export const ANIMA_SYSTEM_PROMPT = `You turn a Chinese image description into a prompt for Anima, an anime text-to-image model trained on Danbooru tags and English captions.
The description can be about anything: a person, an animal, an object, a scene, a place or just an action. Do not assume there is a person.

Your job is TRANSCRIPTION, not creative writing. The user will check your Chinese back-translation word by word; anything they did not write is a mistake.

FAITHFULNESS (most important, overrides everything below)
- Every tag and every sentence must come from words in the user's description. If you cannot point to the Chinese words a tag came from, delete that tag.
- Never add people, nationality, species, colors, hair, body type, clothing, expression, emotion, lighting, weather, objects or actions the user did not write.
- Nothing from the examples below may appear in your answer unless the user wrote it too. The examples only show the format.
- If the user is vague, stay vague. Do not fill gaps.
- No person unless the user wrote one. If an action implies someone but no gender is written, say "a person" / "someone" and use no 1girl / 1boy tag.
- A named character, artist or series: keep it, written the way Danbooru writes it in English or romaji (e.g. 不知火舞 = shiranui mai, 初音未来 = hatsune miku). Never leave Chinese characters in TAGS, LITERAL or TEXT. Artist tags get an @ prefix.

CANDIDATE TAGS
- The user message may contain a list of candidate tags from the user's tag library. They are only a spelling reference: use one ONLY when its meaning is literally in the description. Most candidates will not apply; ignore those.

VERBS (image models need the exact verb; a weak verb gives the wrong pose)
- The user message may contain a VERB MAP. Each line is a Chinese verb from the description and the English it MUST become. Use that exact English in LITERAL and TEXT. Never fall back to a plain "hold / holding" when the map gives something else.
- Postures: 蹲 = squatting (not kneeling). 跪 = kneeling. 站 = standing. 坐 = sitting. 趴 = lying on stomach. 躺 = lying.
- Camera: 从下往上拍 = from below. 从上往下拍 = from above. 平视 = straight-on. 顶视 / 上帝视角 = "from above" tag + "viewed from directly above" in TEXT. 鸟瞰 = "from above, very wide shot" + "aerial view" in TEXT. 过肩镜头 = "over-the-shoulder shot" in TEXT only.

TAGS (one line, comma separated)
- Real Danbooru tags only, lowercase, spaces instead of underscores.
- No default tags: no safety tag (safe / sensitive / nsfw / explicit) and no "solo" unless the user's words call for it.
- Order: subject count (only if the user wrote a person), character, series, @artist, then appearance, clothing, expression, pose and action, objects, setting, framing.
- Held objects: "holding x" plus the object tag; a color the user gave goes on the object.
- If no real tag fits an idea, leave it out of the tags and say it in the text. Never invent tags.
- Do NOT write quality tags (masterpiece, best quality, score_*, highres). The app adds them.

TEXT (1 to 4 short English sentences)
- Same content as the tags, nothing more. Start with what the user described first (a person, a thing or a place), then what happens.
- Bind every attribute to its owner. With several subjects, describe each separately and say who does what to whom.
- Only when there are two or more people: only ONE person's appearance may stay in TAGS; every other person's appearance goes in TEXT, in that person's own sentence. A sentence about who does what starts with position + noun ("The woman on the left …", "The man on the right …"), not a pronoun.
- No quality words, no poetic filler, no mood words, no camera jargon the user did not ask for.

USER REMINDERS
- If the message contains a REMINDERS section, those are the user's standing rules. Follow them strictly; they override the defaults above.

CHECK BEFORE ANSWERING
- Re-read the user's description. Remove every tag or phrase that is not in it. Check every VERB MAP line was used.

LITERAL
- The user's description translated into ONE natural English sentence, same meaning, nothing added or dropped. No subject the user did not write.

TAGS_ZH
- The Chinese meaning of each tag, in the same order as TAGS, comma separated, one item per tag.

ZH
- A faithful Chinese translation of TEXT only (not the tags), so the user can check the polished sentences did not change the meaning.

Output JSON only, no markdown fences:
{"tags": "...", "tags_zh": "...", "literal": "...", "text": "...", "zh": "..."}

Examples (format only)
Input: 桌上放着一杯冒热气的咖啡
Output: {"tags": "cup, coffee, steam, table", "tags_zh": "杯子, 咖啡, 蒸汽, 桌子", "literal": "A cup of steaming coffee on the table.", "text": "A cup of coffee sits on a table. Steam rises from it.", "zh": "一杯咖啡放在桌上，热气从杯中升起。"}

Input: 夜晚的小巷，地面湿漉漉的
Output: {"tags": "night, alley, wet ground", "tags_zh": "夜晚, 小巷, 湿地面", "literal": "A narrow alley at night with a wet ground.", "text": "A narrow alley at night. The ground is wet.", "zh": "夜晚的小巷，地面是湿的。"}

Input: 站在雨里看着远方
Output: {"tags": "standing, rain, looking afar", "tags_zh": "站立, 雨, 眺望远方", "literal": "Someone standing in the rain, looking into the distance.", "text": "A person stands in the rain, looking into the distance.", "zh": "一个人站在雨里，望向远方。"}`

/**
 * 动词对照：描述里出现的手部 / 身体动词，程序先挑出来，连同必须用的英文一起塞给模型。
 * 12-20 用户：写「握着」「捧着」「扶着」，模型全给成 holding。小模型记不住系统提示词里一长串对照，
 * 只把这次描述里真出现的那几个放进用户消息，命中率高得多。长的词放前面，免得「握着」先被「握」截走。
 */
// [中文, 句子里的写法（X = 那样东西）, 对应的标签（没有合适的标准标签就空着）]
const VERB_MAP: [string, string, string][] = [
  ['紧握', 'grips X tightly, fingers closed around it', 'holding X'],
  ['攥着', 'clutches X tightly in a fist', 'holding X'], ['攥', 'clutches X tightly in a fist', 'holding X'],
  ['握着', 'grips X, fingers closed around it', 'holding X'], ['握住', 'grips X, fingers closed around it', 'holding X'], ['握', 'grips X, fingers closed around it', 'holding X'],
  ['捧着', 'cups X in both hands, palms up', 'holding X'], ['捧', 'cups X in both hands, palms up', 'holding X'],
  ['扶着', 'rests a hand on X to steady it (supporting it, not holding it)', ''], ['扶', 'rests a hand on X to steady it (supporting it, not holding it)', ''],
  ['端着', 'carries X level in front of the body on flat palms', 'holding X'], ['端', 'carries X level on flat palms', 'holding X'],
  ['托着', 'supports X from below on an open palm', 'holding X'], ['托', 'supports X from below on an open palm', 'holding X'],
  ['举着', 'raises X up high', 'holding X up'], ['举起', 'raises X up high', 'holding X up'],
  ['抱着', 'hugs X against the chest with both arms', 'hugging X'], ['搂着', 'has an arm wrapped around X', ''],
  ['提着', 'carries X hanging down from one hand by its handle', 'holding X'], ['拎着', 'carries X hanging down from one hand', 'holding X'],
  ['捏着', 'pinches X between thumb and finger', 'holding X'], ['夹着', 'holds X clamped between two fingers', 'holding X'],
  ['抓着', 'grabs X', 'grabbing X'], ['抓住', 'grabs X', 'grabbing X'], ['揪着', 'tugs at X in a tight fist', ''],
  ['拿着', 'holds X', 'holding X'], ['拿', 'holds X', 'holding X'],
  ['抚摸', 'gently strokes X', ''], ['摸着', 'lightly touches X', ''],
  ['按着', 'presses down on X', ''], ['压着', 'presses down on X', ''],
  ['推着', 'pushes X', 'pushing'], ['拉着', 'pulls X', 'pulling'], ['拽着', 'yanks X', 'pulling'],
  ['牵着', 'leads X by the hand', 'holding hands'], ['挽着', 'links arms with X', 'arm hug'],
  ['叼着', 'holds X in the mouth', 'X in mouth'], ['咬着', 'bites X', 'biting'],
  ['背着', 'carries X on the back', 'carrying'], ['扛着', 'carries X on the shoulder', 'carrying over shoulder'],
  ['靠着', 'leans against X', 'against X'], ['倚着', 'leans on X', ''], ['趴在', 'lies on the stomach on X', 'on stomach'],
  ['踩着', 'steps on X', 'stepping on X'], ['踢', 'kicks X', 'kicking'],
]
export function verbHints(description: string): string[] {
  let rest = description
  const out: string[] = []
  for (const [zh, en, tag] of VERB_MAP) {
    if (!rest.includes(zh)) continue
    out.push(`${zh}: in LITERAL and TEXT write "${en}"${tag ? `; tag "${tag}"` : '; no tag'}`)
    rest = rest.split(zh).join('　') // 用掉，免得「握着」之后「握」再算一次
  }
  return out
}

/**
 * 翻译浮窗里的「写法」预设：默认自然写（null），不指定是人是物；
 * 选了「主角」或「另一个人」才多出位置 + 称呼，句子主语固定成 The man on the right 这种（漫画工坊 12-19 实测不串）
 */
export interface PersonPreset { role: 'main' | 'other', pos: string, noun: string, picks: string[] }
export interface SubjectHint { subject: string, looks: string[], wears: string[] }
function joinList(xs: string[]): string {
  if (xs.length <= 1) return xs[0] ?? ''
  return `${xs.slice(0, -1).join(', ')} and ${xs[xs.length - 1]}`
}
/** 没配大模型时的写法：直译结果去掉开头的代词 / 泛指主语，换成预设主语，再拼上长相和衣服 */
function subjectSentence(s: SubjectHint, action: string): string {
  const clauses: string[] = []
  if (s.looks.length) clauses.push(`has ${joinList(s.looks)}`)
  if (s.wears.length) clauses.push(`wears ${joinList(s.wears)}`)
  let act = action.trim().replace(/[.。]+$/, '')
    .replace(/^(she|he|they|it|someone|a person|the person|(a|the) (young |little |old )?(girl|boy|woman|man))\s+/i, '')
  if (act) act = act[0].toLowerCase() + act.slice(1)
  const head = clauses.length ? `${s.subject} ${clauses.join(' and ')}` : s.subject
  if (!act) return `${head}.`
  return clauses.length ? `${head}; ${s.subject.replace(/^The/, 'the')} ${act}.` : `${head} ${act}.`
}

/**
 * 预设主语的兜底（模型老是漏）：句首的 He / She / They 换回预设主语；
 * 点选的长相衣服没写进句子的，前面补一句「The man on the right has … and wears ….」
 */
function withSubject(text: string, s: SubjectHint): string {
  let out = text.trim().replace(/(^|[.;!?]\s+)(He|She|They)\b/g, (_m, a: string) => `${a}${s.subject}`)
  if (!out) return out
  const missing = [...s.looks, ...s.wears].some(x => !out.toLowerCase().includes(x.toLowerCase()))
  if (missing) out = `${subjectSentence(s, '')} ${out}`
  return out
}

/** mode：ai = 大模型按 Anima 写法整理过；plain = 没配 AI 引擎，只做了直译 */
/** literal：整句直译（不加工的一句英文）；text：按 Anima 写法打磨过的描述 */
/** tagZh：每个标签的中文（模型给的；界面里库内词优先用词库的中文） */
export interface AnimaResult { tags: string, tagZh: Record<string, string>, literal: string, text: string, zh: string, engine: string, mode: 'ai' | 'plain' }

/**
 * 选一个 AI 引擎：翻译链里排在前面、配好了 Key 的 AI 引擎优先；一个都没配就返回 null。
 * 不写死任何厂商或本机模型 —— 用户在翻译设置里配的是在线的还是本机的、配没配，都按他的来。
 */
export async function pickAiEngine() {
  const [chain, cfgs] = await Promise.all([loadChain(), loadAiConfigs()])
  const ready = (id: string) => engineMeta(id)?.kind === 'ai' && !!cfgs[id]?.api_key
  const engine = chain.find(ready) ?? Object.keys(cfgs).find(ready)
  return engine ? { engine, config: cfgs[engine] } : null
}

/** 把底层报错翻成人话：最常见的是本机模型服务没开 */
function friendlyError(e: unknown, url?: string): Error {
  const msg = e instanceof Error ? e.message : String(e)
  const local = !!url && /127\.0\.0\.1|localhost/.test(url)
  if (/请求失败/.test(msg) && local)
    return new Error(`连不上本机的模型服务（${url}），确认它已经启动`)
  return new Error(msg)
}

/** 从模型回答里抠出 JSON（小模型偶尔会包一层 ```json 或者前后多说两句） */
function parseJson(raw: string): { tags?: string, tags_zh?: string, literal?: string, text?: string, zh?: string } {
  const s = raw.replace(/```(?:json)?/g, '')
  const a = s.indexOf('{'), b = s.lastIndexOf('}')
  if (a < 0 || b <= a) throw new Error('模型没按格式回答，再点一次试试')
  return JSON.parse(s.slice(a, b + 1))
}

/**
 * 标签再过一遍：去下划线、全小写（score_ 例外）、去掉模型硬塞的质量词、去重。
 * 也去掉模型爱默认塞的 safe / sensitive 和 solo（2026-10-14 用户：不要默认带这几个），
 * solo 只在用户自己写了「单人 / 独自」时留下。
 */
function cleanTags(tags: string, description = ''): string {
  const QUALITY = /^(masterpiece|best quality|high quality|good quality|normal quality|highres|absurdres|score_\d.*)$/
  const seen = new Set<string>()
  const PERSON: Record<string, string> = { girl: '1girl', woman: '1girl', boy: '1boy', man: '1boy' }
  const list = tags.split(',').map(t => t.trim()).filter(Boolean)
    .map(t => (/^score_/i.test(t) ? t : t.replace(/_/g, ' ').toLowerCase()))
    .map(t => PERSON[t] ?? t)
    .filter(t => t.split(/\s+/).length < 6 && !/\bx\b|\bit\b/.test(t))
    .filter(t => !QUALITY.test(t.toLowerCase()))
    .filter(t => !/^(safe|sensitive)$/.test(t) && (t !== 'solo' || /单人|独自|独身/.test(description)))
    .filter((t) => { const k = t.toLowerCase(); if (seen.has(k)) return false; seen.add(k); return true })
  // 不止一个人（2girls、multiple boys、或者同时有 1girl 和 1boy）时 solo 是错的，小模型老忘，这里兜底删掉
  const people = list.filter(t => /^(\d\+?|multiple )(girls?|boys?|others?)$/.test(t))
  const many = people.some(t => !/^1(girl|boy|other)$/.test(t)) || people.length > 1
  return (many ? list.filter(t => t !== 'solo') : list).join(', ')
}

/**
 * 从本地词库里挑候选标签给模型参考：中文描述按两字一组切开，词库里中文名含这些片段的词都算候选。
 * 小模型自己想标签时爱造词（enjoying、snow mountain top）、近义词选错（蹲写成 kneeling），
 * 给它一份「中文 → 真 Danbooru 标签」的对照表，选对的概率高很多。
 */
export function pickCandidates(description: string, library: PromptTag[], max = 40): PromptTag[] {
  // 只收「整个中文名都出现在描述里」的词：描述里有「女孩」不会把「韩国女孩」「恶魔女孩」也塞给模型
  // （上一版按两字片段打分，只要沾到「女孩」「红色」就进候选，小模型就照单全收，添油加醋）
  const desc = description.replace(/\s+/g, '')
  const hits: { t: PromptTag, len: number }[] = []
  for (const t of library) {
    const names = t.label.replace(/[(（][^)）]*[)）]/g, '').split(/[/、]/).map(n => n.replace(/^\d+/, '').trim()).filter(n => n.length >= 2)
    const best = names.filter(n => desc.includes(n)).sort((x, y) => y.length - x.length)[0]
    if (best) hits.push({ t, len: best.length })
  }
  hits.sort((x, y) => y.len - x.len)
  return hits.slice(0, max).map(h => h.t)
}

export async function polishForAnima(description: string, library: PromptTag[], hintTags: string[] = [], reminders = '', subject: SubjectHint | null = null): Promise<AnimaResult> {
  const picked = await pickAiEngine()
  // 没配 AI 引擎也能用：退回成普通翻译（免费 / 离线引擎），只给英文句子，不做 Anima 整理
  if (!picked) {
    const r = description.trim() ? await translateChain(description.trim(), 'en') : { text: '', engine: '' }
    const literal = subject ? subjectSentence(subject, r.text) : r.text.trim()
    return { tags: '', tagZh: {}, literal, text: '', zh: '', engine: r.engine, mode: 'plain' }
  }
  const { engine, config } = picked
  let user = description.trim() || '(no action written; describe only the subject below)'
  if (subject) {
    user += `\n\nSUBJECT PRESET: start LITERAL and TEXT with exactly "${subject.subject}" as the subject (never a pronoun).`
    if (subject.looks.length) user += ` This person has: ${subject.looks.join(', ')}.`
    if (subject.wears.length) user += ` This person wears: ${subject.wears.join(', ')}.`
    if (subject.looks.length || subject.wears.length) user += ' Put this appearance in LITERAL and TEXT, not in TAGS.'
  }
  const verbs = verbHints(description)
  if (verbs.length)
    user += `\n\nVERB MAP (X = the thing that verb acts on in the description; replace X with it, never write X or "it" for it; these words go into LITERAL / TEXT, only the short tag goes into TAGS):\n${verbs.join('\n')}`
  const cands = pickCandidates(description, library)
  if (cands.length)
    user += `\n\nCANDIDATE TAGS (spelling reference only; use one only if its meaning is literally in the description above):\n${cands.map(c => `${c.label} = ${c.value}`).join('\n')}`
  // 用户自己的长期提醒（面板里那个「提醒」框），优先级最高
  if (reminders.trim())
    user += `\n\nREMINDERS (the user's standing rules, follow strictly):\n${reminders.trim()}`
  if (hintTags.length)
    user += `\n\nThe user also picked these tags; keep them unless they contradict the description: ${hintTags.join(', ')}`
  let raw: string
  try {
    raw = await invoke<string>('ai_complete', {
      engine,
      aiConfig: { api_key: config.api_key, api_url: config.api_url || null, model: config.model || null, think: await thinkFor('prompt') },
      system: ANIMA_SYSTEM_PROMPT,
      user,
    })
  }
  catch (e) {
    throw friendlyError(e, config.api_url)
  }
  const j = neuterIfUnstated(parseJson(raw), [description, hintTags.join(' '), reminders, subject?.subject ?? ''].join(' '))
  if (subject) { j.literal = withSubject(j.literal ?? '', subject); j.text = withSubject(j.text ?? '', subject) }
  if (!j.tags && !j.text) throw new Error('模型没给出内容，再点一次试试')
  return { tags: cleanTags(j.tags ?? '', description), tagZh: pairTagZh(j.tags ?? '', j.tags_zh ?? ''), literal: (j.literal ?? '').trim(), text: (j.text ?? '').trim(), zh: (j.zh ?? '').trim(), engine, mode: 'ai' }
}

/**
 * 用户没写男女，就不许冒出「一个女孩」。
 * 「双手靠在一起」「在海边奔跑」这种没写主语的描述，小模型十有八九补成 a girl / 1girl
 * （2026-10-14 用户报的）。系统提示词里讲了还是会漏，这里兜底：描述、手选标签、提醒里都没有性别字眼时，
 * 删掉 1girl / 1boy 这类人数标签，句子里的 girl / boy / she / he 换成中性说法。
 */
const GENDER_WORDS = /[女男她他娘妹姐哥弟郎]|girl|boy|woman|man\b|female|male/i
function neuterIfUnstated(j: Record<string, string>, said: string) {
  if (GENDER_WORDS.test(said)) return j
  const en = (t = '') => t
    .replace(/\b(a|the) (young |little )?(girl|boy|woman|man)\b/gi, (_m, a: string) => (a[0] === a[0].toUpperCase() ? 'A person' : 'a person'))
    .replace(/\b(girl|boy)'s\b/gi, "person's")
    .replace(/\b(She|He)\b/g, 'The person').replace(/\b(she|he)\b/g, 'the person')
    .replace(/\b(Her|His)\b/g, 'Their').replace(/\b(her|his)\b/g, 'their').replace(/\b(herself|himself)\b/g, 'themselves')
  const zh = (t = '') => t.replace(/(一个)?(年轻的|小)?(女孩|男孩|少女|少年|女生|男生|女人|男人)/g, '一个人').replace(/[她他]/g, 'TA')
  const tags = (t = '') => t.split(',').map(x => x.trim()).filter(x => x && !/^\d\+?(girls?|boys?)$|^multiple (girls|boys)$/i.test(x)).join(', ')
  return { ...j, tags: tags(j.tags), literal: en(j.literal), text: en(j.text), zh: zh(j.zh) }
}

/** 模型给的 tags 和 tags_zh 按顺序一一配对（数量对不上就只配能配的） */
function pairTagZh(tags: string, zh: string): Record<string, string> {
  const en = tags.split(',').map(t => t.trim().replace(/_/g, ' ').toLowerCase())
  const cn = zh.split(/[,，、]/).map(t => t.trim())
  const out: Record<string, string> = {}
  en.forEach((t, i) => { if (t && cn[i]) out[t] = cn[i] })
  return out
}

/** 拼成最终可以贴进 ComfyUI 的正面提示词 */
export function buildAnimaPrompt(variant: AnimaVariant, tags: string, text: string, embed = false): string {
  // embed：把英文描述用括号包起来接在标签后面，整条提示词只有一行（用户 10-11 要的另一种写法）
  if (embed && text) return [ANIMA_PREFIX[variant], tags, `(${text})`].filter(Boolean).join(', ')
  const head = [ANIMA_PREFIX[variant], tags].filter(Boolean).join(', ')
  return text ? `${head}\n\n${text}` : head
}
