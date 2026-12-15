package main

// 动画工作区：选中部件（展示体）、发射器 motion 或作品机位的关键帧通道，按 docs/scene.md §3.3 求值画曲线；
// 关键帧可点选、拖动（时间 / 数值）、在播放头添加、删除、改缓动。修改整体替换关键帧数组，走本地修改管线（⌘S 写回）。

import (
	"encoding/json"
	"fmt"
	"math"
	"sort"
	"strings"

	"github.com/egoist/mygo/ui"
)

type animUI struct {
	tab      int // 0 曲线编辑器，1 摄影表
	chanSel  int
	hidden   map[string]bool
	keySel   int // 选中关键帧下标，-1 无
	keyOf    string
	dragging bool
	dragKey  int
	dragT    float64
	dragV    float64
	moved    bool
	start    [2]float32
	lo, hi   float64 // 拖动期间冻结的数值范围
	rect     ui.Rect
}

type channel struct {
	Field string
	Comp  int // -1 标量
	Label string
	Def   float64
	Color ui.Color
}

func (ch channel) key() string { return fmt.Sprintf("%s.%d", ch.Field, ch.Comp) }

// kfTrack：当前选中对象的关键帧来源。
type kfTrack struct {
	Ptr   string // 关键帧数组的 pointer
	Field string // keyframes / motion
	Arr   *JNode
	Chans []channel
	Name  string
}

var axisCols = []ui.Color{cAxisX, cAxisY, cAxisZ}

func vecChans(field, label string, def float64) []channel {
	var out []channel
	for i, ax := range []string{"X", "Y", "Z"} {
		out = append(out, channel{Field: field, Comp: i, Label: label + " " + ax, Def: def, Color: axisCols[i]})
	}
	return out
}

func (a *App) animTrack() *kfTrack {
	if a.model == nil || a.effRoot == nil {
		return nil
	}
	n := a.model.ByKey[a.sel]
	if n == nil {
		return nil
	}
	switch n.Kind {
	case KDisplay:
		arr := a.effRoot.At(n.Ptr + "/keyframes")
		if arr == nil {
			return nil
		}
		ch := append(append(vecChans("translation", "位置", 0), vecChans("rotation", "旋转", 0)...), vecChans("scale", "缩放", 1)...)
		return &kfTrack{Ptr: n.Ptr + "/keyframes", Field: "keyframes", Arr: arr, Chans: ch, Name: n.Label}
	case KEmitter:
		arr := a.effRoot.At(n.Ptr + "/motion")
		if arr == nil || arr.Len() == 0 {
			return nil
		}
		return &kfTrack{Ptr: n.Ptr + "/motion", Field: "motion", Arr: arr, Chans: vecChans("offset", "偏移", 0), Name: n.Label}
	case KCamera:
		arr := a.effRoot.At("/camera/keyframes")
		if arr == nil || arr.Len() == 0 {
			return nil
		}
		ch := append(append(vecChans("eye", "机位", 0), vecChans("target", "目标", 0)...), channel{Field: "fov", Comp: -1, Label: "视角", Def: 50, Color: ui.Hex("#c79af0")})
		return &kfTrack{Ptr: "/camera/keyframes", Field: "keyframes", Arr: arr, Chans: ch, Name: "作品机位"}
	}
	return nil
}

func keyTick(k *JNode) float64 { t, _ := k.Get("tick").F(); return t }

func chanValue(k *JNode, ch channel) float64 {
	v := k.Get(ch.Field)
	if v == nil {
		return ch.Def
	}
	if ch.Comp < 0 {
		f, _ := v.F()
		return f
	}
	if vec, ok := v.Vec(); ok && len(vec) > ch.Comp {
		return vec[ch.Comp]
	}
	return ch.Def
}

func easeU(ease string, u float64) float64 {
	switch ease {
	case "step":
		return 0
	case "smooth":
		return u * u * (3 - 2*u)
	}
	return u
}

// evalChan 按 §3.3 求值：首帧前取首帧、末帧后取末帧；ease 描述本帧到下一帧。
func evalChan(keys []*JNode, ch channel, t float64) float64 {
	if len(keys) == 0 {
		return ch.Def
	}
	if t <= keyTick(keys[0]) {
		return chanValue(keys[0], ch)
	}
	for i := 0; i+1 < len(keys); i++ {
		t0, t1 := keyTick(keys[i]), keyTick(keys[i+1])
		if t >= t0 && t < t1 {
			u := easeU(keys[i].Get("ease").S(), (t-t0)/(t1-t0))
			v0, v1 := chanValue(keys[i], ch), chanValue(keys[i+1], ch)
			return v0 + (v1-v0)*u
		}
	}
	return chanValue(keys[len(keys)-1], ch)
}

func (a *App) animView(c *ui.Context) {
	tr := a.animTrack()
	if tr == nil || a.an.keyOf != tr.Ptr {
		a.an.keySel, a.an.dragging = -1, false
		if tr != nil {
			a.an.keyOf = tr.Ptr
		}
	}
	if tr != nil && a.an.chanSel >= len(tr.Chans) {
		a.an.chanSel = 0
	}
	ui.Row(c).Grow(1).Gap(1).Background(cEdge).AlignItems(ui.Stretch).MinHeight(0).Children(func() {
		a.outline(c)
		ui.Column(c).Grow(1).Gap(1).MinWidth(0).Background(cEdge).Children(func() {
			a.viewportSection(c)
			ui.Column(c).Height(300).Background(cPanel).Children(func() {
				ui.Row(c).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
					for i, name := range []string{"曲线编辑器", "摄影表"} {
						i := i
						t := ui.ButtonBase(c.Key("antab" + name)).Label(name).FocusRing(false)
						if t.Clicked() {
							a.an.tab = i
						}
						t.Children(func() { tabLabel(c, name, a.an.tab == i) })
					}
					ui.Spacer(c)
					a.transport(c)
				})
				if a.an.tab == 1 {
					a.dopesheetBody(c)
				} else {
					a.curveEditor(c, tr)
				}
			})
		})
		a.animInspector(c, tr)
	})
}

// transport：播放与 tick 输入（动画、特效工作区共用）。
func (a *App) transport(c *ui.Context) {
	ui.Row(c).Gap(2).Padding(0, 8).Children(func() {
		pl, lbl := icPlay, "播放（空格）"
		if a.playing {
			pl, lbl = icPause, "暂停（空格）"
		}
		if iconBtn(c, icPrevKey, "上一关键帧（⇧←）", false).Clicked() {
			a.jumpKey(-1)
		}
		if iconBtn(c, pl, lbl, true).Clicked() {
			a.TogglePlay()
		}
		if iconBtn(c, icNextKey, "下一关键帧（⇧→）", false).Clicked() {
			a.jumpKey(1)
		}
		muted(c, "Tick").Margin(0, 0, 0, 6)
		a.numField(c, "tp-tick", "当前 Tick", math.Round(a.tick*10)/10, "", ui.Color{}, 56, func(v float64) { a.SetTick(v) })
		d := 0.0
		if a.model != nil {
			d = a.model.Duration
		}
		monoTxt(c, "/ "+fmtNum(d), cDim)
	})
}

func (a *App) curveEditor(c *ui.Context, tr *kfTrack) {
	if tr == nil {
		a.animEmpty(c)
		return
	}
	ui.Row(c).Grow(1).AlignItems(ui.Stretch).MinHeight(0).Children(func() {
		ui.Column(c).Width(220).BorderEndWidth(1).BorderColor(cLine).Children(func() {
			ui.Row(c).Height(24).Padding(0, 8).Gap(6).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
				ui.Text(c, tr.Name).FontSize(12).Bold().TextColor(cBright).Grow(1).SingleLine().Ellipsis("…")
				monoTxt(c, fmt.Sprintf("%d 帧", tr.Arr.Len()), cDim)
			})
			ui.Scroll(c).Grow(1).Children(func() {
				ui.Column(c).Children(func() {
					for i, ch := range tr.Chans {
						i, ch := i, ch
						row := ui.Row(c.Key("ch:"+ch.key())).Height(22).Padding(0, 10).Gap(8).Label("通道 " + ch.Label)
						if a.an.chanSel == i {
							row.Background(cSelSoft)
						} else if row.Hovered() {
							row.Background(ui.Hex("#2a2b30"))
						}
						if row.Clicked() {
							a.an.chanSel = i
							delete(a.an.hidden, ch.key())
						}
						row.Children(func() {
							tc := cText
							if !a.sameGroup(tr, ch) {
								tc = cDim // 其他量纲的组：点选后切换纵轴
							}
							ui.Box(c).Size(10, 2).Background(ch.Color)
							ui.Text(c, ch.Label).FontSize(12).TextColor(tc).Grow(1)
							eye := ui.ButtonBase(c.Key("chv:"+ch.key())).Size(16, 16).Center().Label("显示曲线 " + ch.Label).FocusRing(false)
							if eye.Clicked() {
								if a.an.hidden == nil {
									a.an.hidden = map[string]bool{}
								}
								a.an.hidden[ch.key()] = !a.an.hidden[ch.key()]
							}
							col := cMuted
							if a.an.hidden[ch.key()] {
								col = ui.Hex("#4a4c52")
							}
							eye.Children(func() { icon(c, icEye, 11, col) })
						})
					}
				})
			})
		})
		cv := ui.Box(c).Grow(1).FillHeight().Background(ui.Hex("#1e1f23")).Focusable().FocusRing(false).Label("曲线画布")
		cv.HandleInput(func(ev ui.InputEvent) bool { return a.curveInput(ev, tr) })
		cv.Draw(func(p *ui.Painter, r ui.Rect) { a.drawCurves(p, r, tr) })
	})
}

func (a *App) animEmpty(c *ui.Context) {
	ui.Column(c).Grow(1).Padding(16).Gap(8).Children(func() {
		n := (*Node)(nil)
		if a.model != nil {
			n = a.model.ByKey[a.sel]
		}
		if n != nil && len(n.Members) > 1 {
			ui.Text(c, fmt.Sprintf("「%s」是一组 %d 个部件，曲线按单个部件显示。选一个成员：", n.Label, len(n.Members))).FontSize(12).TextColor(cText)
			ui.Row(c).Gap(4).Wrap().Children(func() {
				for i, id := range n.Members {
					if i >= 40 {
						break
					}
					id := id
					if flatBtn(c.Key("am:"+id), strings.TrimPrefix(id, n.Label), false).Height(20).Clicked() {
						a.Select("d:" + id)
					}
				}
			})
			return
		}
		ui.Text(c, "在左侧大纲或视口里选一个部件（展示体）、带 motion 的发射器或作品机位，这里显示它的关键帧通道曲线。").FontSize(12).TextColor(cDim).Wrap()
		ui.Text(c, "拖动关键帧点：左右改时间、上下改当前通道的值；双击空白处在该 tick 添加关键帧。修改为本地修改，⌘S 写回源文件。").FontSize(12).TextColor(cDim).Wrap()
	})
}

type curveGeom struct {
	r      ui.Rect
	lo, hi float64
	dur    float64
}

func (g curveGeom) x(t float64) float32 {
	return g.r.X + 40 + float32(t/math.Max(g.dur, 1))*(g.r.W-52)
}
func (g curveGeom) tAt(x float32) float64 {
	return float64(x-g.r.X-40) / float64(g.r.W-52) * math.Max(g.dur, 1)
}
func (g curveGeom) y(v float64) float32 {
	return g.r.Y + 22 + float32((g.hi-v)/(g.hi-g.lo))*(g.r.H-34)
}
func (g curveGeom) vAt(y float32) float64 {
	return g.hi - float64(y-g.r.Y-22)/float64(g.r.H-34)*(g.hi-g.lo)
}

func (a *App) curveRange(tr *kfTrack) (float64, float64) {
	keys := tr.Arr.Items()
	lo, hi := math.Inf(1), math.Inf(-1)
	for _, ch := range tr.Chans {
		if a.an.hidden[ch.key()] || !a.sameGroup(tr, ch) {
			continue
		}
		for _, k := range keys {
			v := chanValue(k, ch)
			lo, hi = math.Min(lo, v), math.Max(hi, v)
		}
	}
	if math.IsInf(lo, 0) {
		lo, hi = 0, 1
	}
	if hi-lo < 1e-6 {
		lo, hi = lo-1, hi+1
	}
	pad := (hi - lo) * 0.08
	return lo - pad, hi + pad
}

// sameGroup：与当前通道同一字段（位置 / 旋转 / 缩放…）。量纲不同的组不共用纵轴，只画当前组。
func (a *App) sameGroup(tr *kfTrack, ch channel) bool {
	if a.an.chanSel < 0 || a.an.chanSel >= len(tr.Chans) {
		return true
	}
	return tr.Chans[a.an.chanSel].Field == ch.Field
}

func (a *App) curveGeom(r ui.Rect, tr *kfTrack) curveGeom {
	g := curveGeom{r: r}
	if a.model != nil {
		g.dur = a.model.Duration
	}
	if a.an.dragging {
		g.lo, g.hi = a.an.lo, a.an.hi
	} else {
		g.lo, g.hi = a.curveRange(tr)
	}
	return g
}

// dragKeys：拖动中的关键帧副本（未提交前只用于绘制）。
func (a *App) dragKeys(tr *kfTrack) []*JNode {
	keys := tr.Arr.Items()
	if !a.an.dragging || !a.an.moved || a.an.dragKey < 0 || a.an.dragKey >= len(keys) {
		return keys
	}
	out, _ := a.keysWith(tr, a.an.dragKey, a.an.dragT, a.an.dragV)
	return out
}

// keysWith 返回把第 i 帧移到 (t, v)（当前通道）后的关键帧数组：节点与可编码值。
func (a *App) keysWith(tr *kfTrack, i int, t, v float64) ([]*JNode, []any) {
	vals := make([]any, 0, tr.Arr.Len())
	for j, k := range tr.Arr.Items() {
		m, _ := k.ToAny().(map[string]any)
		if j == i {
			m["tick"] = t
			setChan(m, tr.Chans[a.an.chanSel], v)
		}
		vals = append(vals, m)
	}
	b, _ := json.Marshal(vals)
	n, _ := ParseJSON(b)
	return n.Items(), vals
}

func setChan(m map[string]any, ch channel, v float64) {
	v = math.Round(v*10000) / 10000
	if ch.Comp < 0 {
		m[ch.Field] = v
		return
	}
	var vec []any
	if cur, ok := m[ch.Field].([]any); ok && len(cur) == 3 {
		vec = append([]any(nil), cur...)
	} else {
		vec = []any{ch.Def, ch.Def, ch.Def}
	}
	vec[ch.Comp] = v
	m[ch.Field] = vec
}

func (a *App) drawCurves(p *ui.Painter, r ui.Rect, tr *kfTrack) {
	a.an.rect = r
	g := a.curveGeom(r, tr)
	keys := a.dragKeys(tr)
	// 网格与刻度。
	step := 10.0
	for step*float64(r.W-52)/math.Max(g.dur, 1) < 40 {
		step *= 2
	}
	for t := 0.0; t <= g.dur+1e-6; t += step {
		x := g.x(t)
		p.Line(x, r.Y+18, x, r.Y+r.H, 1, ui.RGBA(255, 255, 255, 0.05))
		p.Text(x+3, r.Y+3, fmtNum(t), 10, cDim)
	}
	vstep := niceStep((g.hi - g.lo) / 5)
	for v := math.Ceil(g.lo/vstep) * vstep; v <= g.hi; v += vstep {
		y := g.y(v)
		col := ui.RGBA(255, 255, 255, 0.05)
		if math.Abs(v) < vstep/1e6 {
			col = ui.RGBA(255, 255, 255, 0.14)
		}
		p.Line(r.X+40, y, r.X+r.W, y, 1, col)
		p.Text(r.X+4, y-6, fmtNum(math.Round(v*1000)/1000), 9, cDim)
	}
	if a.model != nil {
		for _, ph := range a.model.Phases {
			p.Text(g.x(ph.Start)+3, r.Y+r.H-14, ph.Name, 10, ui.Hex("#8fa8f0"))
			p.Line(g.x(ph.Start), r.Y+18, g.x(ph.Start), r.Y+r.H, 1, ui.RGBA(143, 168, 240, 0.18))
		}
	}
	// 曲线：逐像素列求值，与渲染端的插值规则一致。
	active := a.an.chanSel
	for ci, ch := range tr.Chans {
		if a.an.hidden[ch.key()] || !a.sameGroup(tr, ch) {
			continue
		}
		col := ch.Color
		w := float32(1.2)
		if ci != active {
			col = col.Alpha(0.45)
		} else {
			w = 2
		}
		var path ui.Path
		first := true
		x0, x1 := g.x(0), g.x(g.dur)
		for x := x0; x <= x1; x += 2 {
			t := g.tAt(x)
			y := g.y(evalChan(keys, ch, t))
			if first {
				path.MoveTo(x, y)
				first = false
			} else {
				path.LineTo(x, y)
			}
		}
		p.StrokePath(&path, w, col)
	}
	// 关键帧点：当前通道画实心方块，其他可见通道画小点。
	for ci, ch := range tr.Chans {
		if a.an.hidden[ch.key()] || !a.sameGroup(tr, ch) {
			continue
		}
		for i, k := range keys {
			x, y := g.x(keyTick(k)), g.y(chanValue(k, ch))
			if ci == active {
				sz := float32(7)
				col := ch.Color
				if i == a.an.keySel {
					sz = 10
					p.Fill(ui.Rect{X: x - sz/2 - 2, Y: y - sz/2 - 2, W: sz + 4, H: sz + 4}, ui.Hex("#ffffff"), 2)
				}
				p.Fill(ui.Rect{X: x - sz/2, Y: y - sz/2, W: sz, H: sz}, col, 1)
			} else {
				p.Fill(ui.Rect{X: x - 2, Y: y - 2, W: 4, H: 4}, ch.Color.Alpha(0.6), 2)
			}
		}
	}
	// 外部修改过的关键帧：底部刻度。
	if a.changes != nil && a.showChg {
		if n := a.model.ByKey[a.sel]; n != nil {
			for _, t := range changedTicks(a.changes, a.model, n) {
				x := g.x(t)
				p.Fill(ui.Rect{X: x - 1.5, Y: r.Y + r.H - 4, W: 3, H: 3}, cAmber, 1)
			}
		}
	}
	x := g.x(a.tick)
	p.Line(x, r.Y, x, r.Y+r.H, 1, cBlue)
	if a.an.dragging && a.an.moved {
		ch := tr.Chans[active]
		lbl := fmt.Sprintf("tick %s · %s %s", fmtNum(a.an.dragT), ch.Label, fmtNum(math.Round(a.an.dragV*1000)/1000))
		w, _ := p.MeasureText(0, ui.Span{Text: lbl, Size: 11, Font: mono})
		bx := ui.Rect{X: r.X + r.W - w - 22, Y: r.Y + 20, W: w + 12, H: 18}
		p.Fill(bx, ui.RGBA(22, 23, 25, 0.9), 3)
		p.RichText(bx.X+6, bx.Y+2, 0, ui.Span{Text: lbl, Size: 11, Font: mono, Color: cBright})
	}
}

func niceStep(raw float64) float64 {
	if raw <= 0 {
		return 1
	}
	e := math.Pow(10, math.Floor(math.Log10(raw)))
	for _, m := range []float64{1, 2, 5, 10} {
		if raw <= m*e {
			return m * e
		}
	}
	return 10 * e
}

func (a *App) curveInput(ev ui.InputEvent, tr *kfTrack) bool {
	r := a.an.rect
	if r.W < 60 {
		return false
	}
	local := ui.Rect{W: r.W, H: r.H}
	g := a.curveGeom(local, tr)
	keys := tr.Arr.Items()
	ch := tr.Chans[a.an.chanSel]
	switch ev.Kind {
	case ui.InputPointerDown:
		if ev.Button != 0 {
			return false
		}
		if ev.Clicks >= 2 {
			t := math.Round(g.tAt(ev.X))
			if t >= 0 && t <= g.dur {
				a.AddKeyframe(t)
			}
			return true
		}
		best, bd := -1, float32(9)
		for i, k := range keys {
			dx, dy := g.x(keyTick(k))-ev.X, g.y(chanValue(k, ch))-ev.Y
			if d := float32(math.Hypot(float64(dx), float64(dy))); d < bd {
				best, bd = i, d
			}
		}
		if best < 0 {
			// 空白处单击：移动播放头。
			a.SetTick(math.Round(math.Max(0, math.Min(g.dur, g.tAt(ev.X)))))
			a.an.keySel = -1
			return true
		}
		a.an.keySel = best
		a.an.dragging, a.an.moved, a.an.dragKey = true, false, best
		a.an.start = [2]float32{ev.X, ev.Y}
		a.an.lo, a.an.hi = g.lo, g.hi
		a.an.dragT, a.an.dragV = keyTick(keys[best]), chanValue(keys[best], ch)
		return true
	case ui.InputPointerMove:
		if !a.an.dragging || ev.Button < 0 {
			return false
		}
		if math.Hypot(float64(ev.X-a.an.start[0]), float64(ev.Y-a.an.start[1])) > 3 {
			a.an.moved = true
		}
		if !a.an.moved {
			return true
		}
		i := a.an.dragKey
		lo, hi := 0.0, g.dur
		if i > 0 {
			lo = keyTick(keys[i-1]) + 1
		}
		if i+1 < len(keys) {
			hi = keyTick(keys[i+1]) - 1
		}
		t := math.Round(g.tAt(ev.X))
		if ev.Mods&ui.Shift != 0 {
			t = keyTick(keys[i]) // ⇧ 只改数值
		}
		a.an.dragT = math.Max(lo, math.Min(hi, t))
		v := g.vAt(ev.Y)
		if ev.Mods&ui.Alt != 0 {
			v = chanValue(keys[i], ch) // ⌥ 只改时间
		}
		a.an.dragV = v
		return true
	case ui.InputPointerUp:
		if a.an.dragging && a.an.moved {
			k := keys[a.an.dragKey]
			if a.an.dragT != keyTick(k) || math.Abs(a.an.dragV-chanValue(k, ch)) > 1e-9 {
				_, vals := a.keysWith(tr, a.an.dragKey, a.an.dragT, a.an.dragV)
				a.commitKeys(tr, vals, fmt.Sprintf("关键帧 %s", ch.Label))
				a.logf("drag key %d → tick %s %s=%s", a.an.dragKey, fmtNum(a.an.dragT), ch.Label, fmtNum(a.an.dragV))
			}
		}
		a.an.dragging = false
		return true
	case ui.InputKeyDown:
		if (ev.Key == ui.KeyBackspace || ev.Key == ui.KeyDelete) && a.an.keySel >= 0 {
			a.DeleteKeyframe(a.an.keySel)
			return true
		}
	}
	return false
}

func (a *App) commitKeys(tr *kfTrack, vals []any, label string) {
	a.SetEdit(tr.Ptr, vals, label)
}

// AddKeyframe 在 tick t 处按当前曲线取值插入一个关键帧（已有则只选中它）。
func (a *App) AddKeyframe(t float64) {
	tr := a.animTrack()
	if tr == nil {
		return
	}
	keys := tr.Arr.Items()
	for i, k := range keys {
		if keyTick(k) == t {
			a.an.keySel = i
			return
		}
	}
	nk := map[string]any{"tick": t}
	used := map[string]bool{}
	for _, k := range keys {
		for _, m := range k.Fields() {
			used[m.Key] = true
		}
	}
	for _, ch := range tr.Chans {
		if !used[ch.Field] && ch.Field != "translation" && ch.Field != "offset" {
			continue
		}
		setChan(nk, ch, evalChan(keys, ch, t))
	}
	// 新帧沿用所在区段的缓动，曲线形状不变。
	for i := len(keys) - 1; i >= 0; i-- {
		if keyTick(keys[i]) < t {
			if e := keys[i].Get("ease").S(); e != "" {
				nk["ease"] = e
			}
			break
		}
	}
	var vals []any
	pos := len(keys)
	for i, k := range keys {
		if keyTick(k) > t && pos == len(keys) {
			pos = i
			vals = append(vals, nk)
		}
		vals = append(vals, k.ToAny())
	}
	if pos == len(keys) {
		vals = append(vals, nk)
	}
	a.commitKeys(tr, vals, "添加关键帧")
	a.an.keySel = pos
	a.logf("add key tick %s at index %d", fmtNum(t), pos)
}

func (a *App) DeleteKeyframe(i int) {
	tr := a.animTrack()
	if tr == nil || i < 0 || i >= tr.Arr.Len() {
		return
	}
	if tr.Arr.Len() <= 1 {
		a.notify("至少要保留一个关键帧", true)
		return
	}
	var vals []any
	for j, k := range tr.Arr.Items() {
		if j != i {
			vals = append(vals, k.ToAny())
		}
	}
	t := keyTick(tr.Arr.Idx(i))
	a.commitKeys(tr, vals, "删除关键帧")
	a.an.keySel = -1
	a.logf("delete key tick %s", fmtNum(t))
}

func (a *App) SetEase(i int, ease string) {
	tr := a.animTrack()
	if tr == nil || i < 0 || i >= tr.Arr.Len() {
		return
	}
	var vals []any
	for j, k := range tr.Arr.Items() {
		m, _ := k.ToAny().(map[string]any)
		if j == i {
			if ease == "linear" {
				delete(m, "ease")
			} else {
				m["ease"] = ease
			}
		}
		vals = append(vals, m)
	}
	a.commitKeys(tr, vals, "缓动")
}

var easeNames = []struct{ key, label string }{{"linear", "线性"}, {"smooth", "平滑（smoothstep）"}, {"step", "阶跃（保持）"}}

func easeLabel(e string) string {
	if e == "" {
		e = "linear"
	}
	for _, x := range easeNames {
		if x.key == e {
			return x.label
		}
	}
	return e
}

func (a *App) animInspector(c *ui.Context, tr *kfTrack) {
	ui.Column(c).Width(320).Background(cPanel).MinHeight(0).Children(func() {
		ui.Row(c).Height(26).Padding(0, 10).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			ui.Text(c, "关键帧").FontSize(12).Bold().TextColor(cBright)
		})
		ui.Scroll(c).Grow(1).Children(func() {
			ui.Column(c).Children(func() {
				if tr == nil {
					a.emptyHint(c, "未选中带关键帧的对象。")
					return
				}
				keys := tr.Arr.Items()
				ch := tr.Chans[a.an.chanSel]
				open := a.secState("an-key", true)
				section(c, "活动关键帧", open, nil)
				if *open {
					roView(c, "对象", tr.Name)
					roView(c, "通道", ch.Label)
					if i := a.an.keySel; i >= 0 && i < len(keys) {
						k := keys[i]
						kt := keyTick(k)
						propRow(c, "帧", func() {
							a.numField(c, "ak-tick", "关键帧 tick", kt, "", ui.Color{}, 0, func(v float64) {
								v = math.Round(v)
								lo, hi := 0.0, a.model.Duration
								if i > 0 {
									lo = keyTick(keys[i-1]) + 1
								}
								if i+1 < len(keys) {
									hi = keyTick(keys[i+1]) - 1
								}
								if v < lo || v > hi {
									a.notify(fmt.Sprintf("tick 须在相邻关键帧之间（%s – %s）", fmtNum(lo), fmtNum(hi)), true)
									return
								}
								_, vals := a.keysWith(tr, i, v, chanValue(k, ch))
								a.commitKeys(tr, vals, "关键帧时间")
							})
						})
						propRow(c, "值", func() {
							a.numField(c, "ak-val", "关键帧数值", chanValue(k, ch), "", ui.Color{}, 0, func(v float64) {
								_, vals := a.keysWith(tr, i, kt, v)
								a.commitKeys(tr, vals, "关键帧 "+ch.Label)
							})
						})
						propRow(c, "插值", func() {
							e := k.Get("ease").S()
							b := ui.ButtonBase(c.Key("ak-ease")).Height(20).Grow(1).Padding(0, 6).Gap(6).Radius(3).Background(cField).Border(1, cEdge).Label("缓动")
							b.Children(func() {
								ui.Text(c, easeLabel(e)).FontSize(12).TextColor(cText).Grow(1)
								icon(c, icDown, 9, cMuted)
							})
							b.Menu(func(m *ui.Menu) {
								for _, x := range easeNames {
									if m.Item(x.label).Checked(x.key == e || (e == "" && x.key == "linear")).Chosen() {
										a.SetEase(i, x.key)
									}
								}
							})
						})
						ui.Text(c, "缓动描述从本帧到下一帧的区段（docs/scene.md §3.3）。").FontSize(11).TextColor(cDim).Wrap().Padding(2, 10)
						ui.Row(c).Padding(6, 10).Gap(6).Children(func() {
							if flatBtn(c.Key("ak-del"), "删除关键帧", false).Clicked() {
								a.DeleteKeyframe(i)
							}
							if flatBtn(c.Key("ak-go"), "跳到此帧", false).Clicked() {
								a.SetTick(kt)
							}
						})
					} else {
						a.emptyHint(c, "在曲线上点选关键帧；双击空白处或用下方按钮添加。")
					}
					ui.Row(c).Padding(0, 10).Margin(0, 0, 6, 0).Children(func() {
						if flatBtn(c.Key("ak-add"), "在播放头 "+fmtNum(math.Round(a.tick))+" 添加关键帧", true).Clicked() {
							a.AddKeyframe(math.Round(a.tick))
						}
					})
				}
				open = a.secState("an-clip", true)
				section(c, "轨道", open, nil)
				if *open {
					if len(keys) > 0 {
						roView(c, "关键帧", fmt.Sprintf("%d 个 · tick %s – %s", len(keys), fmtNum(keyTick(keys[0])), fmtNum(keyTick(keys[len(keys)-1]))))
					}
					eases := map[string]int{}
					for _, k := range keys[:max(0, len(keys)-1)] {
						e := k.Get("ease").S()
						if e == "" {
							e = "linear"
						}
						eases[e]++
					}
					var es []string
					for k, v := range eases {
						es = append(es, fmt.Sprintf("%s %d", easeLabel(k), v))
					}
					sort.Strings(es)
					roView(c, "区段", strings.Join(es, " · "))
					roView(c, "来源", tr.Ptr)
				}
				a.animCheck(c, tr)
			})
		})
	})
}

// animCheck：曲线在当前 tick 的求值与渲染端回传的实际变换对照（展示体）。
func (a *App) animCheck(c *ui.Context, tr *kfTrack) {
	n := a.model.ByKey[a.sel]
	if n == nil || n.Kind != KDisplay || !a.hasFrame {
		return
	}
	id := strings.TrimPrefix(n.Key, "d:")
	var live *DisplayState
	for i := range a.frame.Disp {
		if a.frame.Disp[i].ID == id {
			live = &a.frame.Disp[i]
		}
	}
	open := a.secState("an-chk", true)
	section(c, fmt.Sprintf("渲染核对 · Tick %s", fmtNum(math.Round(a.frame.Tick*10)/10)), open, nil)
	if !*open || live == nil {
		return
	}
	keys := tr.Arr.Items()
	worst := 0.0
	for _, f := range []struct {
		field string
		got   [3]float64
	}{{"translation", live.T}, {"rotation", live.R}, {"scale", live.S}} {
		var ev [3]float64
		for _, ch := range tr.Chans {
			if ch.Field == f.field {
				ev[ch.Comp] = evalChan(keys, ch, a.frame.Tick)
			}
		}
		for i := 0; i < 3; i++ {
			worst = math.Max(worst, math.Abs(ev[i]-f.got[i]))
		}
		roView(c, map[string]string{"translation": "位置", "rotation": "旋转", "scale": "缩放"}[f.field], fmtVec(ev[:]))
	}
	col, txt := cGreenTxt, fmt.Sprintf("曲线求值与渲染端一致（最大偏差 %.4f）", worst)
	if worst > 1e-3 {
		col, txt = cAmberTxt, fmt.Sprintf("曲线求值与渲染端相差 %.4f（可能是旋转环绕或尚未出帧）", worst)
	}
	ui.Text(c, txt).FontSize(11).TextColor(col).Wrap().Padding(2, 10)
}
