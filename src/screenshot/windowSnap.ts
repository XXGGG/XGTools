import { invoke } from '@tauri-apps/api/core'
import Flatbush from 'flatbush'
import type { PixelSnap, PxRect } from './pixelSnap'

// ─── 类型定义（与 Rust 端一致，min/max 格式） ──────────

/** 后端返回的元素矩形（物理像素，屏幕坐标） */
export interface ElementRect {
  min_x: number
  min_y: number
  max_x: number
  max_y: number
}

/** 后端返回的窗口元素 */
export interface WindowElement {
  element_rect: ElementRect
  window_id: number
  corner_radius: number
  /** z 序,0 = 最顶层 */
  z_order: number
}

/** 显示用矩形（CSS 像素，相对截图窗口） */
export interface SnapRect {
  x: number
  y: number
  w: number
  h: number
}

function rectsEqual(a: SnapRect | null, b: SnapRect | null): boolean {
  if (a === null && b === null) return true
  if (a === null || b === null) return false
  return a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h
}

// ─── WindowSnapManager ────────────────────────────────

export class WindowSnapManager {
  /** Flatbush RTree（窗口级空间索引） */
  private rTree: Flatbush | undefined
  /** 窗口元素列表（与 RTree 索引对应） */
  private windowElements: ElementRect[] = []
  /** 窗口圆角半径列表（与 windowElements 平行） */
  private windowCornerRadii: number[] = []
  /** 窗口 z 序（与 windowElements 平行,0 = 最顶层） */
  private windowZ: number[] = []
  /**
   * 屏幕本身的圆角（CSS px）。MacBook 自带屏四个角是圆的,后端把整块屏当成
   * window_id = 0 的「窗口」一起给过来(见 window_detect_mac.rs);Windows 没有这一项,恒为 0
   */
  screenCornerRadius = 0

  /**
   * 像素级抓框器,截屏后由外面喂好一帧再挂上来。
   * 有它的时候,层级 = [元素, 容器, …, 窗口];没有就只有窗口。
   */
  pixel: PixelSnap | null = null

  /** 缩放因子 */
  private scaleFactor = 1
  /** 显示器偏移（物理像素） */
  private monitorX = 0
  private monitorY = 0
  /** 显示器尺寸（CSS 像素） */
  private monitorW = 0
  private monitorH = 0

  /** Flatbush 就绪（允许窗口级查询） */
  private initReady = false

  /** 当前吸附的目标矩形（CSS 像素），null 表示无吸附 */
  snapRect: SnapRect | null = null

  /** 动画相关 */
  private animRect: SnapRect | null = null
  private animStart: SnapRect | null = null
  private animTarget: SnapRect | null = null
  private animStartTime = 0
  private readonly ANIM_DURATION = 100

  /** 元素层级列表（CSS 像素）：[0]=最深子元素, [last]=根窗口 */
  private elementLevels: SnapRect[] = []
  /** 元素层级对应的原始窗口索引（与 elementLevels 平行） */
  private elementLevelWindowIndices: number[] = []
  /** 当前选中的层级索引 */
  private currentLevel = 0
  /** 当前吸附窗口的圆角半径 */
  private currentCornerRadius = 0

  /** 异步查询状态 */
  private queryRunning = false
  private pendingQuery: { cssX: number; cssY: number } | null = null
  /** 上次查询的鼠标位置（用于检测鼠标是否移动了，重置 level） */
  private lastQueryPos: { cssX: number; cssY: number } | null = null

  /** 异步结果回调 */
  onAsyncUpdate?: () => void

  /**
   * 初始化：获取窗口列表构建 Flatbush + 后台初始化 UIElements
   */
  async init(
    scaleFactor: number,
    monitorX: number,
    monitorY: number,
    monitorW: number,
    monitorH: number,
  ) {
    this.scaleFactor = scaleFactor
    this.monitorX = monitorX
    this.monitorY = monitorY
    this.monitorW = monitorW
    this.monitorH = monitorH

    console.warn(`[WindowSnap] init: sf=${scaleFactor}, mon=(${monitorX},${monitorY}), size=(${monitorW}x${monitorH})`)

    // 1. 获取窗口列表（独立于 UIElements，不走 COM thread）
    let windowElements: WindowElement[]
    try {
      windowElements = await invoke<WindowElement[]>('get_visible_windows')
      console.warn(`[WindowSnap] got ${windowElements.length} windows`)
    } catch (e) {
      console.error('[WindowSnap] get_visible_windows FAILED:', e)
      return
    }

    // 2. 构建 Flatbush RTree
    this.windowElements = []
    this.windowCornerRadii = []
    this.windowZ = []
    this.screenCornerRadius = windowElements.find((we) => we.window_id === 0)?.corner_radius ?? 0
    windowElements.forEach((we) => {
      this.windowElements.push(we.element_rect)
      this.windowCornerRadii.push(we.corner_radius)
      this.windowZ.push(we.z_order)
    })
    if (this.windowElements.length > 0) {
      this.rTree = new Flatbush(this.windowElements.length)
      this.windowElements.forEach((r) => {
        this.rTree!.add(r.min_x, r.min_y, r.max_x, r.max_y)
      })
      this.rTree.finish()
    }

    // 3. Flatbush 就绪 → 立即允许窗口级查询
    this.initReady = true
    console.warn(`[WindowSnap] READY: ${this.windowElements.length} windows in Flatbush`)

    // 深度检测已禁用（透明窗口下 UIAutomation 会穿透到被遮挡窗口）
    // 只使用 Flatbush 窗口级吸附
  }

  /**
   * Flatbush 窗口级命中检测:返回鼠标点上**最顶层**那个窗口的索引。
   * 被它盖住的窗口在这个点上根本看不见,截出来也是上面这个的内容,没必要当候选。
   */
  private hitTestWindow(physX: number, physY: number): number | null {
    if (!this.rTree) return null
    const indices = this.rTree.search(physX, physY, physX, physY)
    if (!indices.length) return null
    indices.sort((a, b) => this.windowZ[a] - this.windowZ[b])
    return indices[0]
  }

  /** 物理像素 ElementRect → CSS 像素 SnapRect，裁剪到可视区域 */
  private physToCSS(r: ElementRect): SnapRect | null {
    let rx = (r.min_x - this.monitorX) / this.scaleFactor
    let ry = (r.min_y - this.monitorY) / this.scaleFactor
    let rw = (r.max_x - r.min_x) / this.scaleFactor
    let rh = (r.max_y - r.min_y) / this.scaleFactor

    const right = Math.min(rx + rw, this.monitorW)
    const bottom = Math.min(ry + rh, this.monitorH)
    rx = Math.max(0, rx)
    ry = Math.max(0, ry)
    rw = right - rx
    rh = bottom - ry

    if (rw <= 0 || rh <= 0) return null
    return { x: rx, y: ry, w: rw, h: rh }
  }


  /** 鼠标移动时更新吸附目标 */
  update(cssX: number, cssY: number) {
    if (!this.initReady) return
    // 鼠标移动到新位置 → 重置层级到 0（z-order 最高的顶层窗口）
    // 用户可以滚轮切换到更底层的窗口
    if (!this.lastQueryPos || Math.abs(cssX - this.lastQueryPos.cssX) > 2 || Math.abs(cssY - this.lastQueryPos.cssY) > 2) {
      this.currentLevel = 0
    }
    this.lastQueryPos = { cssX, cssY }
    this.pendingQuery = { cssX, cssY }
    if (!this.queryRunning) {
      this.runQueryLoop()
    }
  }

  /**
   * 异步查询循环
   * 两层策略：Flatbush 窗口级 + UIAutomation 深度检测
   */
  private async runQueryLoop() {
    this.queryRunning = true

    while (this.pendingQuery) {
      const { cssX, cssY } = this.pendingQuery
      this.pendingQuery = null

      const physX = Math.round(cssX * this.scaleFactor + this.monitorX)
      const physY = Math.round(cssY * this.scaleFactor + this.monitorY)

      // 1. 鼠标点上最顶层的窗口
      const winIdx = this.hitTestWindow(physX, physY)
      const levels: SnapRect[] = []
      const levelWindowIndices: number[] = []
      const winPhys = winIdx !== null ? this.windowElements[winIdx] : null
      const winCss = winPhys ? this.physToCSS(winPhys) : null

      // 2. 像素层:在这个窗口范围里,从鼠标处往外找 元素 → 容器 → …
      //    像素坐标是截图坐标(显示器相对),窗口矩形是屏幕坐标,换算一下
      if (this.pixel?.ready) {
        const ix = physX - this.monitorX, iy = physY - this.monitorY
        const bounds: PxRect = winPhys
          ? { x0: winPhys.min_x - this.monitorX, y0: winPhys.min_y - this.monitorY, x1: winPhys.max_x - this.monitorX, y1: winPhys.max_y - this.monitorY }
          : { x0: 0, y0: 0, x1: this.pixel.w, y1: this.pixel.h }
        for (const r of this.pixel.findLevels(ix, iy, bounds)) {
          const css = this.physToCSS({ min_x: r.x0 + this.monitorX, min_y: r.y0 + this.monitorY, max_x: r.x1 + this.monitorX, max_y: r.y1 + this.monitorY })
          if (!css) continue
          // 和窗口本身差不多大的就不单列了,免得滚轮切一档没变化
          if (winCss && Math.abs(css.x - winCss.x) <= 2 && Math.abs(css.y - winCss.y) <= 2
            && Math.abs(css.w - winCss.w) <= 4 && Math.abs(css.h - winCss.h) <= 4) continue
          levels.push(css)
          levelWindowIndices.push(-1)   // -1 = 像素层,没有圆角
        }
      }

      // 3. 最外层是窗口
      if (winCss && winIdx !== null) {
        levels.push(winCss)
        levelWindowIndices.push(winIdx)
      }

      this.elementLevels = levels
      this.elementLevelWindowIndices = levelWindowIndices

      // 保持层级索引有效
      if (this.currentLevel >= this.elementLevels.length) {
        this.currentLevel = Math.max(0, this.elementLevels.length - 1)
      }

      // 更新圆角半径
      this.updateCornerRadius()

      // 更新吸附矩形
      if (this.elementLevels.length > 0) {
        this.setSnapTarget(this.elementLevels[this.currentLevel])
      } else {
        this.setSnapTarget(null)
      }

      this.onAsyncUpdate?.()
    }

    this.queryRunning = false
  }

  /** 设置吸附目标并触发动画 */
  private setSnapTarget(newRect: SnapRect | null) {
    if (!rectsEqual(this.snapRect, newRect)) {
      this.animStart = this.animRect ? { ...this.animRect } : null
      this.animTarget = newRect
      this.animStartTime = performance.now()
      this.snapRect = newRect
    }
  }

  /** 更新当前吸附窗口的圆角半径 */
  private updateCornerRadius() {
    if (this.elementLevelWindowIndices.length > 0 && this.currentLevel < this.elementLevelWindowIndices.length) {
      const winIdx = this.elementLevelWindowIndices[this.currentLevel]
      this.currentCornerRadius = winIdx >= 0 ? (this.windowCornerRadii[winIdx] ?? 0) : 0
    } else {
      this.currentCornerRadius = 0
    }
  }

  /** 获取当前吸附窗口的圆角半径 (CSS px) */
  getCornerRadius(): number {
    return this.currentCornerRadius
  }

  /** 滚轮切换层级（向下滚=往外一层,向上滚=往里一层） */
  cycleLevel(delta: number): boolean {
    if (this.elementLevels.length <= 1) return false

    const prev = this.currentLevel
    if (delta > 0) {
      // 向下滚 → 更底层窗口（index 增大）
      this.currentLevel = Math.min(this.currentLevel + 1, this.elementLevels.length - 1)
    } else {
      // 向上滚 → 更顶层窗口（index 减小）
      this.currentLevel = Math.max(this.currentLevel - 1, 0)
    }

    if (this.currentLevel !== prev) {
      this.updateCornerRadius()
      this.setSnapTarget(this.elementLevels[this.currentLevel])
      return true
    }
    return false
  }

  /** 获取层级信息 */
  get levelInfo(): { current: number; total: number } {
    return {
      current: this.currentLevel,
      total: this.elementLevels.length,
    }
  }

  /** 获取当前显示矩形（含动画插值） */
  getDisplayRect(): SnapRect | null {
    if (!this.animTarget) return null

    const elapsed = performance.now() - this.animStartTime
    const t = Math.min(1, elapsed / this.ANIM_DURATION)
    const ease = 1 - Math.pow(1 - t, 3)

    if (t >= 1) {
      this.animRect = { ...this.animTarget }
      return this.animRect
    }

    if (!this.animStart) {
      this.animRect = { ...this.animTarget }
      return this.animRect
    }

    this.animRect = {
      x: this.animStart.x + (this.animTarget.x - this.animStart.x) * ease,
      y: this.animStart.y + (this.animTarget.y - this.animStart.y) * ease,
      w: this.animStart.w + (this.animTarget.w - this.animStart.w) * ease,
      h: this.animStart.h + (this.animTarget.h - this.animStart.h) * ease,
    }
    return this.animRect
  }

  /** 动画是否进行中 */
  isAnimating(): boolean {
    return performance.now() - this.animStartTime < this.ANIM_DURATION
  }

  /** 重置所有状态 */
  reset() {
    this.rTree = undefined
    this.windowElements = []
    this.windowCornerRadii = []
    this.windowZ = []
    this.snapRect = null
    this.animRect = null
    this.animStart = null
    this.animTarget = null
    this.elementLevels = []
    this.elementLevelWindowIndices = []
    this.currentLevel = 0
    this.currentCornerRadius = 0
    this.queryRunning = false
    this.pendingQuery = null
    this.lastQueryPos = null
    this.initReady = false
  }
}
