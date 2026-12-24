/**
 * 小鼠标指针：整套图形。画在 512×512 的格子里，拼成 SVG 字符串。
 * 预览和系统里用的 .cur / .ani 都从这里来（见 build.ts），改图只改这一份。
 *
 * 箭头的形状照守拙 Shouzhuo 的光标库重描（MIT License, Copyright (c) 2026 守拙Shouzhuo）。
 */
type El = { shape?: string; line?: string; w?: number; tf?: string }
type AnimKind = 'balls' | 'glass'
type Part = {
  tf?: string; solid?: string; w?: number; els?: El[]; anim?: AnimKind; at?: any
  det?: string[]; slash?: string; face?: number[]; dshape?: string[]
}
export type Cursor = { k: string; n: string; hot: [number, number]; parts: Part[] }

/** 两套颜色：[内部色, 边线色] */
export const KITS = { white: ['#F4F3F1', '#1F2328'], black: ['#1F2328', '#FFFFFF'] } as const
export type Kit = keyof typeof KITS

// 箭头和三只手：每只一条完整的轮廓，边线沿着它描一圈。手指之间是窄缝，被边线填满就成了指缝
const P = {
  arrow: 'M143.9 108.1A28.0 28.0 0 0 1 189.7 85.2L425.4 280.0A22.0 22.0 0 0 1 411.4 319.0L314.5 319.0A72.0 72.0 0 0 0 257.1 347.5L198.2 425.4A22.0 22.0 0 0 1 158.7 413.2Z',
  link: 'M118 366L79.5 330.0A38.0 38.0 0 0 1 73.9 281.2L79.4 272.9A32.9 32.9 0 0 1 128.2 266.2L128.2 266.2A12.1 12.1 0 0 0 148.0 254.3L147.3 251.5A18.7 18.7 0 0 1 146.9 248.5L138.1 91.8A37.7 37.7 0 0 1 173.8 52.0L173.8 52.0A37.7 37.7 0 0 1 213.5 88.2L218.7 224.3A8.0 8.0 0 0 0 226.7 232.0L227.0 232.0A8.0 8.0 0 0 0 235.0 224.0L235.0 215.0A31.0 31.0 0 0 1 266.0 184.0L268.0 184.0A31.0 31.0 0 0 1 299.0 215.0L299.0 228.0A8.0 8.0 0 0 0 307.0 236.0L307.0 236.0A8.0 8.0 0 0 0 315.0 228.0L315.0 226.0A30.0 30.0 0 0 1 345.0 196.0L345.0 196.0A30.0 30.0 0 0 1 375.0 226.0L375.0 238.0A8.0 8.0 0 0 0 383.0 246.0L384.9 246.0A6.1 6.1 0 0 0 391.0 239.9L391.0 239.9A20.7 20.7 0 0 1 414.6 219.4L420.1 220.2A30.2 30.2 0 0 1 446.0 250.1L446 292C446.0 389.4 402 460 296 460C210 460 156.0 401.5 118 366Z',
  grab: 'M110 366L69.5 328.0A38.0 38.0 0 0 1 63.9 279.2L70.3 269.5A32.5 32.5 0 0 1 117.7 262.2L117.7 262.2A12.0 12.0 0 0 0 136.5 248.9L130.1 230.4A10.0 10.0 0 0 1 129.9 229.6L109.7 148.8A32.3 32.3 0 0 1 133.3 109.6L134.6 109.3A32.3 32.3 0 0 1 173.8 132.8L191.1 202.4A8.4 8.4 0 0 0 204.0 207.4L204.0 207.4A8.4 8.4 0 0 0 207.7 199.7L200.2 104.3A33.3 33.3 0 0 1 230.8 68.5L232.2 68.4A33.3 33.3 0 0 1 268.0 99.0L275.3 191.9A8.3 8.3 0 0 0 283.4 199.5L283.4 199.5A8.3 8.3 0 0 0 291.9 192.0L300.4 103.5A33.3 33.3 0 0 1 336.8 73.5L338.1 73.7A33.3 33.3 0 0 1 368.1 110.0L359.2 202.4A9.5 9.5 0 0 0 361.3 209.3L361.3 209.3A9.5 9.5 0 0 0 377.9 205.8L392.1 152.9A30.4 30.4 0 0 1 429.3 131.4L433.1 132.4A30.4 30.4 0 0 1 455.2 166.8L438 268C419.0 379.4 394 460 288 460C202 460 147.9 401.6 110 366Z',
  grabbing: 'M126 366L89.3 330.6A37.0 37.0 0 0 1 81.7 287.9L86.5 278.1A31.7 31.7 0 0 1 132.0 265.2L132.0 265.2A11.1 11.1 0 0 0 149.1 254.5L141.8 196.5A30.7 30.7 0 0 1 168.5 162.2L168.5 162.2A30.7 30.7 0 0 1 203.1 191.7L203.8 214.2A8.0 8.0 0 0 0 211.8 222.0L212.0 222.0A8.0 8.0 0 0 0 220.0 214.0L220.0 172.0A32.0 32.0 0 0 1 252.0 140.0L252.0 140.0A32.0 32.0 0 0 1 284.0 172.0L284.0 210.0A8.0 8.0 0 0 0 292.0 218.0L292.0 218.0A8.0 8.0 0 0 0 300.0 210.0L300.0 176.1A32.0 32.0 0 0 1 334.0 144.1L334.0 144.1A32.0 32.0 0 0 1 364.0 176.1L364.0 216.0A8.0 8.0 0 0 0 372.0 224.0L372.0 224.0A8.0 8.0 0 0 0 380.0 216.0L380.0 201.3A28.2 28.2 0 0 1 411.1 173.2L411.1 173.2A31.1 31.1 0 0 1 439.0 203.0L442 280C445.8 378.6 394 450 290 450C210 450 163.4 402.1 126 366Z',
};
const E = 32;                       // 边线粗细（512 的格子里）
const rr = (x: number, y: number, w: number, h: number, r: number) => `M${x+r} ${y}H${x+w-r}A${r} ${r} 0 0 1 ${x+w} ${y+r}V${y+h-r}A${r} ${r} 0 0 1 ${x+w-r} ${y+h}H${x+r}A${r} ${r} 0 0 1 ${x} ${y+h-r}V${y+r}A${r} ${r} 0 0 1 ${x+r} ${y}Z`;
const circ = (cx: number, cy: number, r: number) => `M${cx-r} ${cy}A${r} ${r} 0 1 0 ${cx+r} ${cy}A${r} ${r} 0 1 0 ${cx-r} ${cy}Z`;
// 缩小的箭头边线不跟着变细
const arrowAt = (s = 1): Part => ({ tf: `translate(122 70) scale(${s}) translate(-122 -70)`, solid: P.arrow, w: 30 / s });
const dbl = (a: number): Part => ({ tf: `translate(256 256) rotate(${a})`, els: [
  { line: 'M0 -100V100', w: 52 },
  { shape: 'M0 -196L70 -104H-70Z' }, { shape: 'M0 196L70 104H-70Z' } ] });

// 每个指针：名字、热点、若干「块」。一块里的形状先一起描边再一起上色，所以拼起来的形状看不出缝；后画的块盖在前面的块上，有自己的边
export const CURSORS: Cursor[] = [
  { k:'arrow', n:'普通', hot:[122,70], parts:[ { solid: P.arrow } ] },
  { k:'link', n:'点击', hot:[173,42], parts:[ { solid: P.link } ] },
  { k:'text', n:'输入', hot:[256,256], parts:[ { els:[ { line:'M196 110H316M256 110V402M196 402H316', w:44 } ] } ] },
  { k:'wait', n:'等待', hot:[256,256], parts:[ { anim:'balls', at:{ cx:256, cy:256, R:138, r:66 } } ] },
  { k:'progress', n:'后台忙', hot:[122,58], parts:[ arrowAt(.74), { anim:'glass', at:{ cx:378, cy:372, s:1 } } ] },
  { k:'grab', n:'抓手', hot:[286,310], parts:[ { solid: P.grab } ] },
  { k:'grabbing', n:'抓住', hot:[286,310], parts:[ { solid: P.grabbing } ] },
  { k:'help', n:'帮助', hot:[180,110], parts:[ { els:[
      { line:'M176 180Q176 100 256 100Q336 100 336 174Q336 232 260 256V300', w:68 }, { shape: circ(260,398,40) } ] } ] },
  { k:'cross', n:'精确选择', hot:[256,256], parts:[ { els:[
      { line:'M256 92V196M256 316V420M92 256H196M316 256H420', w:36 }, { shape: circ(256,256,20) } ] } ] },
  { k:'pen', n:'手写', hot:[118,394], parts:[ { tf:'translate(118 394) rotate(-45)', els:[
      { shape:'M0 0L92 -40V40Z' }, { shape: rr(88,-40,212,80,12) }, { shape: rr(290,-40,58,80,26) } ],
    det:[ 'M92 -40V40', 'M292 -40V40' ], dshape:[ 'M0 0L34 -15V15Z' ] } ] },
  { k:'no', n:'不可用', hot:[256,256], parts:[ { els:[ { shape: circ(256,256,176) } ], det:[], slash:'M164 164L348 348' } ] },
  { k:'ns', n:'上下调整', hot:[256,256], parts:[ dbl(0) ] },
  { k:'ew', n:'左右调整', hot:[256,256], parts:[ dbl(90) ] },
  { k:'nwse', n:'斜向调整', hot:[256,256], parts:[ dbl(-45) ] },
  { k:'nesw', n:'斜向调整', hot:[256,256], parts:[ dbl(45) ] },
  { k:'move', n:'移动', hot:[256,256], parts:[ { tf:'translate(256 256) scale(.84)', els:[
      { line:'M0 -110V110M-110 0H110', w:64 }, { shape: circ(0,0,66) },
      { shape:'M0 -196L76 -110H-76Z' }, { shape:'M0 196L76 110H-76Z' }, { shape:'M-196 0L-110 76V-76Z' }, { shape:'M196 0L110 76V-76Z' } ] } ] },
  { k:'up', n:'候选', hot:[256,66], parts:[ { els:[ { shape:'M256 66L372 208H140Z' }, { line:'M256 200V418', w:72 } ] } ] },
  { k:'pin', n:'位置选择', hot:[256,444], parts:[ { els:[ { shape:'M256 444C204 370 140 304 140 220A116 116 0 1 1 372 220C372 304 308 370 256 444Z' } ], dshape:[ circ(256,218,46) ] } ] },
  { k:'person', n:'个人选择', hot:[256,190], parts:[ { els:[ { shape: circ(256,162,94) }, { shape:'M120 420C120 346 172 304 256 304C340 304 392 346 392 420Q392 448 364 448H148Q120 448 120 420Z' } ], face:[256,166,1.4] } ] },
];

// 三个小球绕着一圈转，像在三维里：圈是斜着看的椭圆，转到前面的球大、压在上面，转到后面的小
export const ANIM: Record<AnimKind, [number, number, (at: any, f: string, e: string, t: number) => string]> = { balls: [1300, .15, balls], glass: [2600, .3, glass] };   // 一圈多少毫秒、静止时停在哪一刻、怎么画
function balls({ cx, cy, R, r }: { cx: number; cy: number; R: number; r: number }, f: string, e: string, t: number) {
  const tilt = -0.32, ed = 30;
  const bs = [0, 1, 2].map(i => {
    const a = t * Math.PI * 2 + i * Math.PI * 2 / 3;
    const x0 = Math.cos(a) * R, y0 = Math.sin(a) * R * 0.38, z = Math.sin(a);
    const x = cx + x0 * Math.cos(tilt) - y0 * Math.sin(tilt), y = cy + x0 * Math.sin(tilt) + y0 * Math.cos(tilt);
    return { x, y, z, s: r * (0.78 + 0.3 * (z + 1) / 2) };
  }).sort((p, q) => p.z - q.z);
  return bs.map(b => `<circle cx="${b.x.toFixed(1)}" cy="${b.y.toFixed(1)}" r="${(b.s + ed).toFixed(1)}" fill="${e}"/><circle cx="${b.x.toFixed(1)}" cy="${b.y.toFixed(1)}" r="${b.s.toFixed(1)}" fill="${f}"/>`).join('');
}

// 小沙漏：前面一大半时间漏沙，漏完翻个身。翻的时候沙子滑到另一头，翻完正好接回开头
function glass({ cx, cy, s }: { cx: number; cy: number; s: number }, f: string, e: string, t: number) {
  const H = 72, half = (y: number) => 7 + 39 * Math.pow(Math.min(1, Math.abs(y) / 54), 1.1);         // 某个高度上瓶子里有多宽
  const fall = Math.min(1, t / .68), p = Math.max(0, (t - .68) / .32);
  const u = 2 * p - 2, turn = p < .5 ? .5 * Math.pow(2 * p, 4.7) : (u * u * (2.7 * u + 1.7) + 2) / 2;   // 慢慢起翻，翻过头一点再回来
  const lerp = (a: number, b: number, k: number) => a + (b - a) * k, mix = Math.min(1, Math.max(0, (p - .35) / .5));
  const band = (y0: number, y1: number) => { const n = 8, L: string[] = [], R: string[] = []; for (let i = 0; i <= n; i++) { const y = lerp(y0, y1, i / n), w = half(y); L.push(`${(-w).toFixed(1)} ${y.toFixed(1)}`); R.unshift(`${w.toFixed(1)} ${y.toFixed(1)}`); } return `M${L.join('L')}L${R.join('L')}Z`; };
  const sand: string[] = [];
  if (p > 0) sand.push(band(lerp(24, 4, mix), lerp(62, 44, mix)));                            // 正在翻：整堆沙子
  else {
    if (fall < .97) sand.push(band(-4 - 40 * Math.sqrt(1 - fall), -4));
    if (fall > .03) sand.push(band(62 - 38 * Math.sqrt(fall), 62));
  }
  const body = `M-58 ${-H}H58C58 -30 17 -22 17 0C17 22 58 30 58 ${H}H-58C-58 30 -17 22 -17 0C-17 -22 -58 -30 -58 ${-H}Z`;
  return `<g transform="translate(${cx} ${cy}) rotate(${(p > 0 ? turn * 180 : 0).toFixed(1)}) scale(${s})"><path d="${body}" fill="${e}" stroke="${e}" stroke-width="${2*28 + 14}" stroke-linejoin="round"/><path d="${body}" fill="${f}" stroke="${f}" stroke-width="14" stroke-linejoin="round"/>`
    + sand.map(d => `<path d="${d}" fill="${e}" stroke="${e}" stroke-width="6" stroke-linejoin="round"/>`).join('')
    + (p === 0 && fall < .97 ? `<path d="M0 -4V56" stroke="${e}" stroke-width="8" stroke-linecap="round"/>` : '') + '</g>';
}

// 画一只：边线色 e，内部色 f
/** t：会动的那只停在动画的哪一刻（0 到 1），不给就用静止时那一刻 */
export function cursorSvg(c: Cursor, f: string, e: string, { t, id = c.k, size }: { t?: number; id?: string; size?: number } = {}) {
  let out = '';
  for (const p of c.parts) {
    let g = '';
    if (p.anim) g = ANIM[p.anim][2](p.at, f, e, t ?? ANIM[p.anim][1]);
    else if (p.solid) g = `<path d="${p.solid}" fill="${e}" stroke="${e}" stroke-width="${2*(p.w || E)}" stroke-linejoin="round"/><path d="${p.solid}" fill="${f}"/>`;
    else if (p.els) {
      const el = (x: El, col: string, extra: boolean) => {
        const t = x.tf ? ` transform="${x.tf}"` : '';
        return x.shape
          ? `<path${t} d="${x.shape}" fill="${col}" stroke="${col}" stroke-width="${extra ? 2*E+16 : 16}" stroke-linejoin="round"/>`
          : `<path${t} d="${x.line}" fill="none" stroke="${col}" stroke-width="${(x.w ?? 0) + (extra ? 2*E : 0)}" stroke-linecap="round" stroke-linejoin="round"/>`;
      };
      g = p.els.map(x => el(x, e, true)).join('') + p.els.map(x => el(x, f, false)).join('');
      if (p.det) g += p.det.map(d => `<path d="${d}" fill="none" stroke="${e}" stroke-width="14" stroke-linecap="round"/>`).join('');
      if (p.slash) g += `<path d="${p.slash}" stroke="${e}" stroke-width="58" stroke-linecap="round"/>`;
      if (p.face) { const [x, y, k] = p.face; g += `<g transform="translate(${x} ${y}) scale(${k})"><circle cx="-25" cy="-9" r="11.5" fill="${e}"/><circle cx="25" cy="-9" r="11.5" fill="${e}"/><path d="M-22 19Q0 42 22 19" fill="none" stroke="${e}" stroke-width="15" stroke-linecap="round"/></g>`; }
      if (p.dshape) g += p.dshape.map(d => `<path d="${d}" fill="${e}"/>`).join('');
    }
    out += p.tf ? `<g transform="${p.tf}">${g}</g>` : g;
  }
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"${size ? ` width="${size}" height="${size}"` : ''}><defs><filter id="s${id}" filterUnits="userSpaceOnUse" x="-40" y="-40" width="592" height="600"><feDropShadow dx="0" dy="12" stdDeviation="12" flood-color="#000" flood-opacity=".26"/></filter></defs><g filter="url(#s${id})">${out}</g></svg>`;
}
