package main

import (
	"fmt"
	"math"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/egoist/mygo/ui"
)

var propTabs = []struct {
	icon  *ui.SVG
	label string
}{
	{icCube, "对象"},
	{icScene, "场景"},
	{icDiag, "诊断"},
	{icFile, "文件与修改"},
}

func (a *App) properties(c *ui.Context) {
	ui.Row(c).Width(a.sideW(320, 260)).Background(cPanel).AlignItems(ui.Stretch).MinHeight(0).Children(func() {
		ui.Column(c).Width(30).Gap(2).PaddingY(6).AlignItems(ui.Center).Background(cBar).BorderEndWidth(1).BorderColor(cLine).Children(func() {
			for i, t := range propTabs {
				b := iconBtn(c.Key("ptab"+strconv.Itoa(i)), t.icon, t.label, a.propTab == i)
				if b.Clicked() {
					a.propTab = i
				}
				if i == 2 && (a.problem != nil || len(a.frameErr) > 0) {
					ui.Box(c).Size(6, 6).Radius(3).Background(cRed).Margin(-6, 0, 0, 14)
				}
				if i == 3 && len(a.edits) > 0 {
					ui.Box(c).Size(6, 6).Radius(3).Background(cBlue).Margin(-6, 0, 0, 14)
				}
			}
		})
		ui.Column(c).Grow(1).MinWidth(0).Children(func() {
			ui.Row(c).Height(26).Padding(0, 10).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
				ui.Text(c, propTabs[a.propTab].label).FontSize(12).Bold().TextColor(cBright)
			})
			ui.Scroll(c).Grow(1).Children(func() {
				ui.Column(c).PaddingY(0).Children(func() {
					switch a.propTab {
					case 0:
						a.objectProps(c)
					case 1:
						a.sceneProps(c)
					case 2:
						a.diagProps(c)
					case 3:
						a.fileProps(c)
					}
				})
			})
		})
	})
}

func propRow(c *ui.Context, label string, fn func()) {
	ui.Row(c).MinHeight(26).Padding(2, 10).Gap(6).Children(func() {
		ui.Text(c, label).FontSize(12).TextColor(cMuted).Width(64).SingleLine().Ellipsis("…")
		ui.Row(c).Grow(1).MinWidth(0).Gap(4).Children(fn)
	})
}

func (a *App) emptyHint(c *ui.Context, s string) {
	ui.Column(c).Padding(16, 12).Children(func() {
		ui.Text(c, s).FontSize(12).TextColor(cDim).Wrap()
	})
}

// ---- 对象 ----

func (a *App) objectProps(c *ui.Context) {
	if a.model == nil {
		a.emptyHint(c, "尚未载入场景")
		return
	}
	n := a.model.ByKey[a.sel]
	if n == nil {
		a.emptyHint(c, "在大纲或视口中点选对象，这里会显示它的变换、关键帧与外观；数值可直接修改，⌘S 写回源文件。")
		if !a.changes.Empty() {
			ui.Row(c).Padding(0, 12).Children(func() {
				if flatBtn(c, "选中最近一次外部修改的对象", false).Clicked() {
					a.selectChanged()
				}
			})
		}
		return
	}
	ic, col := kindIcon(n.Kind)
	ch := a.changeOf(n.Key)
	ui.Row(c).Padding(8, 10).Gap(8).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
		icon(c, ic, 14, col)
		ui.Column(c).Grow(1).MinWidth(0).Children(func() {
			ui.Text(c, n.Label).FontSize(13).Bold().TextColor(cBright).SingleLine().Ellipsis("…")
			sub := n.Key
			if n.Ptr != "" {
				sub = n.Ptr
			}
			monoTxt(c, sub, cDim).Ellipsis("…")
		})
		if ch != nil && a.chgFresh(c) {
			if ch.Added {
				badge(c, "NEW", ui.Hex("#2f6a52"), cGreenTxt)
			} else {
				badge(c, "刚更新", ui.Hex("#7a5a22"), cAmberTxt)
			}
		}
	})
	if a.chgFresh(c) {
		a.changedSummary(c, n, ch)
	}
	a.conflictBox(c, n)
	switch n.Kind {
	case KDisplay:
		a.displayProps(c, n)
	case KGroup, KNamespace, KFolder:
		a.groupProps(c, n)
	case KCamera:
		a.cameraProps(c, n)
	case KScene:
		a.sceneProps(c)
	default:
		a.genericProps(c, n)
	}
}

func (a *App) changeOf(key string) *ObjChange {
	if a.changes == nil {
		return nil
	}
	return a.changes.Objs[key]
}

func (a *App) conflictBox(c *ui.Context, n *Node) {
	for _, cf := range a.conflicts {
		if n.Ptr == "" || !ptrUnder(cf.Ptr, n.Ptr) {
			continue
		}
		cf := cf
		ui.Column(c).Margin(6, 8).Padding(8).Gap(4).Radius(3).Border(1, cAmber).Background(ui.RGBA(224, 160, 64, 0.08)).Children(func() {
			ui.Text(c, "冲突："+strings.TrimPrefix(cf.Ptr, n.Ptr)).FontSize(12).Bold().TextColor(cAmberTxt)
			ui.Text(c, "外部："+cf.External).Font(mono).FontSize(11).TextColor(cText).Wrap()
			ui.Text(c, "本地："+cf.Local).Font(mono).FontSize(11).TextColor(ui.Hex("#a9c6f5")).Wrap()
			ui.Row(c).Gap(6).Children(func() {
				if flatBtn(c.Key("kx"+cf.Ptr), "采用外部", false).Clicked() {
					a.KeepExternal(cf.Ptr)
				}
				if flatBtn(c.Key("kl"+cf.Ptr), "保留我的", true).Clicked() {
					a.KeepLocal(cf.Ptr)
				}
			})
		})
	}
}

func (a *App) editedPtr(ptr string) bool {
	for _, e := range a.edits {
		if e.Ptr == ptr {
			return true
		}
	}
	return false
}

// vecRow：XYZ 三个可编辑数字。
func (a *App) vecRow(c *ui.Context, label, ptr string, v []float64) {
	if len(v) < 3 {
		return
	}
	propRow(c, label, func() {
		for i, ax := range []string{"X", "Y", "Z"} {
			i := i
			col := []ui.Color{cAxisX, cAxisY, cAxisZ}[i]
			a.numField(c, "f:"+ptr+":"+ax, label+" "+ax, v[i], ax, col, 0, func(nv float64) {
				// 前一个轴的输入可能尚未出帧，提交时以最新本地值为准。
				current := v
				for _, e := range a.edits {
					if latest, ok := e.Value.([]float64); e.Ptr == ptr && ok && len(latest) == len(v) {
						current = latest
					}
				}
				cp := append([]float64(nil), current...)
				cp[i] = nv
				a.SetEdit(ptr, cp, label)
			})
		}
		if a.editedPtr(ptr) {
			ui.Box(c).Size(5, 5).Radius(3).Background(cBlue)
		}
	})
}

func (a *App) numRow(c *ui.Context, label, ptr string, v float64) {
	propRow(c, label, func() {
		a.numField(c, "f:"+ptr, label+" 数值", v, "", ui.Color{}, 0, func(nv float64) {
			if label == "时长" || label == "种子" {
				nv = math.Round(nv)
			}
			a.SetEdit(ptr, nv, label)
		})
		if a.editedPtr(ptr) {
			ui.Box(c).Size(5, 5).Radius(3).Background(cBlue)
		}
	})
}

func (a *App) colorRow(c *ui.Context, label, ptr string, v []float64) {
	propRow(c, label, func() {
		a.colorField(c, "f:"+ptr, label+" 十六进制", v, func(nv []float64) { a.SetEdit(ptr, nv, label) })
		if a.editedPtr(ptr) {
			ui.Box(c).Size(5, 5).Radius(3).Background(cBlue)
		}
	})
}

func roView(c *ui.Context, label, val string) {
	propRow(c, label, func() {
		ui.Text(c, val).Font(mono).FontSize(11).TextColor(cText).Wrap().Grow(1).MinWidth(0)
	})
}

func (a *App) displayProps(c *ui.Context, n *Node) {
	id := strings.TrimPrefix(n.Key, "d:")
	d := a.model.Displays[id]
	if d == nil {
		return
	}
	ptr := n.Ptr
	var live *DisplayState
	for i := range a.frame.Disp {
		if a.frame.Disp[i].ID == id {
			live = &a.frame.Disp[i]
		}
	}
	open := a.secState("disp-live", true)
	section(c, fmt.Sprintf("当前变换 · Tick %s", fmtNum(math.Round(a.tick))), open, func() {
		muted(c, "渲染结果").FontSize(10)
	})
	if *open {
		if live != nil && a.frame.Tick == math.Round(a.tick) || live != nil {
			roView(c, "位置", fmtVec(live.T[:]))
			roView(c, "旋转", fmtVec(live.R[:]))
			roView(c, "缩放", fmtVec(live.S[:]))
		} else {
			a.emptyHint(c, "该对象在当前帧不可见")
		}
	}
	// 当前 tick 的关键帧。
	kfs := d.Get("keyframes")
	open = a.secState("disp-kf", true)
	ki := -1
	var nearest float64 = -1
	for i, k := range kfs.Items() {
		t, _ := k.Get("tick").F()
		if t == math.Round(a.tick) {
			ki = i
		}
		if nearest < 0 || math.Abs(t-a.tick) < math.Abs(nearest-a.tick) {
			nearest = t
		}
	}
	section(c, fmt.Sprintf("关键帧（共 %d）", kfs.Len()), open, func() {
		if ki >= 0 {
			badge(c, "◆ "+fmtNum(math.Round(a.tick)), ui.Hex("#2f4b74"), ui.Hex("#a9c6f5"))
		}
	})
	if *open {
		if ki < 0 {
			ui.Row(c).Padding(6, 10).Gap(8).Children(func() {
				muted(c, "当前 tick 没有关键帧")
				if nearest >= 0 {
					if flatBtn(c, "跳到 "+fmtNum(nearest), false).Clicked() {
						a.SetTick(nearest)
					}
				}
			})
		} else {
			k := kfs.Idx(ki)
			kp := fmt.Sprintf("%s/keyframes/%d", ptr, ki)
			for _, f := range []struct{ key, label string }{{"translation", "位置"}, {"rotation", "旋转"}, {"scale", "缩放"}} {
				if v, ok := k.Get(f.key).Vec(); ok {
					a.vecRow(c, f.label, kp+"/"+f.key, v)
				}
			}
			for _, m := range k.Fields() {
				switch m.Key {
				case "tick", "translation", "rotation", "scale":
					continue
				}
				if v, ok := m.Val.F(); ok && m.Val.Kind == JNum {
					a.numRow(c, m.Key, kp+"/"+m.Key, v)
				}
			}
		}
	}
	open = a.secState("disp-look", true)
	section(c, "外观", open, nil)
	if *open {
		if v, ok := d.Get("size").Vec(); ok {
			a.vecRow(c, "尺寸", ptr+"/size", v)
		}
		if v, ok := d.Get("color").Vec(); ok {
			a.colorRow(c, "颜色", ptr+"/color", v)
		}
		for _, m := range d.Fields() {
			switch m.Key {
			case "id", "size", "color", "keyframes":
				continue
			}
			if v, ok := m.Val.F(); ok && m.Val.Kind == JNum {
				a.numRow(c, m.Key, ptr+"/"+m.Key, v)
			} else {
				roView(c, m.Key, clip(m.Val.Text(a.eff), 80))
			}
		}
	}
}

func clip(s string, n int) string {
	r := []rune(s)
	if len(r) > n {
		return string(r[:n]) + "…"
	}
	return s
}

func (a *App) groupProps(c *ui.Context, n *Node) {
	open := a.secState("grp", true)
	section(c, fmt.Sprintf("成员 %d", len(n.Members)), open, nil)
	if *open {
		roView(c, "关键帧", fmt.Sprintf("%d 个 tick", len(n.Ticks)))
		limit := len(n.Members)
		if limit > 60 {
			limit = 60
		}
		for _, id := range n.Members[:limit] {
			id := id
			ch := changeFor(a.changes, a.model.ByKey["d:"+id])
			row := ui.ButtonBase(c.Key("m:"+id)).Height(20).Padding(0, 12).Gap(6).FocusRing(false)
			if row.Hovered() {
				row.Background(cHover)
			}
			if row.Clicked() {
				a.Select("d:" + id)
			}
			row.Children(func() {
				col := cMuted
				if d := a.model.Displays[id]; d != nil {
					if v, ok := d.Get("color").Vec(); ok {
						col = rgbColor(v)
					}
				}
				ui.Box(c).Size(8, 8).Radius(2).Background(col)
				monoTxt(c, id, cText).Grow(1).Ellipsis("…")
				if ch == 2 {
					badge(c, "NEW", ui.Hex("#2f6a52"), cGreenTxt)
				} else if ch == 1 {
					badge(c, "改", ui.Hex("#7a5a22"), cAmberTxt)
				}
			})
		}
		if limit < len(n.Members) {
			a.emptyHint(c, fmt.Sprintf("另有 %d 个成员，用大纲搜索定位", len(n.Members)-limit))
		}
	}
	if len(n.Members) == 0 && n.Ptr != "" {
		a.genericProps(c, n)
	}
}

func (a *App) cameraProps(c *ui.Context, n *Node) {
	cam := a.effRoot.Get("camera")
	open := a.secState("cam", true)
	section(c, "作品机位", open, func() {
		if a.camMode != 1 {
			if flatBtn(c, "通过机位查看", false).Height(18).Clicked() {
				a.UseSceneCamera()
			}
		}
	})
	if !*open || cam == nil {
		return
	}
	if v, ok := cam.Get("eye").Vec(); ok {
		a.vecRow(c, "机位", "/camera/eye", v)
	}
	if v, ok := cam.Get("target").Vec(); ok {
		a.vecRow(c, "目标", "/camera/target", v)
	}
	if v, ok := cam.Get("fov").F(); ok {
		a.numRow(c, "视角", "/camera/fov", v)
	}
	if kf := cam.Get("keyframes"); kf != nil {
		roView(c, "关键帧", fmt.Sprintf("%d 个", kf.Len()))
	}
	if a.hasFrame {
		roView(c, "当前帧", fmt.Sprintf("eye %s\ntarget %s", fmtVec(a.frame.SceneCam.Eye[:]), fmtVec(a.frame.SceneCam.Target[:])))
	}
}

func (a *App) genericProps(c *ui.Context, n *Node) {
	if n.Ptr == "" {
		return
	}
	node := a.effRoot.At(n.Ptr)
	if node == nil {
		a.emptyHint(c, "此对象已不在当前场景中")
		return
	}
	open := a.secState("gen:"+n.Key, true)
	section(c, "字段", open, nil)
	if !*open {
		return
	}
	if n.HasSpan {
		roView(c, "活动区间", fmt.Sprintf("tick %s – %s", fmtNum(n.Span[0]), fmtNum(n.Span[1])))
	}
	for _, m := range node.Fields() {
		p := n.Ptr + "/" + escapeSeg(m.Key)
		switch {
		case m.Val.Kind == JNum:
			v, _ := m.Val.F()
			a.numRow(c, m.Key, p, v)
		case m.Val.Kind == JArr && m.Val.Len() == 3 && isColorKey(m.Key):
			v, _ := m.Val.Vec()
			a.colorRow(c, m.Key, p, v)
		case m.Val.Kind == JArr && m.Val.Len() == 3:
			if v, ok := m.Val.Vec(); ok {
				a.vecRow(c, m.Key, p, v)
				continue
			}
			fallthrough
		default:
			roView(c, m.Key, clip(m.Val.Text(a.eff), 120))
		}
	}
}

func isColorKey(k string) bool {
	k = strings.ToLower(k)
	return strings.Contains(k, "color") || strings.Contains(k, "colour") || k == "tint"
}

// ---- 场景 ----

func (a *App) sceneProps(c *ui.Context) {
	if a.effRoot == nil {
		a.emptyHint(c, "尚未载入场景")
		return
	}
	r := a.effRoot
	open := a.secState("sc", true)
	section(c, "场景", open, nil)
	if *open {
		roView(c, "标识", r.Get("id").S())
		if v, ok := r.Get("durationTicks").F(); ok {
			a.numRow(c, "时长", "/durationTicks", v)
		}
		if v, ok := r.Get("seed").F(); ok {
			a.numRow(c, "种子", "/seed", v)
		}
		roView(c, "展示实体", strconv.Itoa(r.Get("displays").Len()))
		roView(c, "发射器", strconv.Itoa(r.Get("emitters").Len()))
		roView(c, "方块", strconv.Itoa(r.Get("blocks").Len()))
		if a.doc != nil && a.doc.Kind == SrcProject {
			roView(c, "变体", a.doc.Variant)
			roView(c, "机位", a.doc.Shot)
		}
	}
	if params := r.At("/meta/params"); params != nil && params.Len() > 0 {
		open = a.secState("sc-params", true)
		section(c, "配方参数", open, func() { muted(c, "构建时写入").FontSize(10) })
		if *open {
			for _, m := range params.Fields() {
				old := ""
				if a.changes != nil {
					old = a.changes.Params[m.Key]
				}
				propRow(c, m.Key, func() {
					col := cText
					if old != "" {
						col = cAmberTxt
					}
					ui.Text(c, m.Val.Text(a.eff)).Font(mono).FontSize(11).TextColor(col)
				})
			}
			a.emptyHint(c, "参数由生成脚本消费；改参数请让外部工具重新构建，这里显示每次构建写入的值与上次的差异。")
		}
	}
	if phases := a.model.Phases; len(phases) > 0 {
		open = a.secState("sc-phases", true)
		section(c, "阶段", open, nil)
		if *open {
			for _, p := range phases {
				p := p
				row := ui.ButtonBase(c.Key("ph:"+p.Name+fmtNum(p.Start))).Height(22).Padding(0, 10).Gap(8).FocusRing(false)
				if row.Hovered() {
					row.Background(cHover)
				}
				if row.Clicked() {
					a.SetTick(p.Start)
				}
				row.Children(func() {
					ui.Text(c, p.Name).FontSize(12).TextColor(cText).Grow(1)
					monoTxt(c, fmt.Sprintf("%s – %s", fmtNum(p.Start), fmtNum(p.End)), cDim)
				})
			}
		}
	}
	if env := r.Get("environment"); env != nil && env.Kind == JObj {
		n := a.model.ByKey["env"]
		if n != nil {
			a.genericProps(c, n)
		}
	}
}

// ---- 诊断 ----

func (a *App) diagProps(c *ui.Context) {
	open := a.secState("dg-disk", true)
	section(c, "磁盘版本", open, nil)
	if *open {
		if p := a.problem; p != nil {
			ui.Column(c).Margin(6, 8).Padding(8).Gap(4).Radius(3).Border(1, cRed).Background(ui.RGBA(229, 83, 75, 0.08)).Children(func() {
				ui.Text(c, p.Message).FontSize(12).TextColor(cRedTxt).Wrap()
				where := p.File
				if p.Line > 0 {
					where += fmt.Sprintf(":%d:%d", p.Line, p.Col)
				}
				monoTxt(c, where, cMuted).Wrap()
				if p.Hint != "" {
					ui.Text(c, p.Hint).FontSize(11).TextColor(cMuted).Wrap()
				}
				ui.Text(c, fmt.Sprintf("阶段 %s · 自 %s 起", p.Stage, p.Since.Format("15:04:05"))).FontSize(11).TextColor(cDim)
			})
		} else {
			ui.Row(c).Padding(6, 10).Gap(6).Children(func() {
				ui.Box(c).Size(7, 7).Radius(4).Background(cGreen)
				ui.Text(c, "最新磁盘版本已通过读取、校验与渲染").FontSize(12).TextColor(cText)
			})
		}
		if a.base != nil {
			roView(c, "修订", fmt.Sprintf("#%d · %s", a.base.Rev, a.base.At.Format("15:04:05")))
		}
		roView(c, "外部保存", fmt.Sprintf("%d 次", a.extCount))
	}
	open = a.secState("dg-warn", true)
	section(c, fmt.Sprintf("警告 %d", len(a.warnings)), open, nil)
	if *open {
		if len(a.warnings) == 0 {
			a.emptyHint(c, "无")
		}
		for _, w := range a.warnings {
			ui.Column(c).Padding(4, 10).Gap(2).Children(func() {
				ui.Text(c, w.Message).FontSize(12).TextColor(cAmberTxt).Wrap()
				if w.Path != "" || w.Code != "" {
					monoTxt(c, strings.TrimSpace(w.Code+" "+w.Path), cDim).Wrap()
				}
			})
		}
	}
	open = a.secState("dg-render", true)
	section(c, "渲染", open, nil)
	if *open {
		roView(c, "后端", "tickstage-viewd · "+a.adapter)
		if a.hasFrame {
			roView(c, "帧", fmt.Sprintf("%d×%d · rev %d · tick %s", a.frame.Img.Rect.Dx(), a.frame.Img.Rect.Dy(), a.frame.Rev, fmtNum(a.frame.Tick)))
			roView(c, "耗时", fmt.Sprintf("渲染 %.1f ms · 往返中位 %.1f ms", a.frame.Ms, a.avgFrameMs()))
			roView(c, "已出帧", strconv.Itoa(a.frameCount))
		}
		for _, e := range a.frameErr {
			ui.Text(c, e.Message).FontSize(12).TextColor(cRedTxt).Wrap().Padding(4, 10)
		}
		if a.vdFailure != "" {
			ui.Text(c, a.vdFailure).FontSize(12).TextColor(cRedTxt).Wrap().Padding(4, 10)
		}
		ui.Text(c, "说明：帧由 Rust wgpu 后端离屏渲染后经管道回读显示（非共享 GPU 纹理）。").FontSize(11).TextColor(cDim).Wrap().Padding(4, 10)
	}
}

// ---- 文件与修改 ----

func (a *App) fileProps(c *ui.Context) {
	if a.doc == nil {
		a.emptyHint(c, "未打开作品")
		return
	}
	open := a.secState("fp-edits", true)
	section(c, fmt.Sprintf("未保存的本地修改 %d", len(a.edits)), open, nil)
	if *open {
		if len(a.edits) == 0 {
			a.emptyHint(c, "无。外部工具写入会直接显示；你在这里的修改先只存在于客户端，⌘S 写回源文件。")
		}
		for _, e := range a.edits {
			e := e
			ui.Row(c).Padding(4, 10).Gap(6).Children(func() {
				ui.Column(c).Grow(1).MinWidth(0).Children(func() {
					monoTxt(c, e.Ptr, cText).Ellipsis("…")
					ui.Row(c).Gap(4).Children(func() {
						ui.Text(c, clip(e.Orig, 30)).Font(mono).FontSize(10).TextColor(cDim).Strikethrough()
						ui.Text(c, "→ "+clip(jsonText(e.Value), 40)).Font(mono).FontSize(10).TextColor(ui.Hex("#a9c6f5"))
					})
				})
				if flatBtn(c.Key("rv"+e.Ptr), "还原", false).Height(20).Clicked() {
					a.KeepExternal(e.Ptr)
				}
			})
		}
		if len(a.edits) > 0 {
			ui.Row(c).Padding(6, 10).Gap(6).Children(func() {
				if flatBtn(c, "保存 ⌘S", true).Clicked() {
					a.Save()
				}
				if flatBtn(c, "撤销 ⌘Z", false).Clicked() {
					a.UndoEdit()
				}
				if flatBtn(c, "全部放弃", false).Clicked() {
					a.DiscardEdits()
				}
			})
		}
		if a.doc.Kind == SrcScript {
			a.emptyHint(c, "这是 TypeScript 生成的场景，客户端只读；请修改脚本源码，保存后这里自动重建。")
		}
	}
	open = a.secState("fp-doc", true)
	section(c, "作品", open, nil)
	if *open {
		roView(c, "类型", a.doc.Kind.String())
		roView(c, "路径", a.doc.Path)
		if a.base != nil {
			roView(c, "SHA-256", clip(sha(a.base.Raw), 16))
		}
	}
	open = a.secState("fp-watch", true)
	files := a.currentWatch()
	section(c, fmt.Sprintf("监视的文件 %d", len(files)), open, nil)
	if *open {
		sort.Strings(files)
		root := a.doc.Dir()
		for _, f := range files {
			rel, err := filepath.Rel(root, f)
			if err != nil || strings.HasPrefix(rel, "..") {
				rel = f
			}
			ui.Row(c).Padding(2, 10).Gap(6).Children(func() {
				col := cDim
				if a.problem != nil && a.problem.File == f {
					col = cRed
				}
				ui.Box(c).Size(5, 5).Radius(3).Background(col)
				monoTxt(c, rel, cText).Ellipsis("…").Grow(1).MinWidth(0)
			})
		}
	}
	if a.changes != nil && !a.changes.Empty() {
		open = a.secState("fp-last", true)
		section(c, "最近一次外部修改", open, func() { monoTxt(c, a.changes.At.Format("15:04:05"), cDim) })
		if *open {
			ui.Text(c, a.changes.Summary).FontSize(12).TextColor(cAmberTxt).Wrap().Padding(4, 10)
			for i, k := range a.changes.Order {
				if i >= 30 {
					break
				}
				k := k
				o := a.changes.Objs[k]
				row := ui.ButtonBase(c.Key("lc:"+k)).Height(20).Padding(0, 10).Gap(6).FocusRing(false)
				if row.Hovered() {
					row.Background(cHover)
				}
				if row.Clicked() && a.model.ByKey[k] != nil {
					a.Select(k)
					a.propTab = 0
				}
				row.Children(func() {
					tag, col := "改", cAmberTxt
					if o.Added {
						tag, col = "新", cGreenTxt
					} else if o.Removed {
						tag, col = "删", cRedTxt
					}
					ui.Text(c, tag).FontSize(11).TextColor(col)
					monoTxt(c, k, cText).Grow(1).Ellipsis("…")
					monoTxt(c, fieldList(o.Fields), cDim)
				})
			}
		}
	}
	_ = time.Now
}

// ptrUnder：p 是否等于 base 或位于其下（按 pointer 段边界，避免 outer1 匹配 outer10）。
func ptrUnder(p, base string) bool {
	return p == base || strings.HasPrefix(p, base+"/")
}

// changedSummary：选中对象（或组）在最近一次外部修改中改了哪些字段、哪些关键帧 tick；tick 可点击跳转。
func (a *App) changedSummary(c *ui.Context, n *Node, ch *ObjChange) {
	if a.changes == nil {
		return
	}
	fields := map[string]bool{}
	members := 0
	if ch != nil && !ch.Added {
		for f := range ch.Fields {
			fields[f] = true
		}
	}
	for _, id := range n.Members {
		if o := a.changes.Objs["d:"+id]; o != nil && n.Kind != KDisplay {
			members++
			for f := range o.Fields {
				fields[f] = true
			}
		}
	}
	ticks := changedTicks(a.changes, a.model, n)
	if len(fields) == 0 && len(ticks) == 0 {
		return
	}
	var fs []string
	for f := range fields {
		fs = append(fs, f)
	}
	sort.Strings(fs)
	ui.Column(c).Padding(6, 10).Gap(4).Background(ui.RGBA(224, 160, 64, 0.08)).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
		who := ""
		if members > 0 {
			who = fmt.Sprintf("其中 %d 个成员 · ", members)
		}
		ui.Text(c, fmt.Sprintf("外部于 %s 修改：%s%s", a.changes.At.Format("15:04:05"), who, strings.Join(fs, "、"))).FontSize(11).TextColor(cAmberTxt).Wrap()
		if len(ticks) == 0 {
			return
		}
		ui.Row(c).Gap(4).Wrap().Children(func() {
			muted(c, "关键帧").FontSize(11)
			for i, t := range ticks {
				if i >= 12 {
					muted(c, fmt.Sprintf("等 %d 个", len(ticks))).FontSize(11)
					break
				}
				t := t
				b := ui.ButtonBase(c.Key("ct:"+fmtNum(t))).Padding(0, 5).Radius(2).Border(1, ui.Hex("#7a5a22")).Label("跳到变化的关键帧 " + fmtNum(t)).FocusRing(false)
				if t == math.Round(a.tick) {
					b.Background(ui.RGBA(224, 160, 64, 0.25))
				}
				if b.Clicked() {
					a.SetTick(t)
				}
				b.Children(func() { ui.Text(c, "◆ "+fmtNum(t)).Font(mono).FontSize(10).TextColor(cAmberTxt) })
			}
		})
	})
}
