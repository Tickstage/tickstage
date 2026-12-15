package main

// 特效工作区：x-layers 分层轨道与粒子发射器。图层列表、图层时间线（拖动条改起点）、选中项的参数（走本地修改）、
// 慢放预览、逐 tick 粒子数（viewd scan 实测）与分层运行报告。

import (
	"encoding/json"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"github.com/egoist/mygo/ui"
)

type fxUI struct {
	leftTab  int // 0 图层，1 样例
	samples  []card
	scanned  bool
	dragKey  string
	dragFrom float64
	dragDT   float64
	dragX0   float32
	moved    bool
	laneR    ui.Rect
}

type scanState struct {
	Rev     uint64
	Busy    bool
	Res     *ScanResult
	At      time.Time
	ErrText string
}

// ensureScan 让分析用的 viewd 对当前生效版本（含本地修改）逐 tick 求值；结果用于粒子曲线与出画检查。
func (a *App) ensureScan() {
	if a.eff == nil || a.accepted == 0 || a.scan.Rev == a.accepted {
		return
	}
	if a.ana == nil {
		a.ana = NewViewd(a.env.ViewdBin)
		a.ana.OnScan = func(r ScanResult) { a.post(func() { a.onScan(r) }) }
		a.ana.OnFailure = func(token uint64, err error) {
			a.post(func() { a.onScan(ScanResult{Rev: token, Errors: []Issue{{Message: err.Error()}}}) })
		}
	}
	rev := a.accepted
	base := ""
	if a.base != nil {
		base = a.base.BaseDir
	}
	step := 1
	if a.model != nil && a.model.Duration > 1200 {
		step = int(math.Ceil(a.model.Duration / 1200))
	}
	a.scan = scanState{Rev: rev, Busy: true}
	a.ana.Scan(LoadRequest{Token: rev, Scene: a.eff, CacheDir: a.env.Cache, BaseDir: base}, step)
	a.logf("scan rev=%d step=%d", rev, step)
}

func (a *App) onScan(r ScanResult) {
	if r.Rev != a.scan.Rev {
		return
	}
	a.scan.Busy = false
	a.scan.At = time.Now()
	if !r.OK {
		msg := "求值失败"
		if len(r.Errors) > 0 {
			msg = r.Errors[0].Message
		}
		a.scan.ErrText = msg
		return
	}
	a.scan.Res = &r
	a.scan.ErrText = ""
	a.logf("scan done rev=%d samples=%d %.0fms", r.Rev, len(r.Samples), r.Ms)
}

// scanAt：不晚于 tick 的最近采样。
func (a *App) scanAt(t float64) *ScanSample {
	r := a.scan.Res
	if r == nil || len(r.Samples) == 0 || a.scan.Rev != a.accepted {
		return nil
	}
	i := sort.Search(len(r.Samples), func(i int) bool { return r.Samples[i].T > t }) - 1
	if i < 0 {
		i = 0
	}
	return &r.Samples[i]
}

func (a *App) scanPeak() (int, float64) {
	r := a.scan.Res
	best, at := 0, 0.0
	if r == nil {
		return 0, 0
	}
	for _, s := range r.Samples {
		if s.P > best {
			best, at = s.P, s.T
		}
	}
	return best, at
}

// fxSamples：仓库里真实的分层 / 粒子样例（只列有 x-layers 或发射器的场景，以及效果脚本）。
func (a *App) fxSamples() []card {
	if a.fx.scanned {
		return a.fx.samples
	}
	a.fx.scanned = true
	root := a.env.Root
	var out []card
	for _, dir := range []string{"examples/layers", "fixtures/core"} {
		ents, _ := os.ReadDir(filepath.Join(root, dir))
		for _, e := range ents {
			if e.IsDir() || !strings.HasSuffix(e.Name(), ".json") || strings.HasSuffix(e.Name(), ".fx.json") {
				continue
			}
			p := filepath.Join(root, dir, e.Name())
			b, err := os.ReadFile(p)
			if err != nil || len(b) > 4<<20 {
				continue
			}
			var s struct {
				Duration *float64         `json:"durationTicks"`
				Layers   []map[string]any `json:"x-layers"`
				Emitters []any            `json:"emitters"`
			}
			if json.Unmarshal(b, &s) != nil || s.Duration == nil || (len(s.Layers) == 0 && len(s.Emitters) == 0) {
				continue
			}
			kinds := map[string]bool{}
			for _, l := range s.Layers {
				if k, _ := l["kind"].(string); k != "" {
					kinds[k] = true
				}
			}
			var ks []string
			for k := range kinds {
				ks = append(ks, k)
			}
			sort.Strings(ks)
			note := fmt.Sprintf("%d 层", len(s.Layers))
			if len(ks) > 0 {
				note += "（" + strings.Join(ks, "、") + "）"
			}
			note += fmt.Sprintf(" · %d 发射器 · %s tick", len(s.Emitters), fmtNum(*s.Duration))
			out = append(out, card{Path: p, Title: strings.TrimSuffix(e.Name(), ".json"), Kind: SrcScene, Note: dir + " · " + note})
		}
	}
	ents, _ := os.ReadDir(filepath.Join(root, "examples/effects"))
	for _, e := range ents {
		if strings.HasSuffix(e.Name(), ".ts") && !strings.HasPrefix(e.Name(), "_") {
			out = append(out, card{Path: filepath.Join(root, "examples/effects", e.Name()), Title: strings.TrimSuffix(e.Name(), ".ts"), Kind: SrcScript, Note: "examples/effects · TS 效果脚本"})
		}
	}
	a.fx.samples = out
	return out
}

func (a *App) fxView(c *ui.Context) {
	ui.Row(c).Grow(1).Gap(1).Background(cEdge).AlignItems(ui.Stretch).MinHeight(0).Children(func() {
		a.fxLeft(c)
		ui.Column(c).Grow(1).Gap(1).MinWidth(0).Background(cEdge).Children(func() {
			a.viewportSection(c)
			a.fxTimeline(c)
		})
		a.fxRight(c)
	})
}

type fxItem struct {
	Key   string
	Node  *Node
	Kind  string
	Note  string
	Start float64
	End   float64
	Loop  bool
	Off   bool
	Index int
}

func (it fxItem) Name() string {
	if strings.HasPrefix(it.Key, "e#") {
		return "发射器 " + it.Key[2:]
	}
	return it.Key[2:]
}

// fxItems：分层与发射器，含时间线区间。
func (a *App) fxItems() []fxItem {
	if a.model == nil || a.effRoot == nil {
		return nil
	}
	dur := a.model.Duration
	reports := map[string]LayerReport{}
	for _, r := range a.layerReports {
		reports[r.ID] = r
	}
	var out []fxItem
	for i, l := range a.effRoot.Get("x-layers").Items() {
		key, _ := objKeyFor("l", a.effRoot.Get("x-layers"), i)
		id := l.Get("id").S()
		if id == "" {
			id = fmt.Sprintf("%s-%d", l.Get("kind").S(), i)
		}
		it := fxItem{Key: key, Node: a.model.ByKey[key], Kind: l.Get("kind").S(), Index: i}
		it.Start, _ = l.Get("startTick").F()
		ts, ok := l.Get("timeScale").F()
		if !ok || ts <= 0 {
			ts = 1
		}
		it.End = dur
		if rep, ok := reports[id]; ok && rep.Stats.DurationTicks > 0 {
			it.End = it.Start + rep.Stats.DurationTicks/ts
		}
		if lt, ok := l.Get("loopTicks").F(); ok && lt > 0 {
			it.Loop, it.End = true, dur
		}
		if e, ok := l.Get("endTick").F(); ok {
			it.End = math.Min(it.End, e)
		}
		it.End = math.Min(it.End, dur)
		if v := l.Get("enabled"); v != nil && v.Kind == JBool && !v.Bool {
			it.Off = true
		}
		parts := []string{it.Kind}
		if ts != 1 {
			parts = append(parts, fmt.Sprintf("%s× 慢放", fmtNum(math.Round(1/ts*100)/100)))
		}
		if it.Loop {
			parts = append(parts, "循环")
		}
		it.Note = strings.Join(parts, " · ")
		out = append(out, it)
	}
	for i, e := range a.effRoot.Get("emitters").Items() {
		key, _ := objKeyFor("e", a.effRoot.Get("emitters"), i)
		it := fxItem{Key: key, Node: a.model.ByKey[key], Kind: "粒子", Index: i}
		it.Start, _ = e.Get("start").F()
		it.End, _ = e.Get("end").F()
		cnt, _ := e.Get("count").F()
		life, _ := e.Get("lifetime").F()
		it.Note = fmt.Sprintf("%s · %s/tick · 寿命 %s", e.Get("kind").S(), fmtNum(cnt), fmtNum(life))
		if att := e.Get("attach").S(); att != "" {
			it.Note += " · 挂 " + att
		}
		out = append(out, it)
	}
	return out
}

func (a *App) fxLeft(c *ui.Context) {
	ui.Column(c).Width(260).Background(cPanel).MinHeight(0).Children(func() {
		ui.Row(c).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			for i, name := range []string{"图层", "样例"} {
				i := i
				t := ui.ButtonBase(c.Key("fxl" + name)).Label("特效 " + name).FocusRing(false)
				if t.Clicked() {
					a.fx.leftTab = i
				}
				t.Children(func() { tabLabel(c, name, a.fx.leftTab == i) })
			}
		})
		ui.Scroll(c).Grow(1).Children(func() {
			ui.Column(c).Children(func() {
				if a.fx.leftTab == 1 {
					a.fxSampleList(c)
					return
				}
				items := a.fxItems()
				title := ""
				if a.model != nil && a.model.Root != nil {
					title = strings.TrimPrefix(a.model.Root.Label, "场景 · ")
				}
				ui.Row(c).Padding(6, 10).Children(func() {
					monoTxt(c, title, cMuted).Grow(1).Ellipsis("…")
					if a.model != nil {
						monoTxt(c, fmtNum(a.model.Duration)+" tick", cDim)
					}
				})
				if len(items) == 0 {
					a.emptyHint(c, "当前作品没有 x-layers 分层轨道或粒子发射器。到「样例」里打开一个真实分层样例，例如 ensemble（六层 + 两个发射器）。")
				}
				for _, it := range items {
					a.fxRow(c, it)
				}
			})
		})
	})
}

func (a *App) fxRow(c *ui.Context, it fxItem) {
	row := ui.Row(c.Key("fx:"+it.Key)).Padding(5, 10).Gap(8).Label("图层项 " + it.Key)
	sel := a.sel == it.Key
	if sel {
		row.Background(cSel)
	} else if row.Hovered() {
		row.Background(ui.Hex("#2a2b30"))
	}
	if row.Clicked() {
		a.Select(it.Key)
	}
	ch := 0
	if a.showChg && it.Node != nil {
		ch = changeFor(a.changes, it.Node)
	}
	row.Children(func() {
		ic, col := icLayer, ui.Hex("#7fd6e8")
		if it.Kind == "粒子" {
			ic, col = icSpark, ui.Hex("#c79af0")
		}
		icon(c, ic, 12, col)
		ui.Column(c).Grow(1).MinWidth(0).Children(func() {
			name := it.Name()
			tc := ui.Hex("#d4d6db")
			if it.Off {
				tc = cDim
				name += "（已停用）"
			}
			ui.Text(c, name).Font(mono).FontSize(12).TextColor(tc).SingleLine().Ellipsis("…")
			ui.Text(c, it.Note).FontSize(11).TextColor(cDim).SingleLine().Ellipsis("…")
		})
		if ch == 2 {
			badge(c, "NEW", ui.Hex("#2f6a52"), cGreenTxt)
		} else if ch == 1 {
			badge(c, "改", ui.Hex("#7a5a22"), cAmberTxt)
		}
		if it.Node != nil && a.hasEditUnder(it.Node) {
			badge(c, "未存", ui.Hex("#2f4b74"), ui.Hex("#a9c6f5"))
		}
	})
}

func (a *App) fxSampleList(c *ui.Context) {
	ui.Text(c, "仓库里的真实样例。打开会替换当前作品（有未保存修改时会先提示）。").FontSize(11).TextColor(cDim).Wrap().Padding(6, 10)
	for _, s := range a.fxSamples() {
		s := s
		row := ui.Column(c.Key("smp:"+s.Path)).Padding(5, 10).Gap(1).Label("打开样例 " + s.Title)
		cur := a.doc != nil && a.doc.Path == s.Path
		if cur {
			row.Background(cSelSoft)
		} else if row.Hovered() {
			row.Background(ui.Hex("#2a2b30"))
		}
		if row.Clicked() && !cur {
			if a.guardUnsaved("打开样例「" + s.Title + "」") {
				a.Open(s.Path)
				a.fx.leftTab = 0
			}
		}
		row.Children(func() {
			ui.Text(c, s.Title).Font(mono).FontSize(12).TextColor(cText)
			ui.Text(c, s.Note).FontSize(11).TextColor(cDim).Wrap()
		})
	}
}

// ---- 图层时间线 ----

func (a *App) fxTimeline(c *ui.Context) {
	items := a.fxItems()
	ui.Column(c).Height(250).Background(cPanel).Children(func() {
		ui.Row(c).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			tabLabel(c, "图层时间线", true)
			ui.Spacer(c)
			ui.Row(c).Gap(2).Padding(0, 6).Children(func() {
				muted(c, "慢放").Margin(0, 4, 0, 0)
				for _, r := range []float64{1, 0.5, 0.2} {
					r := r
					lbl := fmtNum(r) + "×"
					b := ui.ButtonBase(c.Key("rate"+lbl)).Height(20).Padding(0, 8).Radius(3).Label("播放速度 " + lbl).FocusRing(false)
					if a.rate() == r {
						b.Background(cSel)
					} else if b.Hovered() {
						b.Background(cHover)
					}
					if b.Clicked() {
						a.SetRate(r)
					}
					b.Children(func() { monoTxt(c, lbl, cText) })
				}
			})
			a.transport(c)
		})
		ui.Row(c).Height(32).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			ui.Row(c).Width(200).Padding(0, 8).BorderEndWidth(1).BorderColor(cLine).Children(func() {
				muted(c, "可见粒子（实测）")
			})
			ruler := ui.Box(c).Grow(1).FillHeight().Background(ui.Hex("#202125"))
			a.scrubInput(ruler)
			ruler.Draw(func(p *ui.Painter, r ui.Rect) {
				a.drawRuler(p, r)
				a.drawSpark(p, ui.Rect{X: r.X, Y: r.Y + 18, W: r.W, H: 13}, -1, cBlue.Alpha(0.5))
			})
		})
		ui.Scroll(c).Grow(1).Children(func() {
			ui.Row(c).AlignItems(ui.Stretch).Children(func() {
				ui.Column(c).Width(200).BorderEndWidth(1).BorderColor(cLine).Children(func() {
					for _, it := range items {
						it := it
						row := ui.Row(c.Key("fxt:"+it.Key)).Height(26).Padding(0, 8).Gap(6).BorderWidth(0, 0, 1, 0).BorderColor(cRowLine)
						if a.sel == it.Key {
							row.Background(cSelSoft)
						}
						if row.Clicked() {
							a.Select(it.Key)
						}
						row.Children(func() {
							monoTxt(c, it.Name(), cText).Grow(1).Ellipsis("…")
							monoTxt(c, fmt.Sprintf("%s–%s", fmtNum(math.Round(it.Start)), fmtNum(math.Round(it.End))), cDim)
						})
					}
				})
				lanes := ui.Box(c).Grow(1).Height(float32(len(items) * 26)).Label("图层时间线轨道")
				lanes.HandleInput(func(ev ui.InputEvent) bool { return a.fxLaneInput(ev, items) })
				lanes.Draw(func(p *ui.Painter, r ui.Rect) { a.drawFxLanes(p, r, items) })
			})
		})
	})
}

func (a *App) rate() float64 {
	if a.playRate <= 0 {
		return 1
	}
	return a.playRate
}

func (a *App) SetRate(r float64) {
	a.playRate = r
	if a.playing {
		a.playFrom, a.playT0 = a.tick, time.Now()
	}
	a.logf("play rate %s", fmtNum(r))
}

// drawSpark：粒子数随时间的曲线；emitter ≥ 0 时只画该发射器。
func (a *App) drawSpark(p *ui.Painter, r ui.Rect, emitter int, col ui.Color) {
	res := a.scan.Res
	if res == nil || a.scan.Rev != a.accepted || len(res.Samples) < 2 {
		return
	}
	get := func(s ScanSample) int {
		if emitter < 0 {
			return s.P
		}
		if emitter < len(s.PE) {
			return s.PE[emitter]
		}
		return 0
	}
	peak := 1
	for _, s := range res.Samples {
		peak = max(peak, get(s))
	}
	var path ui.Path
	path.MoveTo(a.tickToX(res.Samples[0].T, r), r.Y+r.H)
	for _, s := range res.Samples {
		path.LineTo(a.tickToX(s.T, r), r.Y+r.H-float32(get(s))/float32(peak)*r.H)
	}
	path.LineTo(a.tickToX(res.Samples[len(res.Samples)-1].T, r), r.Y+r.H)
	path.Close()
	p.FillPath(&path, col)
}

func (a *App) drawFxLanes(p *ui.Painter, r ui.Rect, items []fxItem) {
	a.fx.laneR = r
	a.ed.laneW = r.W
	if a.model == nil {
		return
	}
	d := a.model.Duration
	step := 20.0
	for step*float64(r.W-12)/math.Max(d, 1) < 40 {
		step *= 2
	}
	for t := 0.0; t <= d; t += step {
		x := a.tickToX(t, r)
		p.Line(x, r.Y, x, r.Y+r.H, 1, ui.RGBA(255, 255, 255, 0.045))
	}
	for i, it := range items {
		y := r.Y + float32(i*26)
		if a.sel == it.Key {
			p.Fill(ui.Rect{X: r.X, Y: y, W: r.W, H: 26}, ui.RGBA(79, 143, 232, 0.08), 0)
		}
		p.Line(r.X, y+25.5, r.X+r.W, y+25.5, 1, cRowLine)
		s, e := it.Start, it.End
		if a.fx.dragKey == it.Key && a.fx.moved {
			s, e = s+a.fx.dragDT, e+a.fx.dragDT
		}
		x0, x1 := a.tickToX(s, r), a.tickToX(e, r)
		col := ui.Hex("#5b8fe0")
		if it.Kind == "粒子" {
			col = ui.Hex("#a77fe0")
		}
		if it.Off {
			col = ui.Hex("#4a4c52")
		}
		bar := ui.Rect{X: x0, Y: y + 6, W: math32Max(x1-x0, 3), H: 14}
		p.Fill(bar, col.Alpha(0.75), 3)
		if it.Loop {
			p.Text(bar.X+4, bar.Y, "↻ 循环", 10, ui.Hex("#ffffff"))
		}
		if it.Kind == "粒子" {
			a.drawSpark(p, ui.Rect{X: r.X, Y: bar.Y + 1, W: r.W, H: bar.H - 2}, it.Index, ui.RGBA(255, 255, 255, 0.35))
		}
		if a.sel == it.Key {
			p.Stroke(bar, ui.Hex("#ffffff"), 3, 1.2)
		}
		if a.showChg && it.Node != nil && changeFor(a.changes, it.Node) > 0 {
			p.Fill(ui.Rect{X: bar.X, Y: y + 21, W: bar.W, H: 2}, cAmber, 1)
		}
	}
	a.drawPlayRange(p, r)
	x := a.tickToX(a.tick, r)
	p.Line(x, r.Y, x, r.Y+r.H, 1, cBlue)
}

func math32Max(a, b float32) float32 {
	if a > b {
		return a
	}
	return b
}

func (a *App) fxLaneInput(ev ui.InputEvent, items []fxItem) bool {
	local := ui.Rect{W: a.fx.laneR.W, H: a.fx.laneR.H}
	if local.W <= 12 {
		return false
	}
	switch ev.Kind {
	case ui.InputPointerDown:
		if ev.Button != 0 {
			return false
		}
		i := int(ev.Y / 26)
		if i >= 0 && i < len(items) {
			it := items[i]
			x0, x1 := a.tickToX(it.Start, local), a.tickToX(it.End, local)
			if ev.X >= x0-3 && ev.X <= math32Max(x1, x0+3)+3 {
				a.Select(it.Key)
				a.fx.dragKey, a.fx.dragFrom, a.fx.dragDT, a.fx.dragX0, a.fx.moved = it.Key, it.Start, 0, ev.X, false
				return true
			}
		}
		a.ed.scrubbing = true
		a.SetTick(math.Round(a.xToTick(ev.X, local)))
		return true
	case ui.InputPointerMove:
		if ev.Button < 0 {
			return false
		}
		if a.fx.dragKey != "" {
			if math.Abs(float64(ev.X-a.fx.dragX0)) > 3 {
				a.fx.moved = true
			}
			if a.fx.moved {
				per := a.model.Duration / math.Max(1, float64(local.W-12))
				a.fx.dragDT = math.Round(float64(ev.X-a.fx.dragX0) * per)
			}
			return true
		}
		if a.ed.scrubbing {
			a.SetTick(math.Round(a.xToTick(ev.X, local)))
			return true
		}
	case ui.InputPointerUp:
		if a.fx.dragKey != "" && a.fx.moved && a.fx.dragDT != 0 {
			for _, it := range items {
				if it.Key == a.fx.dragKey {
					a.ShiftFxItem(it, a.fx.dragDT)
				}
			}
		}
		a.fx.dragKey, a.fx.moved, a.ed.scrubbing = "", false, false
		return true
	}
	return false
}

// ShiftFxItem 把分层的 startTick（或发射器的 start/end 区间）平移 dt tick。
func (a *App) ShiftFxItem(it fxItem, dt float64) {
	if it.Node == nil {
		return
	}
	dur := a.model.Duration
	if it.Kind == "粒子" {
		e := a.effRoot.At(it.Node.Ptr)
		s, _ := e.Get("start").F()
		en, _ := e.Get("end").F()
		dt = math.Max(-s, math.Min(dur-en, dt))
		if dt == 0 {
			return
		}
		a.setFields(it.Node.Ptr, map[string]any{"start": s + dt, "end": en + dt}, "发射区间")
		a.logf("shift emitter %s by %s", it.Key, fmtNum(dt))
		return
	}
	ns := math.Max(0, math.Min(dur-1, it.Start+dt))
	a.setFields(it.Node.Ptr, map[string]any{"startTick": ns}, "起始 tick")
	a.logf("shift layer %s startTick %s → %s", it.Key, fmtNum(it.Start), fmtNum(ns))
}

// setFields 修改对象的若干字段：磁盘版本里已有的字段逐个改；有字段不存在时整体替换该对象（取含本地修改的当前值）。
func (a *App) setFields(objPtr string, vals map[string]any, label string) {
	if a.base == nil {
		return
	}
	whole := false
	for k := range vals {
		if a.base.Root.At(objPtr+"/"+escapeSeg(k)) == nil {
			whole = true
		}
	}
	if !whole {
		for k, v := range vals {
			a.SetEdit(objPtr+"/"+escapeSeg(k), v, label)
		}
		return
	}
	cur, _ := a.effRoot.At(objPtr).ToAny().(map[string]any)
	if cur == nil {
		return
	}
	for k, v := range vals {
		cur[k] = v
	}
	a.SetEdit(objPtr, cur, label)
}

// ---- 右侧 ----

func (a *App) fxRight(c *ui.Context) {
	ui.Column(c).Width(320).Background(cPanel).MinHeight(0).Children(func() {
		ui.Row(c).Height(26).Padding(0, 10).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			ui.Text(c, "图层属性").FontSize(12).Bold().TextColor(cBright)
		})
		ui.Scroll(c).Grow(1).Children(func() {
			ui.Column(c).Children(func() {
				n := (*Node)(nil)
				if a.model != nil {
					n = a.model.ByKey[a.sel]
				}
				if n != nil && (n.Kind == KLayer || n.Kind == KEmitter) {
					a.fxRuntime(c, n)
					a.objectProps(c)
				} else {
					a.emptyHint(c, "在左侧选一个分层轨道或粒子发射器：这里显示它的参数（可直接修改，⌘S 写回）与实测运行数据。拖动时间线上的条可整体平移起点。")
				}
				a.fxPerf(c)
				open := a.secState("fx-deliver", true)
				section(c, "交付", open, nil)
				if *open {
					ui.Text(c, "交付预检会用 studio-fx 逐项列出资源包 / Paper 能否还原每个特性，降级必须逐项确认。").FontSize(11).TextColor(cDim).Wrap().Padding(4, 10)
					ui.Row(c).Padding(0, 10).Margin(0, 0, 8, 0).Children(func() {
						if flatBtn(c.Key("fx-to-deliver"), "去交付预检", false).Clicked() {
							a.SwitchWorkspace(WsDeliver)
						}
					})
				}
			})
		})
	})
}

func (a *App) fxRuntime(c *ui.Context, n *Node) {
	open := a.secState("fx-run", true)
	section(c, "运行（实测）", open, nil)
	if !*open {
		return
	}
	if n.Kind == KEmitter {
		idx := -1
		for i := range a.effRoot.Get("emitters").Items() {
			if k, _ := objKeyFor("e", a.effRoot.Get("emitters"), i); k == n.Key {
				idx = i
			}
		}
		if s := a.scanAt(math.Round(a.tick)); s != nil && idx >= 0 {
			cur := 0
			if idx < len(s.PE) {
				cur = s.PE[idx]
			}
			peak, at := 0, 0.0
			for _, x := range a.scan.Res.Samples {
				if idx < len(x.PE) && x.PE[idx] > peak {
					peak, at = x.PE[idx], x.T
				}
			}
			roView(c, "当前粒子", fmt.Sprintf("%d（tick %s）", cur, fmtNum(s.T)))
			roView(c, "峰值", fmt.Sprintf("%d（tick %s）", peak, fmtNum(at)))
		} else {
			a.scanHint(c)
		}
		return
	}
	id := strings.TrimPrefix(n.Key, "l:")
	for _, r := range a.layerReports {
		if r.ID != id {
			continue
		}
		roView(c, "类型", r.Kind)
		roView(c, "层内时长", fmt.Sprintf("%s tick · timeScale %s", fmtNum(r.Stats.DurationTicks), fmtNum(r.TimeScale)))
		if r.Stats.Entities > 0 {
			roView(c, "实体", fmt.Sprint(r.Stats.Entities))
		}
		for i, f := range r.Fidelity {
			if i >= 4 {
				break
			}
			ui.Text(c, "· "+f).FontSize(11).TextColor(cDim).Wrap().Padding(1, 10)
		}
		return
	}
	a.emptyHint(c, "渲染端没有这一层的报告（可能已停用或载入失败，见「交付」工作区的诊断）。")
}

func (a *App) scanHint(c *ui.Context) {
	switch {
	case a.scan.ErrText != "":
		ui.Text(c, "逐 tick 求值失败："+a.scan.ErrText).FontSize(11).TextColor(cRedTxt).Wrap().Padding(4, 10)
	case a.scan.Busy || a.scan.Rev != a.accepted:
		ui.Text(c, "正在逐 tick 求值…").FontSize(11).TextColor(cDim).Padding(4, 10)
	}
}

func (a *App) fxPerf(c *ui.Context) {
	open := a.secState("fx-perf", true)
	section(c, "性能 · 可见粒子", open, nil)
	if !*open {
		return
	}
	peak, at := a.scanPeak()
	if a.scan.Res == nil || a.scan.Rev != a.accepted {
		a.scanHint(c)
		return
	}
	chart := ui.Box(c).Height(90).Margin(6, 10).Background(ui.Hex("#1e1f23")).Radius(3).Label("粒子数曲线")
	chart.Draw(func(p *ui.Painter, r ui.Rect) {
		inner := ui.Rect{X: r.X - 6 + 4, Y: r.Y + 6, W: r.W + 12 - 8, H: r.H - 12}
		a.drawSpark(p, inner, -1, cBlue.Alpha(0.55))
		x := a.tickToX(a.tick, inner)
		p.Line(x, r.Y, x, r.Y+r.H, 1, cBlue)
	})
	cur := 0
	if s := a.scanAt(math.Round(a.tick)); s != nil {
		cur = s.P
	}
	roView(c, "当前", fmt.Sprintf("%d", cur))
	roView(c, "峰值", fmt.Sprintf("%d（tick %s）", peak, fmtNum(at)))
	ui.Text(c, "studio-core 逐 tick 实测的可见粒子数；core 对估算峰值的上限为 200000（docs/scene.md §7）。").FontSize(11).TextColor(cDim).Wrap().Padding(2, 10)
}

// emitterMarks：特效工作区在视口里标出未挂点发射器的位置与半径（选中项高亮）。
func (a *App) drawEmitterMarks(p *ui.Painter, r ui.Rect) {
	if a.ws != WsFx || a.effRoot == nil {
		return
	}
	arr := a.effRoot.Get("emitters")
	for i, e := range arr.Items() {
		if e.Get("attach").S() != "" {
			continue
		}
		pos, ok := e.Get("position").Vec()
		if !ok || len(pos) != 3 {
			continue
		}
		off := V3{}
		if mo := e.Get("motion"); mo.Len() > 0 {
			for ci := 0; ci < 3; ci++ {
				off[ci] = evalChan(mo.Items(), channel{Field: "offset", Comp: ci}, a.tick)
			}
		}
		c := V3{pos[0], pos[1], pos[2]}.Add(off)
		key, _ := objKeyFor("e", arr, i)
		sel := a.sel == key
		x, y, ok := a.projectToView(c, r)
		if !ok {
			continue
		}
		col := ui.Hex("#c79af0")
		if sel {
			col = ui.Hex("#ffffff")
			if rad, ok := e.Get("radius").F(); ok && rad > 0 {
				ax := V3{0, 1, 0}
				if v, ok := e.Get("axis").Vec(); ok && len(v) == 3 {
					ax = V3{v[0], v[1], v[2]}.Norm()
				}
				u := ax.Cross(V3{1, 0, 0})
				if u.Len() < 1e-3 {
					u = ax.Cross(V3{0, 0, 1})
				}
				u = u.Norm()
				w := ax.Cross(u).Norm()
				var path ui.Path
				for k := 0; k <= 48; k++ {
					th := float64(k) / 48 * 2 * math.Pi
					pt := c.Add(u.Mul(rad * math.Cos(th))).Add(w.Mul(rad * math.Sin(th)))
					px, py, ok := a.projectToView(pt, r)
					if !ok {
						continue
					}
					if k == 0 {
						path.MoveTo(px, py)
					} else {
						path.LineTo(px, py)
					}
				}
				p.StrokePath(&path, 1.2, cBlue.Alpha(0.8))
			}
		}
		p.Line(x-5, y, x+5, y, 1.5, col)
		p.Line(x, y-5, x, y+5, 1.5, col)
	}
}
