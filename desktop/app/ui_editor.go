package main

import (
	"fmt"
	"math"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/egoist/mygo"
	"github.com/egoist/mygo/ui"
)

type editorUI struct {
	filter     string
	wasFocused map[string]bool
	secOpen    map[string]*bool
	dragStart  [2]float32
	dragMoved  bool
	dragBtn    int
	dragging   bool
	lastPt     [2]float32
	scrubbing  bool
	laneW      float32
	pending    map[string]func() // 输入中尚未提交的草稿（切换工作区时结算）
}

func (a *App) secState(key string, def bool) *bool {
	if a.ed.secOpen == nil {
		a.ed.secOpen = map[string]*bool{}
	}
	if p, ok := a.ed.secOpen[key]; ok {
		return p
	}
	v := def
	a.ed.secOpen[key] = &v
	return &v
}

func (a *App) editorView(c *ui.Context) {
	a.advancePlay(c.Now())
	if a.playing {
		c.AnimationFrame()
	}
	a.shortcuts(c)
	ui.Column(c).Fill().Background(cBg).Children(func() {
		a.header(c)
		a.editorBody(c)
		a.statusBar(c)
	})
}

func (a *App) shortcuts(c *ui.Context) {
	if c.Shortcut(ui.Cmd, ui.KeyS) {
		a.Save()
	}
	if c.Shortcut(ui.Cmd, ui.KeyZ) {
		a.UndoEdit()
	}
	if a.ws == WsCombat {
		if c.Shortcut(0, ui.KeySpace) {
			a.CombatTogglePlay()
		}
		if c.Shortcut(0, ui.KeyLeft) {
			a.CombatSeek(math.Round(a.cb.tick) - 1)
		}
		if c.Shortcut(0, ui.KeyRight) {
			a.CombatSeek(math.Round(a.cb.tick) + 1)
		}
		return
	}
	if c.Shortcut(0, ui.KeySpace) {
		a.TogglePlay()
	}
	if c.Shortcut(0, ui.KeyLeft) {
		a.SetTick(math.Round(a.tick) - 1)
	}
	if c.Shortcut(0, ui.KeyRight) {
		a.SetTick(math.Round(a.tick) + 1)
	}
	if c.Shortcut(ui.Shift, ui.KeyLeft) {
		a.jumpKey(-1)
	}
	if c.Shortcut(ui.Shift, ui.KeyRight) {
		a.jumpKey(1)
	}
	if c.Shortcut(0, ui.KeyF) {
		a.FrameSelection()
	}
}

// ---- 顶栏 ----

func (a *App) header(c *ui.Context) {
	ui.Row(c).MinHeight(28).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cEdge).Padding(0, 6, 0, 10).Gap(4).Children(func() {
		done := ui.ButtonBase(c).Height(22).Padding(0, 6).Gap(4).Radius(3).Center().Label("返回观看").Tooltip("回到只看作品的界面").FocusRing(false)
		if done.Hovered() {
			done.Background(cHover)
		}
		if done.Clicked() {
			a.LeaveDetail()
		}
		done.Children(func() {
			icon(c, icBack, 12, cBright)
			ui.Text(c, "完成").FontSize(12).TextColor(cBright)
		})
		ui.Row(c).Margin(0, 0, 0, 6).Children(func() {
			a.menuFile(c)
			a.menuEdit(c)
			a.menuView(c)
			a.menuPlay(c)
			if a.doc != nil && a.doc.Kind == SrcProject && len(a.doc.Variants) > 0 {
				a.menuVariant(c)
			}
		})
		ui.Row(c).Grow(1).Justify(ui.Center).Children(func() { a.workspaceTabs(c) })
		a.headerStatus(c)
	})
}

func menuLabel(c *ui.Context, label string) ui.Element {
	return ui.ButtonBase(c).Padding(5, 8).Children(func() { ui.Text(c, label).FontSize(12).TextColor(ui.Hex("#c7cad1")) })
}

func (a *App) menuFile(c *ui.Context) {
	menuLabel(c, "文件").Menu(func(m *ui.Menu) {
		if m.Item("打开文件…").Chosen() {
			a.openDialog(false)
		}
		if m.Item("打开项目文件夹…").Chosen() {
			a.openDialog(true)
		}
		m.Separator()
		if m.Item(fmt.Sprintf("保存本地修改（%d 项）", len(a.edits))).Shortcut(ui.Cmd, ui.KeyS).Disabled(len(a.edits) == 0).Chosen() {
			a.Save()
		}
		if m.Item("放弃本地修改").Disabled(len(a.edits) == 0).Chosen() {
			a.DiscardEdits()
		}
		m.Separator()
		if m.Item("在访达中显示").Disabled(a.doc == nil).Chosen() {
			c.OpenURL("file://" + a.doc.Dir())
		}
		if m.Item("返回项目页").Chosen() {
			a.page = 0
		}
	})
}

func (a *App) menuEdit(c *ui.Context) {
	menuLabel(c, "编辑").Menu(func(m *ui.Menu) {
		if m.Item("撤销本地修改").Shortcut(ui.Cmd, ui.KeyZ).Disabled(len(a.editUndo) == 0).Chosen() {
			a.UndoEdit()
		}
		if m.Item("取消选择").Disabled(a.sel == "").Chosen() {
			a.sel = ""
		}
		if m.Item("选中最近一次外部修改的对象").Disabled(a.changes.Empty()).Chosen() {
			a.selectChanged()
		}
	})
}

func (a *App) menuView(c *ui.Context) {
	menuLabel(c, "视图").Menu(func(m *ui.Menu) {
		if m.Item("自由相机").Checked(a.camMode == 0).Chosen() {
			a.UseFreeCamera()
		}
		if m.Item("作品机位").Checked(a.camMode == 1).Chosen() {
			a.UseSceneCamera()
		}
		if m.Item("框选选中对象").Shortcut(0, ui.KeyF).Disabled(a.sel == "").Chosen() {
			a.FrameSelection()
		}
		m.Separator()
		if m.Item("显示选中标记").Checked(a.showMark).Chosen() {
			a.showMark = !a.showMark
		}
		if m.Item("显示外部修改标记").Checked(a.showChg).Chosen() {
			a.showChg = !a.showChg
		}
	})
}

func (a *App) menuPlay(c *ui.Context) {
	menuLabel(c, "播放").Menu(func(m *ui.Menu) {
		label := "播放"
		if a.playing {
			label = "暂停"
		}
		if m.Item(label).Shortcut(0, ui.KeySpace).Chosen() {
			a.TogglePlay()
		}
		if m.Item("上一关键帧").Shortcut(ui.Shift, ui.KeyLeft).Chosen() {
			a.jumpKey(-1)
		}
		if m.Item("下一关键帧").Shortcut(ui.Shift, ui.KeyRight).Chosen() {
			a.jumpKey(1)
		}
		if m.Item("跳到开头").Chosen() {
			a.SetTick(a.rangeLo)
		}
		if m.Item("跳到结尾").Chosen() {
			a.SetTick(a.rangeHi)
		}
	})
}

func (a *App) menuVariant(c *ui.Context) {
	label := "变体 · " + a.doc.Variant
	menuLabel(c, label).Menu(func(m *ui.Menu) {
		for _, v := range a.doc.Variants {
			if m.Item(v).Checked(v == a.doc.Variant).Chosen() && v != a.doc.Variant {
				a.switchVariant(v, a.doc.Shot)
			}
		}
		m.Separator()
		for _, s := range a.doc.Shots {
			if m.Item("机位 · "+s).Checked(s == a.doc.Shot).Chosen() && s != a.doc.Shot {
				a.switchVariant(a.doc.Variant, s)
			}
		}
	})
}

func (a *App) switchVariant(v, shot string) {
	a.settleDrafts()
	if len(a.edits) > 0 {
		a.notify("切换变体前请先保存或放弃本地修改", true)
		return
	}
	a.newGeneration()
	a.switching = true
	a.doc.Variant, a.doc.Shot = v, shot
	a.changes, a.editUndo, a.problem = nil, nil, nil
	a.setWatch(nil, nil)
	a.logf("switch variant %s shot %s", v, shot)
	a.reload(loadSelf)
}

func (a *App) openDialog(dir bool) {
	go func() {
		opts := mygo.OpenDialogOptions{Parent: a.win, Title: "打开作品", Directory: dir}
		if !dir {
			opts.Filters = []mygo.FileFilter{{Name: "场景或脚本", Extensions: []string{"json", "ts"}}}
		}
		paths, err := mygo.Dialog.Open(opts)
		if err != nil || len(paths) == 0 {
			return
		}
		a.post(func() { a.Open(paths[0]) })
	}()
}

// headerStatus：顶栏右侧只放作品名，状态交给视口里的反馈与底部状态栏。
func (a *App) headerStatus(c *ui.Context) {
	ui.Row(c).Width(180).Justify(ui.End).Padding(0, 4).Children(func() {
		if a.doc != nil && a.ws.needsDoc() {
			ui.Text(c, a.displayTitle()).FontSize(12).TextColor(cMuted).SingleLine().Ellipsis("…").MinWidth(0)
		}
	})
}

// ---- 大纲 ----

func (a *App) visibleNodes() []*Node {
	if a.model == nil || a.model.Root == nil {
		return nil
	}
	var out []*Node
	f := strings.ToLower(strings.TrimSpace(a.ed.filter))
	var walk func(n *Node)
	walk = func(n *Node) {
		if f != "" {
			if strings.Contains(strings.ToLower(n.Label), f) || strings.Contains(strings.ToLower(n.Key), f) {
				out = append(out, n)
			}
			for _, ch := range n.Children {
				walk(ch)
			}
			return
		}
		out = append(out, n)
		if a.expanded[n.Key] {
			for _, ch := range n.Children {
				walk(ch)
			}
		}
	}
	walk(a.model.Root)
	return out
}

func (a *App) outline(c *ui.Context) {
	ui.Column(c).Width(a.sideW(260, 200)).Background(cPanel).MinHeight(0).Children(func() {
		ui.Row(c).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			tabLabel(c, "大纲", true)
		})
		ui.Row(c).Gap(4).Padding(6).Children(func() {
			ui.Row(c).Grow(1).Height(20).Background(cField).Border(1, cEdge).Radius(3).Padding(0, 6).Gap(6).Children(func() {
				icon(c, icSearch, 11, cDim)
				ui.TextInputBase(c.Key("outline-filter"), &a.ed.filter).Label("搜索对象").Placeholder("搜索对象").FontSize(12).TextColor(cText).Grow(1)
			})
		})
		ui.Scroll(c).Grow(1).Children(func() {
			ui.Column(c).PaddingY(0).Children(func() {
				for _, n := range a.visibleNodes() {
					a.outlineRow(c, n)
				}
			})
		})
	})
}

func (a *App) outlineRow(c *ui.Context, n *Node) {
	ch, sub, cnt := 0, false, 0
	if a.chgFresh(c) {
		ch, sub, cnt = a.rowChange(n)
	}
	// 行用 Box 而非按钮：点击后不抢键盘焦点，空格、方向键仍控制播放。
	row := ui.Row(c.Key("row:" + n.Key)).Height(22).PaddingStart(float32(6 + n.Depth*14)).PaddingEnd(8).Gap(5).Label(n.Label)
	sel := a.sel == n.Key
	if sel {
		row.Background(cSel)
	} else if row.Hovered() {
		row.Background(ui.Hex("#2a2b30"))
	}
	if ch > 0 && !sub && !sel && a.changes != nil {
		if k := changeEmphasis(a.changes.At, c.Now()); k > 0 {
			c.After(time.Second / 30)
			col := ui.RGBA(224, 160, 64, 0.22*k)
			if ch == 2 {
				col = ui.RGBA(92, 199, 154, 0.22*k)
			}
			row.Background(col)
		}
	}
	if row.Clicked() {
		a.Select(n.Key)
	}
	if row.DoubleClicked() {
		a.Select(n.Key)
		a.FrameSelection()
	}
	row.Children(func() {
		if ch > 0 && !sub {
			col := cAmber
			if ch == 2 {
				col = cGreen
			}
			ui.Box(c).Absolute().Left(0).Top(4).Bottom(4).Width(2).Background(col)
		}
		tog := ui.Box(c.Key("tog:"+n.Key)).Size(12, 22).Center().Label("展开")
		if len(n.Children) > 0 {
			if tog.Clicked() {
				a.expanded[n.Key] = !a.expanded[n.Key]
			}
			tog.Children(func() {
				ic := icRight
				if a.expanded[n.Key] {
					ic = icDown
				}
				icon(c, ic, 9, cDim)
			})
		}
		ic, col := kindIcon(n.Kind)
		if n.Kind == KDisplay {
			if d := a.model.Displays[strings.TrimPrefix(n.Key, "d:")]; d != nil {
				if v, ok := d.Get("color").Vec(); ok {
					col = rgbColor(v)
				}
			}
		}
		if sel {
			col = ui.Hex("#ffffff")
		}
		icon(c, ic, 12, col)
		tc := ui.Hex("#c7cad1")
		if sel {
			tc = ui.Hex("#ffffff")
		}
		ui.Text(c, n.Label).FontSize(12).TextColor(tc).SingleLine().Ellipsis("…").Grow(1).MinWidth(0)
		switch {
		case ch > 0 && sub:
			// 父级已整组标出：子行只留小点，避免整列徽标。
			dc := cAmber
			if ch == 2 {
				dc = cGreen
			}
			ui.Box(c).Size(5, 5).Radius(3).Background(dc.Alpha(0.8))
		case ch == 2:
			badge(c, "NEW", ui.Hex("#2f6a52"), cGreenTxt)
		case ch == 1:
			t := "改"
			if cnt > 1 {
				t = fmt.Sprintf("改 %d", cnt)
			}
			badge(c, t, ui.Hex("#7a5a22"), cAmberTxt)
		}
		if a.hasEditUnder(n) {
			ui.Box(c).Size(6, 6).Radius(3).Background(cBlue).Tooltip("有未保存的修改")
		}
	})
}

// rowChange：大纲行的变更状态。sub=true 表示父级已整组变化、本行只需弱提示；cnt 为节点下有变化的成员数。
func (a *App) rowChange(n *Node) (ch int, sub bool, cnt int) {
	cs := a.changes
	ch = changeFor(cs, n)
	if ch == 0 {
		return
	}
	if n.Kind == KScene {
		if len(cs.Params) == 0 && cs.Objs["scene"] == nil {
			return 0, false, 0
		}
		return 1, false, 0
	}
	for _, id := range n.Members {
		if cs.Objs["d:"+id] != nil {
			cnt++
		}
	}
	// 编号组、命名空间带计数徽标；其下单个对象只留小点。
	if p := n.Parent; n.Kind != KGroup && n.Kind != KNamespace && p != nil && p.Kind != KScene && changeFor(cs, p) > 0 {
		sub = true
	}
	return
}

func badge(c *ui.Context, s string, border, col ui.Color) {
	ui.Box(c).Padding(0, 4).Radius(2).Border(1, border).Children(func() {
		ui.Text(c, s).Font(mono).FontSize(10).TextColor(col)
	})
}

func (a *App) hasEditUnder(n *Node) bool {
	if len(a.edits) == 0 {
		return false
	}
	for _, e := range a.edits {
		if n.Ptr != "" && ptrUnder(e.Ptr, n.Ptr) {
			return true
		}
		for _, id := range n.Members {
			if strings.HasPrefix(e.Ptr, "/displays/@"+id+"/") {
				return true
			}
		}
	}
	return false
}

func (a *App) selectChanged() {
	if a.changes.Empty() || a.model == nil {
		return
	}
	for _, k := range a.changes.Order {
		if a.model.ByKey[k] != nil {
			a.Select(k)
			return
		}
	}
}

// ---- 视口 ----

func (a *App) viewportSection(c *ui.Context) {
	ui.Column(c).Grow(1).MinHeight(0).Background(cPanel).Children(func() {
		a.viewport(c)
	})
}

func (a *App) viewport(c *ui.Context) {
	// 画布是底层可交互元素；HUD 作为兄弟元素叠在上面，其按钮才能先收到指针事件。
	outer := ui.Box(c).Grow(1).MinHeight(120).Clip().Background(cViewBg)
	outer.Children(func() { a.viewportCanvas(c); a.viewportHUD(c) })
}

func (a *App) viewportCanvas(c *ui.Context) {
	vp := ui.Box(c).Absolute().Left(0).Top(0).Right(0).Bottom(0).Focusable().FocusRing(false).Label("3D 视口")
	vp.HandleInput(func(ev ui.InputEvent) bool {
		switch ev.Kind {
		case ui.InputPointerDown:
			a.ed.dragging, a.ed.dragMoved, a.ed.dragBtn = true, false, ev.Button
			a.ed.dragStart, a.ed.lastPt = [2]float32{ev.X, ev.Y}, [2]float32{ev.X, ev.Y}
			return true
		case ui.InputPointerMove:
			if !a.ed.dragging || ev.Button < 0 {
				return false
			}
			dx, dy := ev.X-a.ed.lastPt[0], ev.Y-a.ed.lastPt[1]
			a.ed.lastPt = [2]float32{ev.X, ev.Y}
			if math.Hypot(float64(ev.X-a.ed.dragStart[0]), float64(ev.Y-a.ed.dragStart[1])) > 3 {
				a.ed.dragMoved = true
			}
			if !a.ed.dragMoved {
				return true
			}
			if a.ed.dragBtn != 0 || a.panMode || ev.Mods&ui.Shift != 0 {
				a.PanBy(float64(dx), float64(dy))
			} else {
				a.OrbitBy(float64(dx), float64(dy))
			}
			return true
		case ui.InputPointerUp:
			if a.ed.dragging && !a.ed.dragMoved && a.ed.dragBtn == 0 && (a.detail || a.pane != nil) {
				a.Pick(float64(ev.X), float64(ev.Y))
			}
			a.ed.dragging = false
			return true
		case ui.InputScroll:
			k := 0.0015
			if !ev.Precise {
				k = 0.01
			}
			a.ZoomBy(math.Exp(float64(ev.DY) * k))
			return true
		case ui.InputZoom:
			if ev.Scale > 0 {
				a.ZoomBy(1 / float64(ev.Scale))
			}
			return true
		}
		return false
	})
	vp.Draw(func(p *ui.Painter, r ui.Rect) {
		if r.W != a.vpW || r.H != a.vpH || p.Scale() != a.vpScale {
			a.vpW, a.vpH, a.vpScale = r.W, r.H, p.Scale()
			a.requestFrame()
		}
		if a.hasFrame && a.bitmap != nil {
			if a.pane != nil {
				p.Image(a.bitmap, r, ui.Contain)
			} else {
				p.Image(a.bitmap, r, ui.FillBox)
			}
		}
	})
	vp.DrawOver(func(p *ui.Painter, r ui.Rect) { a.drawOverlays(p, r) })
}

func (a *App) projectToView(world V3, r ui.Rect) (float32, float32, bool) {
	fw, fh := float64(a.frame.Img.Rect.Dx()), float64(a.frame.Img.Rect.Dy())
	x, y, ok := Project(a.frame.Cam, world, fw, fh)
	if !ok {
		return 0, 0, false
	}
	return r.X + float32(x/fw)*r.W, r.Y + float32(y/fh)*r.H, true
}

func (a *App) drawOverlays(p *ui.Painter, r ui.Rect) {
	if !a.hasFrame || a.model == nil || a.frame.Img == nil {
		return
	}
	byID := map[string]DisplayState{}
	for _, d := range a.frame.Disp {
		byID[d.ID] = d
	}
	visible := func(d DisplayState) bool { return !(d.S[0] == 0 && d.S[1] == 0 && d.S[2] == 0) }
	// 外部修改：只在载入后短暂强调（每个改动对象一个细虚线环，随时间淡出），不在主体上叠文字；
	// 字段、关键帧明细在视口左下聚合卡、属性栏与「文件与修改」中查。
	if a.showChg && a.changes != nil {
		if k := changeEmphasis(a.changes.At, p.Now()); k > 0 {
			p.After(time.Second / 30)
			shown := 0
			for _, key := range a.changes.Order {
				ch := a.changes.Objs[key]
				if ch.Removed || !strings.HasPrefix(key, "d:") || shown >= 64 {
					continue
				}
				d, ok := byID[strings.TrimPrefix(key, "d:")]
				if !ok || !visible(d) {
					continue
				}
				x, y, ok := a.projectToView(V3(d.T), r)
				if !ok {
					continue
				}
				col := cAmber
				if ch.Added {
					col = cGreen
				}
				rad := float32(7 + 5*(1-k))
				p.StrokeDashed(ui.Rect{X: x - rad, Y: y - rad, W: 2 * rad, H: 2 * rad}, col.Alpha(k), rad, 1.2)
				shown++
			}
		}
	}
	if !a.detail && a.pane == nil {
		return
	}
	// 选中标记。
	if a.showMark && a.sel != "" {
		if n := a.model.ByKey[a.sel]; n != nil {
			for _, id := range n.Members {
				d, ok := byID[id]
				if !ok || !visible(d) {
					continue
				}
				if x, y, ok := a.projectToView(V3(d.T), r); ok {
					p.Stroke(ui.Rect{X: x - 6, Y: y - 6, W: 12, H: 12}, ui.Hex("#ffffff"), 6, 1.5)
					p.Fill(ui.Rect{X: x - 2, Y: y - 2, W: 4, H: 4}, ui.Hex("#ffffff"), 2)
				}
			}
			if n.Kind == KDisplay && len(n.Members) == 1 {
				if d, ok := byID[n.Members[0]]; ok && visible(d) {
					a.drawAxes(p, r, V3(d.T))
				}
			}
		}
	}
	if !a.detail {
		return
	}
	a.drawEmitterMarks(p, r)
	// 导航 gizmo。
	a.drawGizmo(p, ui.Rect{X: r.X + r.W - 84, Y: r.Y + 8, W: 76, H: 76})
}

func fieldList(f map[string]string) string {
	var ks []string
	for k := range f {
		ks = append(ks, k)
	}
	sort.Strings(ks)
	if len(ks) > 3 {
		ks = append(ks[:3], "…")
	}
	return strings.Join(ks, "/")
}

func (a *App) drawAxes(p *ui.Painter, r ui.Rect, o V3) {
	x0, y0, ok := a.projectToView(o, r)
	if !ok {
		return
	}
	for i, col := range []ui.Color{cAxisX, cAxisY, cAxisZ} {
		var dir V3
		dir[i] = 0.8
		if x1, y1, ok := a.projectToView(o.Add(dir), r); ok {
			p.Line(x0, y0, x1, y1, 2, col)
		}
	}
	p.Fill(ui.Rect{X: x0 - 3, Y: y0 - 3, W: 6, H: 6}, ui.Hex("#ffffff"), 3)
}

func (a *App) drawGizmo(p *ui.Painter, g ui.Rect) {
	cx, cy := g.X+g.W/2, g.Y+g.H/2
	p.Fill(g, ui.RGBA(0, 0, 0, 0.25), g.W/2)
	dirs := AxisDirs(a.frame.Cam)
	cols := []ui.Color{cAxisX, cAxisY, cAxisZ}
	names := []string{"X", "Y", "Z"}
	for i, d := range dirs {
		ex, ey := cx-float32(d[0])*24, cy-float32(d[1])*24
		p.Fill(ui.Rect{X: ex - 5, Y: ey - 5, W: 10, H: 10}, cols[i].Alpha(0.4), 5)
	}
	for i, d := range dirs {
		ex, ey := cx+float32(d[0])*24, cy+float32(d[1])*24
		p.Line(cx, cy, ex, ey, 2, cols[i])
		p.Fill(ui.Rect{X: ex - 7, Y: ey - 7, W: 14, H: 14}, cols[i], 7)
		w, h := p.MeasureText(0, ui.Span{Text: names[i], Size: 9, Weight: 700})
		p.RichText(ex-w/2, ey-h/2, 0, ui.Span{Text: names[i], Size: 9, Weight: 700, Color: ui.Hex("#111111")})
	}
}

func (a *App) viewportHUD(c *ui.Context) {
	// 右上 gizmo 的点击区 + 视图按钮。
	ui.Column(c).Absolute().Right(8).Top(8).Gap(6).AlignItems(ui.Center).Children(func() {
		gz := ui.Box(c).Size(76, 76).Label("视图方向").Tooltip("点轴端：沿该轴查看")
		if gz.Clicked() && a.hasFrame {
			if x, y, ok := gz.PointerPosition(); ok {
				dirs := AxisDirs(a.frame.Cam)
				best, bd, neg := 0, 1e9, false
				for i, d := range dirs {
					for _, s := range []float64{1, -1} {
						ex, ey := 38+d[0]*24*s, 38+d[1]*24*s
						dd := math.Hypot(float64(x)-ex, float64(y)-ey)
						if dd < bd {
							best, bd, neg = i, dd, s < 0
						}
					}
				}
				if bd < 14 {
					a.SnapView(best, neg)
				}
			}
		}
		ui.Column(c).Gap(2).Padding(2).Radius(4).Background(ui.RGBA(29, 30, 33, 0.8)).Children(func() {
			if iconBtn(c, icZoom, "框选选中对象（F）", false).Clicked() {
				a.FrameSelection()
			}
			if iconBtn(c, icHand, "拖动平移", a.panMode).Clicked() {
				a.panMode = !a.panMode
			}
			if iconBtn(c, icCam, "切换到作品机位", a.camMode == 1).Clicked() {
				a.UseSceneCamera()
			}
			if iconBtn(c, icEye, "自由相机", a.camMode == 0).Clicked() {
				a.UseFreeCamera()
			}
		})
	})
	// 左下反馈：持续的问题、冲突、短暂的外部更新提示。
	now := c.Now()
	a.feedbackTimers(c)
	ui.Column(c).Absolute().Left(10).Bottom(10).Gap(6).MaxWidth(620).AlignItems(ui.Start).Children(func() {
		a.feedbackLines(c)
		if len(a.conflicts) > 0 {
			hudBox(c, cAmber, func() {
				ui.Text(c, fmt.Sprintf("%d 个字段同时被外部和你修改，已保留两份，请在属性面板选择", len(a.conflicts))).FontSize(12).TextColor(cAmberTxt)
			})
		}
		a.changeHint(c, now)
	})
}

func hudBox(c *ui.Context, border ui.Color, fn func()) {
	ui.Row(c).Padding(5, 10).Radius(3).Background(ui.RGBA(22, 23, 25, 0.9)).Border(1, border).Children(fn)
}

func (a *App) TrustCurrent() {
	if a.doc == nil {
		return
	}
	a.env.Trust(a.doc.Dir())
	a.logf("trust %s", a.doc.Dir())
	a.reload(loadInitial)
}

// ---- 摄影表 ----

type track struct {
	node    *Node
	label   string
	depth   int
	parent  bool
	summary bool
}

func (a *App) tracks() []track {
	if a.model == nil || a.model.Root == nil {
		return nil
	}
	out := []track{{node: a.model.Root, label: "摘要", summary: true, parent: true}}
	for _, n := range a.visibleNodes() {
		if n.Kind == KScene || n.Kind == KEnv {
			continue
		}
		out = append(out, track{node: n, label: n.Label, depth: n.Depth - 1, parent: len(n.Children) > 0})
	}
	return out
}

func (a *App) tickToX(t float64, r ui.Rect) float32 {
	d := 1.0
	if a.model != nil && a.model.Duration > 0 {
		d = a.model.Duration
	}
	return r.X + 6 + float32(t/d)*(r.W-12)
}

func (a *App) xToTick(x float32, r ui.Rect) float64 {
	d := 1.0
	if a.model != nil && a.model.Duration > 0 {
		d = a.model.Duration
	}
	return math.Max(0, math.Min(d, float64((x-r.X-6)/(r.W-12))*d))
}

func (a *App) dopesheet(c *ui.Context) {
	ui.Column(c).Height(236).Background(cPanel).Children(func() {
		ui.Row(c).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			tabLabel(c, "摄影表", true)
			ui.Spacer(c)
			ui.Row(c).Gap(2).Padding(0, 8).Children(func() {
				if iconBtn(c, icFirst, "跳到开头", false).Clicked() {
					a.SetTick(a.rangeLo)
				}
				if iconBtn(c, icPrevKey, "上一关键帧（⇧←）", false).Clicked() {
					a.jumpKey(-1)
				}
				pl, lbl := icPlay, "播放（空格）"
				if a.playing {
					pl, lbl = icPause, "暂停（空格）"
				}
				if iconBtn(c, pl, lbl, true).Clicked() {
					a.TogglePlay()
				}
				if iconBtn(c, icNextKey, "下一关键帧（⇧→）", false).Clicked() {
					a.jumpKey(1)
				}
				if iconBtn(c, icLast, "跳到结尾", false).Clicked() {
					a.SetTick(a.rangeHi)
				}
			})
			ui.Row(c).Gap(6).Padding(0, 8).Children(func() {
				muted(c, "Tick")
				a.numField(c, "ds-tick", "当前 Tick", math.Round(a.tick*10)/10, "", ui.Color{}, 56, func(v float64) { a.SetTick(v) })
				if a.narrow() {
					return // 窄窗口只留当前 tick；播放范围在宽窗口里调
				}
				muted(c, "起")
				a.numField(c, "ds-lo", "播放起点", a.rangeLo, "", ui.Color{}, 44, func(v float64) {
					a.rangeLo = math.Max(0, math.Min(v, a.rangeHi-1))
				})
				muted(c, "止")
				a.numField(c, "ds-hi", "播放终点", a.rangeHi, "", ui.Color{}, 44, func(v float64) {
					d := 0.0
					if a.model != nil {
						d = a.model.Duration
					}
					a.rangeHi = math.Min(d, math.Max(v, a.rangeLo+1))
				})
			})
		})
		a.dopesheetBody(c)
	})
}

// dopesheetBody：标尺与轨道（布局、动画工作区共用）。
func (a *App) dopesheetBody(c *ui.Context) {
	tracks := a.tracks()
	ui.Column(c).Grow(1).MinHeight(0).Children(func() {
		ui.Row(c).Height(32).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			ui.Row(c).Width(220).Padding(0, 8).Gap(6).BorderEndWidth(1).BorderColor(cLine).Children(func() {
				icon(c, icFilter, 10, cMuted)
				muted(c, "大纲中展开的层级")
			})
			ruler := ui.Box(c).Grow(1).FillHeight().Background(ui.Hex("#202125"))
			a.scrubInput(ruler)
			ruler.Draw(func(p *ui.Painter, r ui.Rect) { a.drawRuler(p, r) })
		})
		ui.Scroll(c).Grow(1).Children(func() {
			ui.Row(c).AlignItems(ui.Stretch).Children(func() {
				ui.Column(c).Width(220).BorderEndWidth(1).BorderColor(cLine).Children(func() {
					for _, t := range tracks {
						a.trackLabel(c, t)
					}
				})
				lanes := ui.Box(c).Grow(1).Height(float32(len(tracks) * 20))
				a.scrubInput(lanes)
				lanes.Draw(func(p *ui.Painter, r ui.Rect) { a.drawLanes(p, r, tracks) })
			})
		})
	})
}

func (a *App) scrubInput(e ui.Element) {
	e.HandleInput(func(ev ui.InputEvent) bool {
		// 事件坐标相对元素；宽度取自上一次绘制（标尺与轨道等宽）。
		local := ui.Rect{W: a.ed.laneW}
		if local.W <= 12 {
			return false
		}
		switch ev.Kind {
		case ui.InputPointerDown:
			if ev.Button != 0 {
				return false
			}
			a.ed.scrubbing = true
			if a.playing {
				a.TogglePlay()
			}
			a.SetTick(a.snapTick(a.xToTick(ev.X, local), local))
			return true
		case ui.InputPointerMove:
			if !a.ed.scrubbing || ev.Button < 0 {
				return false
			}
			a.SetTick(math.Round(a.xToTick(ev.X, local)))
			return true
		case ui.InputPointerUp:
			if a.ed.scrubbing {
				a.ed.scrubbing = false
				a.logf("scrub to %.0f", a.tick)
			}
			return true
		}
		return false
	})
}

func (a *App) snapTick(t float64, r ui.Rect) float64 {
	if a.model == nil {
		return math.Round(t)
	}
	px := float64(a.model.Duration) / math.Max(1, float64(r.W-12))
	best, bd := math.Round(t), 5*px
	for _, k := range a.model.AllTicks {
		if d := math.Abs(k - t); d < bd {
			best, bd = k, d
		}
	}
	return best
}

func (a *App) trackLabel(c *ui.Context, t track) {
	row := ui.Row(c.Key("tl:"+t.node.Key)).Height(20).PaddingStart(float32(8+t.depth*14)).PaddingEnd(8).Gap(5).BorderWidth(0, 0, 1, 0).BorderColor(cRowLine)
	sel := a.sel == t.node.Key
	if t.parent {
		row.Background(ui.Hex("#26272b"))
	}
	if sel {
		row.Background(cSelSoft)
	}
	if row.Clicked() && !t.summary {
		a.Select(t.node.Key)
	}
	row.Children(func() {
		col := ui.Hex("#c7cad1")
		if t.parent {
			col = cBright
		}
		ui.Text(c, t.label).FontSize(12).TextColor(col).SingleLine().Ellipsis("…").Grow(1).MinWidth(0)
		if a.chgFresh(c) && changeFor(a.changes, t.node) > 0 {
			ui.Box(c).Size(6, 6).Radius(3).Background(cAmber)
		}
	})
}

func (a *App) drawRuler(p *ui.Painter, r ui.Rect) {
	a.ed.laneW = r.W
	if a.model == nil {
		return
	}
	d := a.model.Duration
	for _, ph := range a.model.Phases {
		x0, x1 := a.tickToX(ph.Start, r), a.tickToX(ph.End, r)
		p.Fill(ui.Rect{X: x0, Y: r.Y + 17, W: x1 - x0 - 1, H: 13}, ui.RGBA(143, 168, 240, 0.16), 2)
	}
	step := 10.0
	for step*float64(r.W-12)/math.Max(d, 1) < 40 {
		step *= 2
	}
	for t := 0.0; t <= d+1e-6; t += step / 2 {
		x := a.tickToX(t, r)
		h := float32(3)
		if math.Mod(t, step) == 0 {
			h = 6
			p.Text(x+3, r.Y+1, fmtNum(t), 10, cMuted)
		}
		p.Line(x, r.Y+16-h, x, r.Y+16, 1, ui.Hex("#4a4c52"))
	}
	for _, ph := range a.model.Phases {
		x0, x1 := a.tickToX(ph.Start, r), a.tickToX(ph.End, r)
		if w, _ := p.MeasureText(0, ui.Span{Text: ph.Name, Size: 10}); ph.Name != "" && w+8 <= x1-x0 {
			p.Text(x0+4, r.Y+18, ph.Name, 10, ui.Hex("#8fa8f0"))
		}
	}
	a.drawPlayRange(p, r)
	x := a.tickToX(a.tick, r)
	p.Line(x, r.Y, x, r.Y+r.H, 1, cBlue)
	lbl := fmtNum(math.Round(a.tick))
	p.Fill(ui.Rect{X: x - 16, Y: r.Y + 2, W: 32, H: 16}, cBlue, 3)
	w, _ := p.MeasureText(0, ui.Span{Text: lbl, Size: 10, Font: mono})
	p.RichText(x-w/2, r.Y+3, 0, ui.Span{Text: lbl, Size: 10, Font: mono, Color: ui.Hex("#ffffff")})
}

func (a *App) drawPlayRange(p *ui.Painter, r ui.Rect) {
	if a.model == nil {
		return
	}
	shade := ui.RGBA(0, 0, 0, 0.28)
	if a.rangeLo > 0 {
		x := a.tickToX(a.rangeLo, r)
		p.Fill(ui.Rect{X: r.X, Y: r.Y, W: x - r.X, H: r.H}, shade, 0)
	}
	if a.rangeHi < a.model.Duration {
		x := a.tickToX(a.rangeHi, r)
		p.Fill(ui.Rect{X: x, Y: r.Y, W: r.X + r.W - x, H: r.H}, shade, 0)
	}
}

func (a *App) drawLanes(p *ui.Painter, r ui.Rect, tracks []track) {
	if a.model == nil {
		return
	}
	// 网格线。
	d := a.model.Duration
	step := 20.0
	for step*float64(r.W-12)/math.Max(d, 1) < 40 {
		step *= 2
	}
	for t := 0.0; t <= d; t += step {
		x := a.tickToX(t, r)
		p.Line(x, r.Y, x, r.Y+r.H, 1, ui.RGBA(255, 255, 255, 0.045))
	}
	for i, t := range tracks {
		y := r.Y + float32(i*20)
		row := ui.Rect{X: r.X, Y: y, W: r.W, H: 20}
		if t.parent {
			p.Fill(row, ui.RGBA(255, 255, 255, 0.025), 0)
		}
		if a.sel == t.node.Key {
			p.Fill(row, ui.RGBA(79, 143, 232, 0.08), 0)
		}
		p.Line(r.X, y+19.5, r.X+r.W, y+19.5, 1, cRowLine)
		if t.node.HasSpan {
			x0, x1 := a.tickToX(t.node.Span[0], r), a.tickToX(t.node.Span[1], r)
			p.Fill(ui.Rect{X: x0, Y: y + 7, W: x1 - x0, H: 6}, ui.RGBA(199, 154, 240, 0.25), 1)
		}
		var changed map[float64]bool
		if a.showChg && a.changes != nil && changeEmphasis(a.changes.At, p.Now()) > 0 {
			if ct := changedTicks(a.changes, a.model, t.node); len(ct) > 0 {
				changed = map[float64]bool{}
				for _, tt := range ct {
					changed[tt] = true
				}
				// 常驻提示：行底一条细刻度，相邻的变化 tick 合并成区段，不再逐个画高亮菱形。
				x0 := a.tickToX(ct[0], r)
				x1 := x0
				flush := func() { p.Fill(ui.Rect{X: x0 - 1.5, Y: y + 16, W: x1 - x0 + 3, H: 2}, cAmber.Alpha(0.85), 1) }
				for _, tt := range ct[1:] {
					x := a.tickToX(tt, r)
					if x-x1 > 4 {
						flush()
						x0 = x
					}
					x1 = x
				}
				flush()
			}
		}
		emph := float32(0)
		if changed != nil {
			emph = changeEmphasis(a.changes.At, p.Now())
			if emph > 0 {
				p.After(time.Second / 30)
			}
		}
		s := float32(7)
		if t.parent {
			s = 9
		}
		lastX := float32(-100)
		for _, k := range t.node.Ticks {
			x := a.tickToX(k, r)
			if x-lastX < s+3 {
				continue
			}
			lastX = x
			col := ui.Hex("#9a9ea7")
			if t.summary || t.parent {
				col = ui.Hex("#b9bcc3")
			}
			if changed[k] && emph > 0 {
				col = col.Mix(cAmber, emph)
			}
			diamond(p, x, y+9, s, col)
		}
	}
	a.drawPlayRange(p, r)
	x := a.tickToX(a.tick, r)
	p.Line(x, r.Y, x, r.Y+r.H, 1, cBlue)
}

func diamond(p *ui.Painter, x, y, s float32, col ui.Color) {
	var path ui.Path
	h := s / 2 * 1.3
	path.MoveTo(x, y-h).LineTo(x+h, y).LineTo(x, y+h).LineTo(x-h, y).Close()
	p.FillPath(&path, col)
	p.StrokePath(&path, 1, cLine)
}

// ---- 数字输入 ----

func (a *App) numField(c *ui.Context, key, name string, val float64, axis string, axisCol ui.Color, width float32, commit func(float64)) {
	if a.ed.wasFocused == nil {
		a.ed.wasFocused = map[string]bool{}
	}
	d, ok := a.drafts[key]
	if !ok || !a.ed.wasFocused[key] {
		d = fmtNum(val)
	}
	box := ui.Row(c).Height(20).Background(cField).Border(1, cEdge).Radius(3).Padding(0, 6).Gap(4)
	if width > 0 {
		box.Width(width)
	} else {
		box.Grow(1).MinWidth(0)
	}
	var in ui.Element
	box.Children(func() {
		if axis != "" {
			ui.Text(c, axis).FontSize(11).TextColor(axisCol)
		}
		in = ui.TextInputBase(c.Key(key), &d).Label(name).Font(mono).FontSize(11).TextColor(cBright).TextAlign(ui.End).Grow(1).MinWidth(0)
	})
	focused := in.Focused()
	if focused {
		box.BorderColor(cBlue)
	}
	parse := func(d string) (float64, bool) {
		v, err := strconv.ParseFloat(strings.TrimSpace(d), 64)
		return v, err == nil && !math.IsNaN(v) && !math.IsInf(v, 0)
	}
	if in.Submitted() || (a.ed.wasFocused[key] && !focused && d != fmtNum(val)) {
		if v, ok := parse(d); ok {
			commit(v)
		} else {
			a.notify("不是有效数字："+d, true)
		}
		if !focused {
			d = fmtNum(val)
		}
	}
	a.drafts[key] = d
	a.ed.wasFocused[key] = focused
	a.trackPending(key, focused && d != fmtNum(val), func() {
		if v, ok := parse(d); ok {
			commit(v)
		}
	})
}

func (a *App) trackPending(key string, dirty bool, fn func()) {
	if a.ed.pending == nil {
		a.ed.pending = map[string]func(){}
	}
	if dirty {
		a.ed.pending[key] = fn
	} else {
		delete(a.ed.pending, key)
	}
}

func (a *App) colorField(c *ui.Context, key, name string, rgb []float64, commit func([]float64)) {
	if a.ed.wasFocused == nil {
		a.ed.wasFocused = map[string]bool{}
	}
	cur := toHex(rgb)
	d, ok := a.drafts[key]
	if !ok || !a.ed.wasFocused[key] {
		d = cur
	}
	var in ui.Element
	box := ui.Row(c).Height(20).Grow(1).MinWidth(0).Background(cField).Border(1, cEdge).Radius(3).Padding(0, 6).Gap(6)
	box.Children(func() {
		ui.Box(c).Size(10, 10).Radius(2).Background(rgbColor(rgb))
		in = ui.TextInputBase(c.Key(key), &d).Label(name).Font(mono).FontSize(11).TextColor(cBright).Grow(1).MinWidth(0)
	})
	focused := in.Focused()
	if focused {
		box.BorderColor(cBlue)
	}
	if in.Submitted() || (a.ed.wasFocused[key] && !focused && d != cur) {
		if v, ok := parseHexColor(d); ok {
			commit(v)
		} else {
			a.notify("颜色请写成 #rrggbb："+d, true)
		}
		if !focused {
			d = cur
		}
	}
	a.drafts[key] = d
	a.ed.wasFocused[key] = focused
	a.trackPending(key, focused && d != cur, func() {
		if v, ok := parseHexColor(d); ok {
			commit(v)
		}
	})
}

// ---- 状态栏 ----

func (a *App) statusBar(c *ui.Context) {
	if a.ws == WsCombat || a.ws == WsCompare {
		a.sideStatusBar(c)
		return
	}
	ui.Row(c).MinHeight(22).Padding(0, 10).Gap(14).Background(cBar).BorderWidth(1, 0, 0, 0).BorderColor(cEdge).Children(func() {
		col := cMuted
		sel := "未选中"
		if a.model != nil {
			if n := a.model.ByKey[a.sel]; n != nil {
				cnt := len(n.Members)
				if cnt == 0 {
					cnt = 1
				}
				sel = fmt.Sprintf("已选 %d · %s", cnt, n.Label)
			} else if a.sel != "" {
				sel = "选中的对象已不在场景中"
			}
		}
		ui.Text(c, sel).FontSize(11).TextColor(col).SingleLine().Ellipsis("…").Shrink(1).MinWidth(0)
		ui.Spacer(c)
		switch {
		case a.problemVisible(time.Now()):
			monoTxt(c, "▲ 文件有误 · 画面保持上一版", cRedTxt)
		case len(a.conflicts) > 0:
			monoTxt(c, fmt.Sprintf("● %d 处冲突待处理", len(a.conflicts)), cAmberTxt)
		case len(a.edits) > 0:
			monoTxt(c, fmt.Sprintf("● %d 项修改未保存（⌘S）", len(a.edits)), ui.Hex("#a9c6f5"))
		case a.base != nil:
			monoTxt(c, "● 已与磁盘同步", cGreenTxt)
		}
		sourceTag(c)
	})
}

func toggle(c *ui.Context, v *bool, label string) {
	b := ui.ButtonBase(c).Height(22).Padding(0, 4).Gap(5).FocusRing(false).Label(label)
	if b.Clicked() {
		*v = !*v
	}
	b.Children(func() {
		box := ui.Box(c).Size(12, 12).Radius(2).Center().Border(1, ui.Hex("#5d6068"))
		if *v {
			box.Background(cBlue).BorderColor(cBlue)
		}
		box.Children(func() {
			if *v {
				ui.Text(c, "✓").FontSize(9).TextColor(ui.Hex("#ffffff"))
			}
		})
		ui.Text(c, label).FontSize(12).TextColor(cText)
	})
}

// sideStatusBar：战斗与评审不围绕当前作品，状态栏只留画面来源与必要提醒。
func (a *App) sideStatusBar(c *ui.Context) {
	ui.Row(c).MinHeight(22).Padding(0, 10).Gap(14).Background(cBar).BorderWidth(1, 0, 0, 0).BorderColor(cEdge).Children(func() {
		if a.ws == WsCombat {
			if d := a.env.Director(); !d.Found {
				ui.Text(c, "缺少导演渲染组件，只能看时间线").FontSize(11).TextColor(cAmberTxt).Tooltip(d.Hint)
			}
			ui.Spacer(c)
			ui.Text(c, "导演离线画面").FontSize(11).TextColor(cDim).Label("画面来源 导演离线画面").Tooltip("studio-director 离线出图，不是游戏内实机画面")
			return
		}
		ui.Text(c, "只读，不会写回文件").FontSize(11).TextColor(cDim)
		ui.Spacer(c)
		sourceTag(c)
	})
}

// narrow：窗口窄于 1200 时编辑侧栏收窄、摄影表只留必要控件。
func (a *App) narrow() bool { return a.winW > 0 && a.winW < 1200 }

func (a *App) sideW(wide, narrow float32) float32 {
	if a.narrow() {
		return narrow
	}
	return wide
}
