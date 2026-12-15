package main

// 观看：打开作品后的默认界面。整屏是画面，顶部只有返回、作品名和少量动作，底部是紧凑的播放条。
// 编辑、动画、特效、战斗、评审、交付都收在「编辑」「比较」「更多」里，随时一键回到这里；
// 相机、播放头、选中、本地修改在两种界面间共用，切换不丢。

import (
	"fmt"
	"math"
	"path/filepath"
	"strings"
	"time"

	"github.com/egoist/mygo/ui"
)

const (
	problemDelay = 900 * time.Millisecond  // 磁盘问题持续这么久才提示：半写文件、连续写入的中间态不闪
	failDelay    = 1500 * time.Millisecond // 渲染进程重启通常在这之内完成
	hintLife     = 2600 * time.Millisecond // 外部更新提示的总时长（与视口强调同步淡出）
)

type watchUI struct {
	scrubbing  bool
	resumePlay bool
	w          float32
	showTicks  bool
	why        bool // 展开问题原文
}

// ---- 模式切换 ----

// EnterDetail 进入编辑（上次所在的工作区）。
func (a *App) EnterDetail() {
	if a.detail {
		return
	}
	a.detail = true
	a.wt.scrubbing = false
	if !a.ws.needsDoc() && a.doc != nil {
		a.ws = WsLayout
	}
	a.logf("detail on (%s)", a.ws)
}

// LeaveDetail 回到观看。输入框里尚未提交的值先记为本地修改，与切换工作区相同。
func (a *App) LeaveDetail() {
	n := a.settleDrafts()
	a.ed.dragging, a.ed.scrubbing = false, false
	if !a.ws.needsDoc() {
		if a.doc == nil {
			a.detail = false
			a.page = 0
			a.logf("detail off → home")
			return
		}
		a.ws = WsLayout
	}
	a.detail = false
	if n > 0 {
		a.notify(fmt.Sprintf("正在输入的 %d 个值已记为未保存的修改", n), false)
	}
	a.logf("detail off")
}

// openTool 从观看进入某个工作区。
func (a *App) openTool(w Workspace) {
	a.detail = true
	a.SwitchWorkspace(w)
}

// ---- 反馈的出现时机 ----

func (a *App) problemVisible(now time.Time) bool {
	p := a.problem
	if p == nil {
		return false
	}
	return p.Stage == "untrusted" || now.Sub(p.Since) >= problemDelay
}

func (a *App) failVisible(now time.Time) bool {
	if len(a.frameErr) > 0 {
		return true
	}
	return a.vdFailure != "" && now.Sub(a.vdFailAt) >= failDelay
}

// feedbackTimers 让界面在问题到期时重绘一次。
// 问题的出现时机按真实时间算（文件写入发生在真实时间里），与界面动画的时钟无关。
func (a *App) feedbackTimers(c *ui.Context) {
	now := time.Now()
	if p := a.problem; p != nil && p.Stage != "untrusted" {
		if left := problemDelay - now.Sub(p.Since); left > 0 {
			c.After(left)
		}
	}
	if a.vdFailure != "" {
		if left := failDelay - now.Sub(a.vdFailAt); left > 0 {
			c.After(left)
		}
	}
}

// problemSentence：一句人能读懂的话 + 原始信息（按需展开）。
func (a *App) problemSentence() (string, string) {
	p := a.problem
	name := filepath.Base(p.File)
	keep := "画面保持上一版，改好后自动更新"
	if a.base == nil {
		keep = "改好后自动显示"
	}
	switch p.Stage {
	case "untrusted":
		return "这个脚本不在仓库里，确认来源可信后才会运行", p.Message
	case "parse":
		if strings.Contains(p.Message, "只写了一半") {
			return fmt.Sprintf("%s 还没写完整，%s", name, keep), p.Message
		}
		if p.Line > 0 {
			return fmt.Sprintf("%s 第 %d 行格式不对，%s", name, p.Line, keep), p.Message
		}
		return fmt.Sprintf("%s 格式不对，%s", name, keep), p.Message
	case "read":
		return fmt.Sprintf("读不到 %s，%s", name, keep), p.Message
	case "compose":
		if a.doc != nil && a.doc.Kind == SrcScript {
			return "脚本运行出错，" + keep, p.Message
		}
		return "项目有文件写错了，" + keep, p.Message
	}
	return "作品里有无法显示的内容，" + keep, p.Message
}

// conflictKey：冲突字段所属的大纲对象（展示实体之外的回到场景）。
func conflictKey(ptr string) string {
	if rest, ok := strings.CutPrefix(ptr, "/displays/@"); ok {
		id, _, _ := strings.Cut(rest, "/")
		return "d:" + id
	}
	if strings.HasPrefix(ptr, "/camera") {
		return "camera"
	}
	return "scene"
}

func (a *App) displayTitle() string {
	if a.target != nil {
		return a.target.title()
	}
	if a.doc == nil {
		return ""
	}
	if a.base != nil && strings.TrimSpace(a.base.Title) != "" {
		return a.base.Title
	}
	return a.doc.Title
}

// ---- 观看界面 ----

func (a *App) watchView(c *ui.Context) {
	a.advancePlay(c.Now())
	if a.playing {
		c.AnimationFrame()
	}
	a.shortcuts(c)
	a.feedbackTimers(c)
	ui.Column(c).Fill().Background(cBg).Children(func() {
		a.watchBar(c)
		stage := ui.Box(c).Grow(1).MinHeight(0).Clip().Background(cViewBg)
		stage.Children(func() {
			a.viewportCanvas(c)
			a.watchHUD(c)
		})
		a.watchTransport(c)
	})
}

func quietBtn(c *ui.Context, label string) ui.Element {
	b := ui.ButtonBase(c.Key("q:"+label)).Height(28).Padding(0, 10).Radius(4).Center().FocusRing(false)
	if b.Hovered() {
		b.Background(ui.RGBA(255, 255, 255, 0.07))
	}
	b.Children(func() { ui.Text(c, label).FontSize(13).TextColor(cText).SingleLine() })
	return b
}

func (a *App) watchBar(c *ui.Context) {
	ui.Row(c).Height(44).Padding(0, 10, 0, 6).Gap(4).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cEdge).Children(func() {
		back := ui.ButtonBase(c).Size(32, 32).Radius(4).Center().Label("返回项目页").Tooltip("返回项目页").FocusRing(false)
		if back.Hovered() {
			back.Background(ui.RGBA(255, 255, 255, 0.07))
		}
		if a.target != nil {
			back.Label("返回").Tooltip("返回")
		}
		if back.Clicked() {
			if a.target != nil {
				a.target.host.closeViewer()
			} else {
				a.page = 0
			}
		}
		back.Children(func() { icon(c, icBack, 16, cText) })
		ui.Text(c, a.displayTitle()).FontSize(14).Bold().TextColor(cBright).SingleLine().Ellipsis("…").MinWidth(40).Shrink(1)
		if a.doc != nil && a.doc.Variant != "" && a.doc.Variant != "default" {
			ui.Text(c, a.doc.Variant).FontSize(12).TextColor(cDim).SingleLine()
		}
		ui.Spacer(c)
		if a.target == nil {
			a.watchPills(c)
			if quietBtn(c, "比较").Tooltip("与磁盘版本、变体或其他作品并排看").Clicked() {
				a.openTool(WsCompare)
			}
			if quietBtn(c, "编辑").Tooltip("大纲、属性、动画、特效与交付").Clicked() {
				a.EnterDetail()
			}
		}
		more := ui.ButtonBase(c).Size(32, 32).Radius(4).Center().Label("更多").Tooltip("更多").FocusRing(false)
		if more.Hovered() {
			more.Background(ui.RGBA(255, 255, 255, 0.07))
		}
		more.Children(func() { icon(c, icMore, 16, cText) })
		more.Menu(func(m *ui.Menu) { a.watchMenu(c, m) })
	})
}

// watchPills：只在需要人处理时出现（未保存、冲突）。
func (a *App) watchPills(c *ui.Context) {
	if n := len(a.conflicts); n > 0 {
		ui.Row(c).Height(28).Padding(0, 4, 0, 10).Gap(8).Radius(4).Shrink(0).Background(ui.RGBA(224, 160, 64, 0.14)).Children(func() {
			ui.Text(c, fmt.Sprintf("%d 处你改过的值也被外部改了", n)).FontSize(12).TextColor(cAmberTxt).SingleLine().Ellipsis("…").MinWidth(0).Shrink(1)
			if flatBtn(c.Key("pill-conflict"), "选择保留", false).Height(22).Label("处理冲突").Clicked() {
				a.EnterDetail()
				a.ws = WsLayout
				a.propTab = 0
				if a.model != nil {
					for _, cf := range a.conflicts {
						if k := conflictKey(cf.Ptr); a.model.ByKey[k] != nil {
							a.Select(k)
							break
						}
					}
				}
			}
		})
	}
	if n := len(a.edits); n > 0 {
		ui.Row(c).Height(28).Padding(0, 4, 0, 10).Gap(8).Radius(4).Shrink(0).Background(ui.RGBA(79, 143, 232, 0.14)).Children(func() {
			ui.Text(c, fmt.Sprintf("%d 项修改未保存", n)).FontSize(12).TextColor(ui.Hex("#a9c6f5")).SingleLine()
			if flatBtn(c.Key("pill-save"), "保存", true).Height(22).Label("保存修改").Tooltip("⌘S").Clicked() {
				a.Save()
			}
		})
	}
}

func (a *App) watchMenu(c *ui.Context, m *ui.Menu) {
	if a.target != nil {
		a.bundleMenu(m)
		return
	}
	if m.Item("打开其他作品…").Chosen() {
		a.openDialog(false)
	}
	if m.Item("打开文件夹…").Chosen() {
		a.openDialog(true)
	}
	if a.doc != nil && len(a.doc.Variants) > 1 {
		m.Separator()
		for _, v := range a.doc.Variants {
			if m.Item("变体 · "+v).Checked(v == a.doc.Variant).Chosen() && v != a.doc.Variant {
				a.switchVariant(v, a.doc.Shot)
			}
		}
	}
	if a.doc != nil && len(a.doc.Shots) > 1 {
		m.Separator()
		for _, s := range a.doc.Shots {
			if m.Item("机位 · "+s).Checked(s == a.doc.Shot).Chosen() && s != a.doc.Shot {
				a.switchVariant(a.doc.Variant, s)
			}
		}
	}
	m.Separator()
	a.resourceMenu(m)
	if m.Item("动画").Chosen() {
		a.openTool(WsAnim)
	}
	if m.Item("特效").Chosen() {
		a.openTool(WsFx)
	}
	if m.Item("战斗回放").Chosen() {
		a.openTool(WsCombat)
	}
	if m.Item("交付").Chosen() {
		a.openTool(WsDeliver)
	}
	m.Separator()
	if m.Item("放弃未保存的修改").Disabled(len(a.edits) == 0).Chosen() {
		a.DiscardEdits()
	}
	if m.Item("在访达中显示").Disabled(a.doc == nil).Chosen() {
		c.OpenURL("file://" + a.doc.Dir())
	}
}

func (a *App) watchHUD(c *ui.Context) {
	now := c.Now()
	// 拖过视角后才出现：一键回到作品机位。
	if a.camMode == 0 && a.camTouched && a.hasFrame {
		b := ui.ButtonBase(c).Absolute().Right(12).Top(12).Height(28).Padding(0, 10).Gap(6).Radius(14).Background(ui.RGBA(22, 23, 26, 0.72)).Label("回到作品机位").FocusRing(false)
		if b.Hovered() {
			b.Background(ui.RGBA(40, 42, 48, 0.9))
		}
		if b.Clicked() {
			a.UseSceneCamera()
		}
		b.Children(func() {
			icon(c, icCam, 13, cText)
			ui.Text(c, "作品机位").FontSize(12).TextColor(cText)
		})
	}
	ui.Column(c).Absolute().Left(12).Bottom(12).Right(12).Gap(6).AlignItems(ui.Start).PassThrough().Children(func() {
		a.feedbackLines(c)
		a.changeHint(c, now)
	})
}

// feedbackLines：持续的问题各一句话；暂态（半写、渲染进程重启）不出现。观看与编辑共用。
func (a *App) feedbackLines(c *ui.Context) {
	if a.target != nil {
		a.bundleFeedback(c)
		return
	}
	now := time.Now()
	if a.problemVisible(now) {
		msg, raw := a.problemSentence()
		hudBox(c, cRed, func() {
			ui.Column(c).Gap(4).Shrink(1).MinWidth(0).Children(func() {
				ui.Row(c).Gap(8).Children(func() {
					ui.Text(c, msg).FontSize(12).TextColor(cRedTxt).Wrap().Shrink(1).MinWidth(0)
					if raw != "" && a.problem.Stage != "untrusted" {
						lbl := "原因"
						if a.wt.why {
							lbl = "收起"
						}
						w := ui.ButtonBase(c.Key("why")).Padding(0, 4).Label("问题原因").FocusRing(false)
						if w.Clicked() {
							a.wt.why = !a.wt.why
						}
						w.Children(func() { ui.Text(c, lbl).FontSize(12).TextColor(cMuted).Underline() })
					}
				})
				if a.wt.why && raw != "" {
					ui.Text(c, raw).Font(mono).FontSize(11).TextColor(cMuted).Wrap()
				}
				if a.problem.Stage == "untrusted" {
					if flatBtn(c.Key("trust"), "信任并运行", true).Label("信任此目录并构建").Clicked() {
						a.TrustCurrent()
					}
				}
			})
		})
	}
	if !fileExists(a.env.ViewdBin) {
		hudBox(c, cRed, func() {
			ui.Text(c, "预览组件还没准备好，画面暂时出不来。用 desktop/run.sh 启动会自动准备。").FontSize(12).TextColor(cRedTxt).Wrap().Shrink(1).MinWidth(0)
		})
		return
	}
	if a.failVisible(now) {
		msg := "画面暂时没有更新，正在重新连接渲染"
		if len(a.frameErr) > 0 {
			msg = "这一帧画不出来：" + a.frameErr[0].Message
		}
		hudBox(c, cRed, func() { ui.Text(c, msg).FontSize(12).TextColor(cRedTxt).Wrap().Shrink(1).MinWidth(0) })
	}
	if !a.hasFrame && a.problem == nil && a.doc != nil {
		hudBox(c, ui.Hex("#3a3c42"), func() { ui.Text(c, "正在打开…").FontSize(12).TextColor(cText) })
	}
}

// changeHint：外部写入后短暂出现一行「已更新 · 哪些对象」，与视口里的虚线环一起淡出。
func (a *App) changeHint(c *ui.Context, now time.Time) {
	cs := a.changes
	if cs == nil || cs.Empty() || !a.showChg {
		return
	}
	age := now.Sub(cs.At)
	if age >= hintLife {
		return
	}
	c.After(time.Second / 30)
	k := float32(1)
	if age > emphasisHold {
		k = 1 - float32((age-emphasisHold).Seconds()/(hintLife-emphasisHold).Seconds())
	}
	ui.Row(c).Height(26).Padding(0, 10).Gap(8).Radius(13).Background(ui.RGBA(22, 23, 26, 0.72*k)).Label("外部更新提示").Children(func() {
		ui.Box(c).Size(6, 6).Radius(3).Background(cAmber.Alpha(k))
		ui.Text(c, a.changeLine()).FontSize(12).TextColor(cText.Alpha(k)).SingleLine().Ellipsis("…").Shrink(1).MinWidth(0)
	})
}

func (a *App) changeLine() string {
	groups := changeGroups(a.changes, a.model)
	var names []string
	for i, g := range groups {
		if i >= 2 {
			break
		}
		n := g.Label
		if g.Key == "scene" {
			n = "场景设置"
		} else if g.Count == 1 && g.First != "" {
			n = g.First
		} else if g.Count > 1 && !strings.Contains(n, "×") {
			n = fmt.Sprintf("%s ×%d", n, g.Count)
		}
		names = append(names, n)
	}
	s := "已更新"
	if len(names) > 0 {
		s += " · " + strings.Join(names, "、")
		if len(groups) > 2 {
			s += fmt.Sprintf(" 等 %d 处", len(groups))
		}
	} else if len(a.changes.Params) > 0 {
		s += " · 参数"
	}
	return s
}

// ---- 播放条 ----

func (a *App) watchTransport(c *ui.Context) {
	ui.Row(c).Height(44).Padding(0, 14, 0, 8).Gap(10).Background(cBar).BorderWidth(1, 0, 0, 0).BorderColor(cEdge).Children(func() {
		ic, lbl := icPlay, "播放（空格）"
		if a.playing {
			ic, lbl = icPause, "暂停（空格）"
		}
		pb := ui.ButtonBase(c).Size(32, 32).Radius(16).Center().Label(lbl).Tooltip(lbl).FocusRing(false)
		if pb.Hovered() {
			pb.Background(ui.RGBA(255, 255, 255, 0.08))
		}
		if pb.Clicked() {
			a.TogglePlay()
		}
		pb.Children(func() { icon(c, ic, 14, cBright) })
		bar := ui.Box(c).Grow(1).Height(32).Label("播放进度").Focusable().FocusRing(false)
		a.watchScrubInput(bar)
		bar.Draw(func(p *ui.Painter, r ui.Rect) { a.drawScrubber(p, r) })
		tb := ui.ButtonBase(c).Padding(0, 4).Label("时间").Tooltip("切换秒 / tick").FocusRing(false)
		if tb.Clicked() {
			a.wt.showTicks = !a.wt.showTicks
		}
		tb.Children(func() { monoTxt(c, a.timeText(), cMuted) })
		if a.target != nil {
			note := "按交付包离线渲染，尚未在游戏内实机验证。"
			if a.usesResources {
				note += " 已用本机游戏资源。"
			} else {
				note += " 使用作品与基础资源。"
			}
			if a.target.partial {
				note += " 缺失的模型或贴图以占位图显示。"
			}
			ui.Text(c, "交付预览").FontSize(11).TextColor(cDim).SingleLine().Label("画面来源 交付预览").Tooltip(note)
		} else {
			sourceTag(c)
		}
	})
}

func (a *App) duration() float64 {
	if a.model == nil {
		return 0
	}
	return a.model.Duration
}

func (a *App) timeText() string {
	d := a.duration()
	if a.wt.showTicks {
		return fmt.Sprintf("%d / %d", int(math.Round(a.tick)), int(d))
	}
	return fmt.Sprintf("%.1f / %.1f s", a.tick/20, d/20)
}

const scrubPad = 8

func (a *App) scrubTick(x float32) float64 {
	d := a.duration()
	w := a.wt.w - 2*scrubPad
	if w <= 1 || d <= 0 {
		return 0
	}
	return math.Max(0, math.Min(d, math.Round(float64((x-scrubPad)/w)*d)))
}

func (a *App) watchScrubInput(e ui.Element) {
	e.HandleInput(func(ev ui.InputEvent) bool {
		switch ev.Kind {
		case ui.InputPointerDown:
			if ev.Button != 0 || a.wt.w <= 2*scrubPad {
				return false
			}
			a.wt.scrubbing = true
			a.wt.resumePlay = a.playing
			a.playing = false
			a.SetTick(a.scrubTick(ev.X))
			return true
		case ui.InputPointerMove:
			if !a.wt.scrubbing || ev.Button < 0 {
				return false
			}
			a.SetTick(a.scrubTick(ev.X))
			return true
		case ui.InputPointerUp:
			if a.wt.scrubbing {
				a.wt.scrubbing = false
				if a.wt.resumePlay {
					a.wt.resumePlay = false
					a.TogglePlay()
				}
				a.logf("scrub to %.0f", a.tick)
			}
			return true
		}
		return false
	})
}

func (a *App) drawScrubber(p *ui.Painter, r ui.Rect) {
	a.wt.w = r.W
	d := a.duration()
	x0, x1 := r.X+scrubPad, r.X+r.W-scrubPad
	cy := r.Y + r.H/2
	p.Fill(ui.Rect{X: x0, Y: cy - 1.5, W: x1 - x0, H: 3}, ui.RGBA(255, 255, 255, 0.12), 1.5)
	if d <= 0 {
		return
	}
	xt := func(t float64) float32 { return x0 + float32(t/d)*(x1-x0) }
	// 阶段分隔：只画细缝，不加文字。
	for _, ph := range a.model.Phases {
		if ph.Start > 0 {
			x := xt(ph.Start)
			p.Fill(ui.Rect{X: x - 1, Y: cy - 3, W: 2, H: 6}, cBar, 0)
		}
	}
	px := xt(a.tick)
	p.Fill(ui.Rect{X: x0, Y: cy - 1.5, W: px - x0, H: 3}, cBlue, 1.5)
	// 外部写入改到的时段：与视口强调同步淡出。
	if a.showChg && a.changes != nil && a.model.Root != nil {
		if k := changeEmphasis(a.changes.At, p.Now()); k > 0 {
			p.After(time.Second / 30)
			for _, t := range changedTicks(a.changes, a.model, a.model.Root) {
				x := xt(t)
				p.Fill(ui.Rect{X: x - 1.5, Y: cy - 6, W: 3, H: 12}, cAmber.Alpha(k), 1.5)
			}
		}
	}
	rad := float32(6)
	if a.wt.scrubbing {
		rad = 7
	}
	p.Fill(ui.Rect{X: px - rad, Y: cy - rad, W: 2 * rad, H: 2 * rad}, ui.Hex("#ffffff"), rad)
}

// sourceTag：画面来源。客户端出的是离线近似渲染，不是游戏内实机画面；打包或核验通过也不改变这一点。
func sourceTag(c *ui.Context) {
	ui.Text(c, "离线预览").FontSize(11).TextColor(cDim).SingleLine().Label("画面来源 离线预览").Tooltip("Tickstage 离线渲染，不是游戏内实机画面；实机验收另行进行")
}
