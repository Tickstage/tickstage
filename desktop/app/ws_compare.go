package main

// 候选评审工作区：选两份真实作品（当前作品的磁盘版本 / 含未保存修改的版本 / 项目变体 / 最近与样例 / 任意文件），
// 各用一个独立的 viewd 渲染，同一 tick、同一相机并排看；右侧比较参数、实体数与逐对象字段差异。
// 只读：不写回任何文件；「在编辑器中打开」受未保存修改保护。

import (
	"fmt"
	"math"
	"sort"
	"strings"
	"time"

	"github.com/egoist/mygo"
	"github.com/egoist/mygo/ui"
)

type cmpCand struct {
	Doc   Doc
	Title string
	Note  string
	Local bool // 当前作品含未保存修改的版本
}

func (cd cmpCand) id() string {
	if cd.Local {
		return "local:" + cd.Doc.Path
	}
	return cd.Doc.Path + "#" + cd.Doc.Variant
}

type cmpSide struct {
	cand     cmpCand
	vd       *Viewd
	source   *LoadRequest
	token    uint64
	reading  bool
	loaded   bool
	err      string
	raw      []byte
	root     *JNode
	model    *Model
	base     string
	bmp      *ui.Bitmap
	fTick    float64
	sceneCam *CamPose
	reqKey   string
	ms       float64
}

type compareState struct {
	panels  bool // 候选列表与差异侧栏；默认收起，先看画面
	sides   [2]*cmpSide
	tick    float64
	playing bool
	lastNow time.Time
	camFree bool
	orbit   Orbit
	hasOrb  bool
	drag    bool
	lx, ly  float32
	vpW     int
	vpH     int
	tab     int
	extra   []cmpCand
	diff    *ChangeSet
	diffKey string
	laneW   float32
	scrub   bool
}

var sideNames = [2]string{"A", "B"}

// ---- 候选 ----

func (a *App) compareCands() []cmpCand {
	var out []cmpCand
	seen := map[string]bool{}
	add := func(cd cmpCand) {
		if !seen[cd.id()] {
			seen[cd.id()] = true
			out = append(out, cd)
		}
	}
	if d := a.doc; d != nil {
		cur := *d
		add(cmpCand{Doc: cur, Title: d.Title + "（磁盘版本）", Note: "当前作品" + variantNote(cur)})
		if len(a.edits) > 0 && a.eff != nil {
			add(cmpCand{Doc: cur, Title: d.Title + "（含未保存修改）", Note: fmt.Sprintf("当前作品 + %d 项本地修改", len(a.edits)), Local: true})
		}
		for _, v := range d.Variants {
			if v == d.Variant {
				continue
			}
			vd := cur
			vd.Variant = v
			add(cmpCand{Doc: vd, Title: d.Title + " · " + v, Note: "项目变体"})
		}
	}
	for _, cd := range a.cb2.extra {
		add(cd)
	}
	for _, cd := range a.cards() {
		d, err := detectDoc(cd.Path)
		if err != nil {
			continue
		}
		add(cmpCand{Doc: *d, Title: cd.Title, Note: cd.Note})
	}
	return out
}

func variantNote(d Doc) string {
	if d.Variant != "" {
		return " · 变体 " + d.Variant
	}
	return ""
}

func (a *App) compareEnter() {
	if a.doc != nil && a.model != nil {
		a.cb2.tick = a.tick // 从作品进入时对照同一时刻
	}
	if a.cb2.sides[0] != nil || a.cb2.sides[1] != nil {
		a.compareFrames()
		return
	}
	cs := a.compareCands()
	if len(cs) == 0 {
		return
	}
	a.SetCompareSide(0, cs[0])
	if len(cs) > 1 {
		a.SetCompareSide(1, cs[1])
	}
}

// SetCompareSide 把一份候选放到 A 或 B，后台读取（项目会合成、脚本会运行）后交给该侧的 viewd。
func (a *App) SetCompareSide(i int, cd cmpCand) {
	s := a.cb2.sides[i]
	if s == nil {
		s = &cmpSide{}
		s.vd = NewViewd(a.env.ViewdBin)
		s.vd.OnLoad = func(r LoadResult) { a.post(func() { a.onCompareLoad(s, r) }) }
		s.vd.OnFrame = func(r FrameResult) { a.post(func() { a.onCompareFrame(s, r) }) }
		s.vd.OnFailure = func(token uint64, err error) {
			a.post(func() {
				if token == s.token {
					s.err = "渲染器：" + err.Error()
				}
			})
		}
		a.cb2.sides[i] = s
	}
	s.cand, s.loaded, s.err, s.reqKey, s.root, s.model, s.raw = cd, false, "", "", nil, nil, nil
	s.token++
	s.reading, s.source = false, nil
	tok := s.token
	a.cb2.diff, a.cb2.diffKey = nil, ""
	a.logf("compare %s ← %s", sideNames[i], cd.id())
	if cd.Local {
		raw := append([]byte(nil), a.eff...)
		base := ""
		if a.base != nil {
			base = a.base.BaseDir
		}
		a.compareLoadRaw(s, tok, raw, base)
		return
	}
	s.reading = true
	d, env := cd.Doc, a.env
	go func() {
		res := readSnapshot(d, env)
		a.post(func() {
			if tok != s.token {
				return
			}
			s.reading = false
			if res.problem != nil {
				s.err = res.problem.Message
				if res.problem.Hint != "" {
					s.err += "（" + res.problem.Hint + "）"
				}
				return
			}
			a.compareLoadRaw(s, tok, res.snap.Raw, res.snap.BaseDir)
		})
	}()
}

func (a *App) compareLoadRaw(s *cmpSide, tok uint64, raw []byte, base string) {
	root, err := ParseJSON(raw)
	if err != nil {
		s.err = err.Error()
		return
	}
	s.raw, s.root, s.model, s.base = raw, root, BuildModel(root), base
	s.source = &LoadRequest{Token: tok, Scene: raw, CacheDir: a.env.Cache, BaseDir: base}
	s.vd.Load(*s.source)
}

func (a *App) onCompareLoad(s *cmpSide, r LoadResult) {
	if r.Token != s.token {
		return
	}
	if !r.OK {
		msg := "载入失败"
		if len(r.Errors) > 0 {
			msg += "：" + r.Errors[0].Message
		}
		s.err = msg
		return
	}
	s.loaded = true
	a.compareFrames()
}

func (a *App) onCompareFrame(s *cmpSide, r FrameResult) {
	if r.Rev != s.token {
		s.reqKey = ""
		a.compareFrames()
		return
	}
	if !r.OK {
		if len(r.Errors) > 0 {
			s.err = "出帧失败：" + r.Errors[0].Message
		}
		return
	}
	if s.bmp == nil {
		s.bmp = ui.NewBitmap(r.Img)
	} else {
		s.bmp.Update(r.Img)
	}
	s.fTick, s.ms = r.Tick, r.Ms
	sc := r.SceneCam
	s.sceneCam = &sc
	if !a.cb2.hasOrb {
		a.cb2.orbit, a.cb2.hasOrb = OrbitFrom(sc), true
	}
}

// compareFrames 两侧按同一 tick、同一相机请求帧（作品机位时各用 A 的机位，保证构图一致）。
func (a *App) compareFrames() {
	w, h := a.cb2.vpW, a.cb2.vpH
	if w < 16 || h < 16 {
		w, h = 800, 450
	}
	var cam *CamPose
	if a.cb2.camFree && a.cb2.hasOrb {
		p := a.cb2.orbit.Pose()
		cam = &p
	} else if s := a.cb2.sides[0]; s != nil && s.sceneCam != nil && !a.cb2.camFree {
		cam = nil // 各自作品机位
	}
	for _, s := range a.cb2.sides {
		if s == nil || !s.loaded {
			continue
		}
		key := fmt.Sprintf("%d|%.3f|%v|%dx%d", s.token, a.cb2.tick, cam, w, h)
		if key == s.reqKey {
			continue
		}
		s.reqKey = key
		s.vd.RequestFrame(FrameRequest{Source: s.source, Tick: a.cb2.tick, Cam: cam, W: w, H: h})
	}
}

func (a *App) compareDur() float64 {
	d := 0.0
	for _, s := range a.cb2.sides {
		if s != nil && s.model != nil {
			d = math.Max(d, s.model.Duration)
		}
	}
	return d
}

func (a *App) CompareSeek(t float64) {
	a.cb2.tick = math.Max(0, math.Min(a.compareDur(), t))
	a.compareFrames()
}

func (a *App) compareAdvance(now time.Time) {
	if !a.cb2.playing {
		a.cb2.lastNow = time.Time{}
		return
	}
	if !a.cb2.lastNow.IsZero() {
		a.cb2.tick += now.Sub(a.cb2.lastNow).Seconds() * 20
		if d := a.compareDur(); a.cb2.tick > d {
			a.cb2.tick = 0
		}
	}
	a.cb2.lastNow = now
	a.compareFrames()
}

func (a *App) closeCompare() {
	for _, s := range a.cb2.sides {
		if s != nil && s.vd != nil {
			s.vd.Close()
		}
	}
}

// ---- 差异 ----

func (a *App) compareDiff() *ChangeSet {
	A, B := a.cb2.sides[0], a.cb2.sides[1]
	if A == nil || B == nil || A.root == nil || B.root == nil {
		return nil
	}
	key := fmt.Sprintf("%d/%d", A.token, B.token)
	if key != a.cb2.diffKey {
		a.cb2.diff, a.cb2.diffKey = diffSnapshots(A.root, B.root, A.raw), key
	}
	return a.cb2.diff
}

// ---- 界面 ----

func (a *App) compareView(c *ui.Context) {
	a.compareAdvance(c.Now())
	if a.cb2.playing {
		c.AnimationFrame()
	}
	ui.Row(c).Grow(1).Gap(1).Background(cEdge).AlignItems(ui.Stretch).MinHeight(0).Children(func() {
		if a.cb2.panels {
			a.compareLeft(c)
		}
		ui.Column(c).Grow(1).Gap(1).MinWidth(0).Background(cEdge).Children(func() {
			ui.Row(c).Grow(1).Gap(1).MinHeight(0).AlignItems(ui.Stretch).Children(func() {
				a.comparePane(c, 0)
				a.comparePane(c, 1)
			})
			a.compareTransport(c)
		})
		if a.cb2.panels {
			a.compareRight(c)
		}
	})
}

func (a *App) compareLeft(c *ui.Context) {
	ui.Column(c).Width(280).Background(cPanel).MinHeight(0).Children(func() {
		ui.Row(c).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() { tabLabel(c, "候选", true) })
		ui.Text(c, "选两份真实作品并排看。点 A / B 指定位置；只读，不写回任何文件。").FontSize(11).TextColor(cDim).Wrap().Padding(6, 10)
		ui.Scroll(c).Grow(1).Children(func() {
			ui.Column(c).Children(func() {
				for _, cd := range a.compareCands() {
					a.compareCandRow(c, cd)
				}
			})
		})
		ui.Column(c).Padding(8, 10).Gap(6).BorderWidth(1, 0, 0, 0).BorderColor(cLine).Children(func() {
			if flatBtn(c.Key("cmp-add"), "添加文件或项目…", false).Clicked() {
				go func() {
					paths, err := mygo.Dialog.Open(mygo.OpenDialogOptions{Parent: a.win, Title: "选择要比较的场景、脚本或项目文件夹"})
					if err != nil || len(paths) == 0 {
						return
					}
					a.post(func() {
						d, err := detectDoc(paths[0])
						if err != nil {
							a.notify(err.Error(), true)
							return
						}
						cd := cmpCand{Doc: *d, Title: d.Title, Note: d.Path}
						a.cb2.extra = append(a.cb2.extra, cd)
						a.SetCompareSide(1, cd)
					})
				}()
			}
			ui.Row(c).Gap(8).Children(func() {
				b := ui.ButtonBase(c.Key("cmp-cam")).Gap(6).Label("同一自由相机").FocusRing(false)
				if b.Clicked() {
					a.cb2.camFree = !a.cb2.camFree
					a.compareFrames()
				}
				b.Children(func() {
					box := ui.Box(c).Size(12, 12).Radius(2).Border(1, ui.Hex("#5d6068"))
					if a.cb2.camFree {
						box.Background(cBlue).BorderColor(cBlue)
					}
					ui.Text(c, "同一自由相机（拖动任一侧同时环绕）").FontSize(12).TextColor(cText)
				})
			})
			ui.Text(c, "关闭时两侧各用作品自身机位。").FontSize(11).TextColor(cDim)
		})
	})
}

func (a *App) compareCandRow(c *ui.Context, cd cmpCand) {
	ui.Row(c.Key("cc:"+cd.id())).Padding(5, 10).Gap(6).Children(func() {
		ui.Column(c).Grow(1).MinWidth(0).Children(func() {
			ui.Text(c, cd.Title).FontSize(12).TextColor(cText).SingleLine().Ellipsis("…")
			ui.Text(c, cd.Note).FontSize(11).TextColor(cDim).SingleLine().Ellipsis("…")
		})
		for i := range 2 {
			on := a.cb2.sides[i] != nil && a.cb2.sides[i].cand.id() == cd.id()
			b := ui.ButtonBase(c.Key(fmt.Sprint("cs", i))).Size(22, 20).Center().Radius(3).Border(1, cEdge).Label("设为 " + sideNames[i] + " " + cd.Title).FocusRing(false)
			if on {
				b.Background(cBlue).BorderColor(cBlue)
			} else if b.Hovered() {
				b.Background(cHover)
			}
			if b.Clicked() && !on {
				a.SetCompareSide(i, cd)
			}
			b.Children(func() {
				col := cMuted
				if on {
					col = ui.Hex("#ffffff")
				}
				ui.Text(c, sideNames[i]).FontSize(11).Bold().TextColor(col)
			})
		}
	})
}

func (a *App) comparePane(c *ui.Context, i int) {
	s := a.cb2.sides[i]
	ui.Column(c).Grow(1).Basis(0).MinWidth(0).Background(cPanel).Children(func() {
		ui.Row(c).Height(26).Padding(0, 10).Gap(8).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			ui.Text(c, sideNames[i]).FontSize(12).Bold().TextColor(cBright)
			title := "选择作品"
			if s != nil {
				title = s.cand.Title
			}
			// 标题即选择器：不打开侧栏也能换候选。
			pick := ui.ButtonBase(c.Key(fmt.Sprint("cmp-pick", i))).Gap(6).Grow(1).MinWidth(0).Label("选择 " + sideNames[i]).FocusRing(false)
			pick.Children(func() {
				ui.Text(c, title).FontSize(12).TextColor(cText).SingleLine().Ellipsis("…").Shrink(1).MinWidth(0)
				icon(c, icDown, 9, cMuted)
			})
			pick.Menu(func(m *ui.Menu) {
				for _, cd := range a.compareCands() {
					cur := s != nil && s.cand.id() == cd.id()
					if m.Item(cd.Title).Checked(cur).Chosen() && !cur {
						a.SetCompareSide(i, cd)
					}
				}
			})
		})
		vp := ui.Box(c).Grow(1).MinHeight(0).Background(ui.Hex("#141518")).Label("候选画面 " + sideNames[i])
		vp.HandleInput(func(ev ui.InputEvent) bool { return a.compareInput(ev) })
		vp.Draw(func(p *ui.Painter, r ui.Rect) {
			if i == 0 {
				sc := p.Scale()
				if sc <= 0 {
					sc = 1
				}
				w, h := int(r.W*sc), int(r.H*sc)
				if w != a.cb2.vpW || h != a.cb2.vpH {
					a.cb2.vpW, a.cb2.vpH = w, h
					a.compareFrames()
				}
			}
			if s != nil && s.bmp != nil {
				p.Image(s.bmp, r, ui.Contain)
			}
		})
		vp.Children(func() {
			ui.Column(c).Fill().Padding(10).Children(func() {
				msg := ""
				switch {
				case s == nil:
					msg = "在左侧点一份作品的 " + sideNames[i]
				case s.err != "":
					msg = s.err
				case s.reading:
					msg = "正在读取…"
				case !s.loaded:
					msg = "正在载入…"
				}
				if msg != "" {
					ui.Text(c, msg).FontSize(12).TextColor(cAmberTxt).Wrap().Background(ui.Hex("#1e1f23cc")).Padding(6, 10).Radius(3)
				}
				ui.Spacer(c)
				if pl := ""; a.cb2.panels && s != nil && s.root != nil {
					if pl = paramLine(s.root, s.raw); pl == "" {
						return
					}
					ui.Row(c).Gap(6).Children(func() {
						monoTxt(c, pl, cText).Background(ui.Hex("#1e1f23cc")).Padding(3, 8).Radius(3).Ellipsis("…")
					})
				}
			})
		})
		if s != nil && (s.cand.Doc.Path != "" && !s.cand.Local) {
			ui.Row(c).Height(28).Padding(0, 8).Gap(6).BorderWidth(1, 0, 0, 0).BorderColor(cLine).Children(func() {
				ui.Spacer(c)
				if flatBtn(c.Key("cmp-open"), "在编辑器中打开 "+sideNames[i], false).Clicked() {
					a.compareOpen(s.cand)
				}
			})
		}
	})
}

func paramLine(root *JNode, raw []byte) string {
	var parts []string
	for _, m := range root.At("/meta/params").Fields() {
		parts = append(parts, m.Key+" "+clip(strings.Trim(m.Val.Text(raw), `"`), 16))
		if len(parts) >= 4 {
			break
		}
	}
	return strings.Join(parts, " · ")
}

func (a *App) compareOpen(cd cmpCand) {
	cur := a.doc != nil && a.doc.Path == cd.Doc.Path
	if cur && cd.Doc.Variant == a.doc.Variant {
		a.SwitchWorkspace(WsLayout)
		return
	}
	if len(a.edits) > 0 {
		a.guardUnsaved("打开「" + cd.Title + "」")
		return
	}
	if cur {
		a.switchVariant(cd.Doc.Variant, a.doc.Shot)
		a.SwitchWorkspace(WsLayout)
		return
	}
	if a.Open(cd.Doc.Path) == nil && cd.Doc.Variant != "" {
		a.switchVariant(cd.Doc.Variant, a.doc.Shot)
	}
}

func (a *App) compareInput(ev ui.InputEvent) bool {
	if !a.cb2.hasOrb {
		return false
	}
	switch ev.Kind {
	case ui.InputPointerDown:
		// 直接拖任一侧：两侧切到同一自由相机一起环绕。
		a.cb2.drag, a.cb2.lx, a.cb2.ly = true, ev.X, ev.Y
		return true
	case ui.InputPointerMove:
		if a.cb2.drag && ev.Button >= 0 {
			if !a.cb2.camFree {
				a.cb2.camFree = true
			}
			a.cb2.orbit.Rotate(float64(ev.X-a.cb2.lx), float64(ev.Y-a.cb2.ly))
			a.cb2.lx, a.cb2.ly = ev.X, ev.Y
			a.compareFrames()
			return true
		}
	case ui.InputPointerUp:
		a.cb2.drag = false
		return true
	case ui.InputScroll:
		a.cb2.camFree = true
		a.cb2.orbit.Zoom(math.Pow(1.0015, float64(ev.DY)))
		a.compareFrames()
		return true
	}
	return false
}

func (a *App) compareTransport(c *ui.Context) {
	dur := a.compareDur()
	ui.Column(c).Height(64).Background(cPanel).Children(func() {
		ui.Row(c).Height(30).Padding(0, 8).Gap(8).Children(func() {
			lbl := "播放"
			if a.cb2.playing {
				lbl = "暂停"
			}
			if flatBtn(c.Key("cmp-play"), lbl, a.cb2.playing).Label("评审 " + lbl).Clicked() {
				a.cb2.playing = !a.cb2.playing
			}
			monoTxt(c, fmt.Sprintf("%.1f / %.1f s · 两侧同步", a.cb2.tick/20, dur/20), cMuted).Grow(1)
			if a.cb2.camFree && quietBtn(c, "回到作品机位").Height(24).Clicked() {
				a.cb2.camFree = false
				a.compareFrames()
			}
			if flatBtn(c.Key("cmp-panels"), "详情", a.cb2.panels).Label("评审 详情").Tooltip("候选列表、相机与差异").Clicked() {
				a.cb2.panels = !a.cb2.panels
			}
		})
		bar := ui.Box(c).Grow(1).Margin(0, 10, 6, 10).Label("评审时间轴")
		bar.HandleInput(func(ev ui.InputEvent) bool {
			r := a.cb2.laneW
			if r <= 0 || dur <= 0 {
				return false
			}
			if ev.Kind == ui.InputPointerDown || (ev.Kind == ui.InputPointerMove && ev.Button >= 0 && a.cb2.scrub) {
				a.cb2.scrub = ev.Kind == ui.InputPointerDown || a.cb2.scrub
				a.CompareSeek(math.Round(float64(ev.X/r) * dur))
				return true
			}
			if ev.Kind == ui.InputPointerUp {
				a.cb2.scrub = false
				return true
			}
			return false
		})
		bar.Draw(func(p *ui.Painter, r ui.Rect) {
			a.cb2.laneW = r.W
			p.Fill(ui.Rect{X: r.X, Y: r.Y + r.H/2 - 2, W: r.W, H: 4}, ui.Hex("#2a2b30"), 2)
			if dur <= 0 {
				return
			}
			// 两侧各自的阶段边界（A 上、B 下）。
			for i, s := range a.cb2.sides {
				if s == nil || s.model == nil {
					continue
				}
				col := []ui.Color{cAmber, cGreen}[i]
				for _, ph := range s.model.Phases {
					x := r.X + float32(ph.Start/dur)*r.W
					y := r.Y + 2
					if i == 1 {
						y = r.Y + r.H - 8
					}
					p.Fill(ui.Rect{X: x - 3, Y: y, W: 6, H: 6}, col, 1)
				}
			}
			x := r.X + float32(a.cb2.tick/dur)*r.W
			p.Line(x, r.Y, x, r.Y+r.H, 2, cBlue)
		})
	})
}

func (a *App) compareRight(c *ui.Context) {
	ui.Column(c).Width(340).Background(cPanel).MinHeight(0).Children(func() {
		ui.Row(c).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			for i, name := range []string{"参数差异", "实体差异"} {
				i := i
				t := ui.ButtonBase(c.Key("cmt" + name)).Label("评审 " + name).FocusRing(false)
				if t.Clicked() {
					a.cb2.tab = i
				}
				t.Children(func() { tabLabel(c, name, a.cb2.tab == i) })
			}
		})
		ui.Scroll(c).Grow(1).Children(func() {
			ui.Column(c).Children(func() {
				A, B := a.cb2.sides[0], a.cb2.sides[1]
				if A == nil || B == nil || A.root == nil || B.root == nil {
					a.emptyHint(c, "A、B 都载入后显示差异。")
					return
				}
				if a.cb2.tab == 1 {
					a.compareEntities(c, A, B)
				} else {
					a.compareParams(c, A, B)
				}
			})
		})
	})
}

func (a *App) compareParams(c *ui.Context, A, B *cmpSide) {
	pa, pb := A.root.At("/meta/params"), B.root.At("/meta/params")
	keys := map[string]bool{}
	for _, m := range pa.Fields() {
		keys[m.Key] = true
	}
	for _, m := range pb.Fields() {
		keys[m.Key] = true
	}
	var ks []string
	for k := range keys {
		ks = append(ks, k)
	}
	sort.Strings(ks)
	ui.Row(c).Height(22).Padding(0, 10).Gap(6).Children(func() {
		muted(c, "参数").FontSize(11).Grow(1)
		muted(c, "A").FontSize(11).Width(90)
		muted(c, "B").FontSize(11).Width(90)
	})
	val := func(n *JNode, raw []byte, k string) string {
		if v := n.Get(k); v != nil {
			return clip(v.Text(raw), 40)
		}
		return "—"
	}
	if len(ks) == 0 {
		a.emptyHint(c, "两份作品都没有 meta.params。到「实体差异」看逐对象差异。")
	}
	diffN := 0
	for _, k := range ks {
		va, vb := val(pa, A.raw, k), val(pb, B.raw, k)
		col := cText
		if va != vb {
			col, diffN = cAmberTxt, diffN+1
		}
		ui.Row(c).MinHeight(22).Padding(1, 10).Gap(6).Label("参数 " + k).Children(func() {
			monoTxt(c, k, cMuted).Grow(1).Ellipsis("…")
			monoTxt(c, va, cText).Width(90).Ellipsis("…")
			monoTxt(c, vb, col).Width(90).Ellipsis("…")
		})
	}
	if len(ks) > 0 {
		ui.Text(c, fmt.Sprintf("%d / %d 个参数不同；琥珀色为 B 相对 A 变化的值", diffN, len(ks))).FontSize(11).TextColor(cDim).Padding(6, 10)
	}
	section(c, "规模", a.secState("cmp-scale", true), nil)
	row := func(label string, va, vb float64) {
		col := cText
		if va != vb {
			col = cAmberTxt
		}
		ui.Row(c).MinHeight(20).Padding(1, 10).Gap(6).Children(func() {
			ui.Text(c, label).FontSize(12).TextColor(cMuted).Grow(1)
			monoTxt(c, fmtNum(va), cText).Width(90)
			monoTxt(c, fmtNum(vb), col).Width(90)
		})
	}
	sa, _ := A.root.Get("seed").F()
	sb, _ := B.root.Get("seed").F()
	row("种子", sa, sb)
	row("时长 tick", A.model.Duration, B.model.Duration)
	row("展示实体", float64(len(A.model.Displays)), float64(len(B.model.Displays)))
	row("粒子发射器", float64(A.root.Get("emitters").Len()), float64(B.root.Get("emitters").Len()))
	row("分层", float64(A.root.Get("x-layers").Len()), float64(B.root.Get("x-layers").Len()))
	row("阶段", float64(len(A.model.Phases)), float64(len(B.model.Phases)))
}

func (a *App) compareEntities(c *ui.Context, A, B *cmpSide) {
	cs := a.compareDiff()
	if cs == nil || len(cs.Order) == 0 {
		a.emptyHint(c, "两份作品的对象与字段完全一致。")
		return
	}
	added, removed, changed := 0, 0, 0
	for _, k := range cs.Order {
		switch o := cs.Objs[k]; {
		case o.Added:
			added++
		case o.Removed:
			removed++
		default:
			changed++
		}
	}
	ui.Text(c, fmt.Sprintf("B 相对 A：新增 %d · 删除 %d · 修改 %d 个对象", added, removed, changed)).FontSize(12).TextColor(cText).Padding(6, 10)
	for i, k := range cs.Order {
		if i >= 80 {
			ui.Text(c, fmt.Sprintf("…另有 %d 个", len(cs.Order)-80)).FontSize(11).TextColor(cDim).Padding(2, 10)
			break
		}
		o := cs.Objs[k]
		tag, col := "改", cAmberTxt
		if o.Added {
			tag, col = "新增", cGreenTxt
		} else if o.Removed {
			tag, col = "删除", cRedTxt
		}
		var fs []string
		for f := range o.Fields {
			fs = append(fs, f)
		}
		sort.Strings(fs)
		ui.Column(c).Padding(3, 10).Gap(1).Label("差异对象 " + k).Children(func() {
			ui.Row(c).Gap(6).Children(func() {
				monoTxt(c, tag, col).Width(30)
				monoTxt(c, k, cText).Grow(1).Ellipsis("…")
			})
			if len(fs) > 0 {
				line := strings.Join(fs, " · ")
				if len(o.Ticks) > 0 {
					line += fmt.Sprintf(" · 关键帧 %d 个 tick 不同", len(o.Ticks))
				}
				monoTxt(c, line, cDim).Wrap()
			}
		})
	}
}
