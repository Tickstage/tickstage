package main

// 战斗模拟工作区：读真实回放（studio.replay），用 studio-director validate 规范化出技能实例与诊断，
// studio-director preview 按播放头出导演画面；选角色、点事件定位、时间轴与画面联动。不改动当前作品。

import (
	"context"
	"encoding/json"
	"fmt"
	"image"
	"image/draw"
	"image/png"
	"math"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/egoist/mygo"
	"github.com/egoist/mygo/ui"
)

type replayActor struct {
	ID    string  `json:"id"`
	Team  string  `json:"team"`
	Role  string  `json:"role"`
	Name  string  `json:"name"`
	Model string  `json:"model"`
	MaxHp float64 `json:"maxHp"`
	Spawn float64 `json:"spawnTick"`
}

type replayUnit struct {
	ID       string     `json:"id"`
	Pos      [3]float64 `json:"pos"`
	Hp       float64    `json:"hp"`
	MaxHp    float64    `json:"maxHp"`
	Action   string     `json:"action"`
	Anim     string     `json:"anim"`
	Ability  string     `json:"ability"`
	Progress float64    `json:"progress"`
	Alive    bool       `json:"alive"`
	Target   string     `json:"target"`
}

type replayFrame struct {
	Tick   int          `json:"tick"`
	Actors []replayUnit `json:"actors"`
}

type replayEvent struct {
	Tick    float64 `json:"tick"`
	Type    string  `json:"type"`
	Actor   string  `json:"actor"`
	Target  string  `json:"target"`
	Ability string  `json:"ability"`
	Amount  float64 `json:"amount"`
	Phase   string  `json:"phase"`
	Name    string  `json:"name"`
	Reason  string  `json:"reason"`
	By      string  `json:"by"`
	Status  string  `json:"status"`
}

type replayDoc struct {
	Format   string        `json:"format"`
	ID       string        `json:"id"`
	Name     string        `json:"name"`
	Seed     int64         `json:"seed"`
	TickRate float64       `json:"tickRate"`
	Duration float64       `json:"durationTicks"`
	Actors   []replayActor `json:"actors"`
	Frames   []replayFrame `json:"frames"`
	Events   []replayEvent `json:"events"`
	Summary  struct {
		Winner string                    `json:"winner"`
		Reason string                    `json:"reason"`
		Digest string                    `json:"digest"`
		Phases map[string]string         `json:"phases"`
		Stats  map[string]map[string]any `json:"stats"`
	} `json:"summary"`
}

type abilityInst struct {
	Key         string  `json:"key"`
	Actor       string  `json:"actor"`
	Ability     string  `json:"ability"`
	Start       float64 `json:"start"`
	Release     float64 `json:"release"`
	End         float64 `json:"end"`
	Interrupted bool    `json:"interrupted"`
}

type directorValidate struct {
	Instances   []abilityInst    `json:"instances"`
	Diagnostics []map[string]any `json:"diagnostics"`
	Sha         string           `json:"canonicalSha256"`
}

type combatSrc struct{ Replay, Visuals, Stage string }

type combatState struct {
	src     combatSrc
	rp      *replayDoc
	val     *directorValidate
	valErr  string
	loadErr string
	loading bool
	sel     string
	tick    float64
	playing bool
	lastNow time.Time
	speed   float64
	shot    string
	// 导演画面：最新一帧 + 按 tick 缓存；渲染中再请求只记下最新目标（latest-wins）。
	bmp            *ui.Bitmap
	imgTick        float64
	imgShot        string
	rendering      bool
	preview        *combatPreview
	seekSeq        uint64
	legacy         bool
	work           sync.WaitGroup
	validateCancel context.CancelFunc
	validateSeq    uint64
	renderErr      string
	renderMs       float64
	frames         map[int]*image.RGBA
	order          []int
	laneR          ui.Rect
	scrub          bool
	tab            int
	panels         bool   // 单位与事件侧栏；默认收起，先看画面
	loadSeq        uint64 // 只采用最后一次 LoadReplay 的结果
}

// ---- 数据源发现 ----

func (a *App) combatReplays() []string {
	var out []string
	if a.env.Root != "" {
		m, _ := filepath.Glob(filepath.Join(a.env.Root, "examples", "combat", "*.replay.json"))
		out = append(out, m...)
	}
	if p := a.cb.src.Replay; p != "" && !contains(out, p) {
		out = append(out, p)
	}
	return out
}

func contains(xs []string, x string) bool {
	for _, y := range xs {
		if y == x {
			return true
		}
	}
	return false
}

// pairFile：按 director 示例的命名约定（visuals.<id 下划线>.json / stage.<id 下划线>.json）在回放旁和仓库示例目录里找。
func (a *App) pairFile(replay, id, kind string) string {
	name := kind + "." + strings.ReplaceAll(id, "-", "_") + ".json"
	dirs := []string{filepath.Dir(replay), filepath.Join(filepath.Dir(replay), "..", "director")}
	if a.env.Root != "" {
		dirs = append(dirs, filepath.Join(a.env.Root, "examples", "director"))
	}
	for _, d := range dirs {
		if p := filepath.Join(d, name); fileExists(p) {
			return filepath.Clean(p)
		}
	}
	return ""
}

func (a *App) combatShots() []string {
	var dirs []string
	if a.cb.src.Visuals != "" {
		dirs = append(dirs, filepath.Join(filepath.Dir(a.cb.src.Visuals), "shots"))
	}
	if a.env.Root != "" {
		dirs = append(dirs, filepath.Join(a.env.Root, "examples", "director", "shots"))
	}
	seen := map[string]bool{}
	var out []string
	for _, d := range dirs {
		m, _ := filepath.Glob(filepath.Join(d, "*.json"))
		for _, p := range m {
			p = filepath.Clean(p)
			if !seen[p] {
				seen[p] = true
				out = append(out, p)
			}
		}
	}
	return out
}

func shotName(p string) string { return strings.TrimSuffix(filepath.Base(p), ".json") }

// ---- 载入 ----

func (a *App) combatEnter() {
	if a.cb.speed == 0 {
		a.cb.speed = 1
	}
	if a.cb.rp == nil && !a.cb.loading && a.cb.loadErr == "" {
		if rs := a.combatReplays(); len(rs) > 0 {
			a.LoadReplay(rs[0])
		}
	}
}

func (a *App) LoadReplay(path string) {
	a.cb.loadSeq++
	seq := a.cb.loadSeq
	a.cb.playing, a.cb.scrub = false, false
	a.cb.lastNow = time.Time{}
	a.clearCombatPreview()
	a.stopValidation()
	a.cb.rp, a.cb.val = nil, nil
	a.cb.loading, a.cb.loadErr, a.cb.valErr = true, "", ""
	a.logf("combat load %s", path)
	go func() {
		b, err := os.ReadFile(path)
		var rp replayDoc
		if err == nil {
			err = json.Unmarshal(b, &rp)
		}
		if err == nil && rp.Format != "studio.replay" {
			err = fmt.Errorf("format=%q，不是 studio.replay 回放", rp.Format)
		}
		a.post(func() {
			if seq != a.cb.loadSeq {
				return
			}
			a.cb.loading = false
			if err != nil {
				a.cb.loadErr = "读取回放失败：" + err.Error()
				return
			}
			if rp.TickRate <= 0 {
				rp.TickRate = 20
			}
			a.cb.rp = &rp
			a.cb.src = combatSrc{Replay: path, Visuals: a.pairFile(path, rp.ID, "visuals"), Stage: a.pairFile(path, rp.ID, "stage")}
			a.cb.tick = math.Min(a.cb.tick, rp.Duration)
			if a.cb.sel == "" || a.replayActor(a.cb.sel) == nil {
				a.cb.sel = ""
				if len(rp.Actors) > 0 {
					a.cb.sel = rp.Actors[0].ID
				}
			}
			if a.cb.shot == "" || !fileExists(a.cb.shot) {
				a.cb.shot = ""
				for _, s := range a.combatShots() {
					if a.cb.shot == "" || shotName(s) == "auto_full" {
						a.cb.shot = s
					}
					// A replay's own shot list takes priority over bundled examples.
					if shotName(s) == "auto_full" {
						break
					}
				}
			}
			a.validateReplay()
			a.requestStill()
		})
	}()
}

func (a *App) stopValidation() {
	a.cb.validateSeq++
	if a.cb.validateCancel != nil {
		a.cb.validateCancel()
		a.cb.validateCancel = nil
	}
}

func (a *App) validateReplay() {
	a.stopValidation()
	a.cb.val, a.cb.valErr = nil, ""
	if a.cb.rp == nil {
		return
	}
	d := a.env.Director()
	if !d.Found {
		a.cb.valErr = d.Hint
		return
	}
	args := []string{"validate", "--replay", a.cb.src.Replay}
	if a.cb.src.Visuals != "" && a.cb.src.Stage != "" {
		args = append(args, "--visuals", a.cb.src.Visuals, "--stage", a.cb.src.Stage)
	}
	seq := a.cb.validateSeq
	ctx, cancel := context.WithTimeout(context.Background(), previewTimeout)
	a.cb.validateCancel = cancel
	a.cb.work.Go(func() {
		defer cancel()
		cmd := exec.CommandContext(ctx, d.Path, args...)
		cmd.WaitDelay = directorExit
		var stderr directorLog
		cmd.Stderr = &stderr
		out, err := cmd.Output()
		v := new(directorValidate)
		if err == nil {
			err = json.Unmarshal(out, v)
		}
		if ctx.Err() == context.Canceled {
			return
		}
		a.post(func() {
			if seq != a.cb.validateSeq {
				return
			}
			if err != nil {
				a.cb.valErr = "studio-director validate 失败：" + err.Error() + " " + clip(stderr.String(), 300)
				return
			}
			for i := range v.Instances {
				in := &v.Instances[i]
				if in.End < in.Start { // 未收招（回放结束或 null）
					in.End = math.Max(in.Release, in.Start)
				}
				if in.Release < in.Start { // 未释放（被打断）：整段算起手
					in.Release = in.End
				}
			}
			sort.SliceStable(v.Instances, func(i, j int) bool { return v.Instances[i].Start < v.Instances[j].Start })
			a.cb.val = v
		})
	})
}

func (a *App) chooseReplayFile(kind string) {
	go func() {
		paths, err := mygo.Dialog.Open(mygo.OpenDialogOptions{Parent: a.win, Title: "选择 " + kind})
		if err != nil || len(paths) == 0 {
			return
		}
		a.post(func() {
			switch kind {
			case "回放":
				a.LoadReplay(paths[0])
			case "visuals":
				a.cb.src.Visuals = paths[0]
				a.clearCombatPreview()
				a.validateReplay()
				a.requestStill()
			case "stage":
				a.cb.src.Stage = paths[0]
				a.clearCombatPreview()
				a.validateReplay()
				a.requestStill()
			}
		})
	}()
}

// ---- 导演画面 ----

const combatFrameLimit = 8 // 960×540 RGBA，约 16 MiB

func (a *App) clearCombatPreview() {
	c := &a.cb
	if c.preview != nil {
		c.preview.cancel()
		c.preview = nil
	}
	c.bmp, c.frames, c.order = nil, nil, nil
	c.imgShot, c.imgTick, c.renderMs = "", 0, 0
	c.rendering, c.legacy, c.renderErr = false, false, ""
}

func (a *App) setCombatShot(path string) {
	a.clearCombatPreview()
	a.cb.shot = path
	a.requestStill()
}

// 由当前播放头决定下一次请求，绝不重放等待期间的中间位置。播放时最多提前
// 渲染一帧，等时钟走到该 tick 才显示。暂停、拖动和旧版后端不预取。
func (a *App) requestStill() {
	c := &a.cb
	if a.closed || c.rp == nil || c.src.Visuals == "" || c.src.Stage == "" || c.shot == "" {
		return
	}
	t := int(math.Round(c.tick))
	if img := c.frames[t]; img != nil {
		c.renderErr = ""
		if c.bmp == nil || c.imgTick != float64(t) {
			a.showStill(img, float64(t))
		}
		if !c.playing || c.scrub || c.legacy || float64(t+1) > c.rp.Duration || c.frames[t+1] != nil {
			return
		}
		t++
	}
	if c.rendering {
		return
	}
	if c.preview == nil {
		d := a.env.Director()
		if !d.Found {
			c.renderErr = d.Hint
			return
		}
		p := newCombatPreview(d.Path, c.src, c.shot, a.env.Cache)
		c.preview = p
		c.work.Go(func() {
			p.loop(previewIdle, func(r combatResult) {
				a.post(func() {
					// 即使 A → B → A 或就地重新载入，也不能接收旧会话的帧。
					if a.cb.preview == p {
						a.combatFrame(r)
					}
				})
			})
		})
	}
	c.rendering = true
	req := combatRequest{tick: t, seek: c.seekSeq}
	// Bitmap.Update 直接持有像素。只把已从缓存移除、且不在显示中的旧缓冲交还给渲染线程。
	if !c.legacy && len(c.order) == combatFrameLimit && float64(c.order[0]) != c.imgTick {
		req.reuse = c.frames[c.order[0]]
		delete(c.frames, c.order[0])
		c.order = c.order[1:]
	}
	c.preview.request <- req
}

func (a *App) combatFrame(r combatResult) {
	c := &a.cb
	c.rendering, c.legacy = false, r.legacy
	want := int(math.Round(c.tick))
	if r.err != nil {
		if r.seek != c.seekSeq || (!c.playing && r.tick != want) {
			a.requestStill()
			return
		}
		c.playing = false
		c.renderErr = "studio-director 预览失败：" + r.err.Error()
		return
	}
	c.renderErr, c.renderMs = "", r.ms
	a.cacheStill(r.tick, r.img)
	// 慢设备和旧版 still 仍需看到前进的画面。只有同一次连续播放允许
	// 补上迟到的帧，拖动、暂停、跳转后只显示精确命中当前播放头的帧。
	if c.playing && !c.scrub && r.seek == c.seekSeq && r.tick < want &&
		(c.bmp == nil || float64(r.tick) > c.imgTick) && c.frames[want] == nil {
		a.showStill(r.img, float64(r.tick))
	}
	a.requestStill()
}

func (a *App) showStill(img *image.RGBA, t float64) {
	if a.cb.bmp == nil {
		a.cb.bmp = ui.NewBitmap(img)
	} else {
		a.cb.bmp.Update(img)
	}
	a.cb.imgTick, a.cb.imgShot = t, a.cb.shot
}

func (a *App) cacheStill(key int, img *image.RGBA) {
	if a.cb.frames == nil {
		a.cb.frames = map[int]*image.RGBA{}
	}
	if _, ok := a.cb.frames[key]; !ok {
		a.cb.order = append(a.cb.order, key)
	}
	a.cb.frames[key] = img
	for len(a.cb.order) > combatFrameLimit {
		delete(a.cb.frames, a.cb.order[0])
		a.cb.order = a.cb.order[1:]
	}
}

func readPNG(p string) (*image.RGBA, error) {
	f, err := os.Open(p)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	img, err := png.Decode(f)
	if err != nil {
		return nil, err
	}
	if rgba, ok := img.(*image.RGBA); ok {
		return rgba, nil
	}
	rgba := image.NewRGBA(img.Bounds())
	draw.Draw(rgba, rgba.Bounds(), img, img.Bounds().Min, draw.Src)
	return rgba, nil
}

// ---- 播放 ----

func (a *App) CombatSeek(t float64) {
	if a.cb.rp == nil {
		return
	}
	a.cb.seekSeq++
	a.cb.lastNow = time.Time{}
	a.cb.tick = math.Max(0, math.Min(a.cb.rp.Duration, t))
	a.requestStill()
}

func (a *App) CombatTogglePlay() {
	if a.cb.rp == nil {
		return
	}
	a.cb.playing = !a.cb.playing
	if a.cb.tick >= a.cb.rp.Duration {
		a.cb.tick = 0
		a.cb.seekSeq++
	}
	a.cb.lastNow = time.Time{}
	a.requestStill()
	a.logf("combat play=%v", a.cb.playing)
}

func (a *App) combatAdvance(now time.Time) {
	if !a.cb.playing || a.cb.scrub || a.cb.rp == nil {
		a.cb.lastNow = time.Time{}
		return
	}
	if !a.cb.lastNow.IsZero() {
		a.cb.tick += now.Sub(a.cb.lastNow).Seconds() * a.cb.rp.TickRate * a.cb.speed
	}
	a.cb.lastNow = now
	if a.cb.tick >= a.cb.rp.Duration {
		a.cb.tick, a.cb.playing = a.cb.rp.Duration, false
	}
	a.requestStill()
}

// ---- 查询 ----

func (a *App) replayActor(id string) *replayActor {
	if a.cb.rp == nil {
		return nil
	}
	for i := range a.cb.rp.Actors {
		if a.cb.rp.Actors[i].ID == id {
			return &a.cb.rp.Actors[i]
		}
	}
	return nil
}

func (a *App) unitAt(id string, t float64) *replayUnit {
	rp := a.cb.rp
	if rp == nil || len(rp.Frames) == 0 {
		return nil
	}
	i := int(math.Round(t))
	if i >= len(rp.Frames) {
		i = len(rp.Frames) - 1
	}
	for i >= 0 && rp.Frames[i].Tick > int(math.Round(t)) {
		i--
	}
	if i < 0 {
		return nil
	}
	for k := range rp.Frames[i].Actors {
		if rp.Frames[i].Actors[k].ID == id {
			return &rp.Frames[i].Actors[k]
		}
	}
	return nil
}

func (a *App) phaseAt(id string, t float64) (string, float64) {
	ph, at := "", 0.0
	for _, e := range a.cb.rp.Events {
		if e.Tick > t {
			break
		}
		if e.Type == "phase" && e.Actor == id {
			ph, at = e.Phase, e.Tick
		}
	}
	return ph, at
}

// laneActors：时间线主行（开场即在的单位）；中途生成的单位并入「召唤物」行。
func (a *App) laneActors() (main []replayActor, summons []replayActor) {
	for _, ac := range a.cb.rp.Actors {
		if ac.Spawn > 0 || strings.Contains(ac.ID, ".") {
			summons = append(summons, ac)
		} else {
			main = append(main, ac)
		}
	}
	return
}

var teamColors = []ui.Color{ui.Hex("#c08cf0"), ui.Hex("#5b9cf0"), ui.Hex("#e8c070"), ui.Hex("#4fc8d8"), ui.Hex("#6cc985"), ui.Hex("#e88a6a"), ui.Hex("#d47fb0")}

func (a *App) actorColor(id string) ui.Color {
	main, _ := a.laneActors()
	for i, ac := range main {
		if ac.ID == id || strings.HasPrefix(id, ac.ID+".") {
			return teamColors[i%len(teamColors)]
		}
	}
	return ui.Hex("#9a9ea7")
}

var keyEventTypes = map[string]string{"interrupt": "打断", "phase": "阶段", "death": "阵亡", "spawn": "生成", "cancel": "取消"}

// ---- 界面 ----

func (a *App) combatView(c *ui.Context) {
	if a.cb.preview == nil && a.cb.renderErr == "" && a.cb.rp != nil {
		a.requestStill()
	}
	a.combatAdvance(c.Now())
	if a.cb.playing && !a.cb.scrub {
		c.AnimationFrame()
	}
	ui.Row(c).Grow(1).Gap(1).Background(cEdge).AlignItems(ui.Stretch).MinHeight(0).Children(func() {
		if a.cb.panels {
			a.combatLeft(c)
		}
		ui.Column(c).Grow(1).Gap(1).MinWidth(0).Background(cEdge).Children(func() {
			a.combatToolbar(c)
			a.combatViewport(c)
			a.combatTimeline(c)
		})
		if a.cb.panels {
			a.combatRight(c)
		}
	})
}

func (a *App) combatToolbar(c *ui.Context) {
	ui.Row(c).Height(30).Padding(0, 8).Gap(6).Background(cBar).Children(func() {
		lbl := "播放"
		if a.cb.playing {
			lbl = "暂停"
		}
		if flatBtn(c.Key("cb-play"), lbl, a.cb.playing).Label("战斗 " + lbl).Clicked() {
			a.CombatTogglePlay()
		}
		for _, s := range []float64{1, 0.5, 0.25} {
			s := s
			if flatBtn(c.Key(fmt.Sprint("cbs", s)), fmtNum(s)+"×", a.cb.speed == s).Label("战斗速度 " + fmtNum(s) + "×").Clicked() {
				a.cb.speed = s
			}
		}
		rname := "选择回放"
		if a.cb.rp != nil {
			rname = "回放 · " + a.cb.rp.ID
		}
		menuLabel(c.Key("cb-replay"), rname+" ▾").Label("选择回放").Menu(func(m *ui.Menu) {
			for _, p := range a.combatReplays() {
				if m.Item(filepath.Base(p)).Checked(p == a.cb.src.Replay).Chosen() {
					a.LoadReplay(p)
				}
			}
			m.Separator()
			if m.Item("打开回放文件…").Chosen() {
				a.chooseReplayFile("回放")
			}
			if m.Item("指定 visuals…").Chosen() {
				a.chooseReplayFile("visuals")
			}
			if m.Item("指定 stage…").Chosen() {
				a.chooseReplayFile("stage")
			}
		})
		menuLabel(c.Key("cb-shot"), "导演 · "+shotName(a.cb.shot)+" ▾").Label("导演镜头").Menu(func(m *ui.Menu) {
			for _, p := range a.combatShots() {
				if m.Item(shotName(p)).Checked(p == a.cb.shot).Chosen() {
					a.setCombatShot(p)
				}
			}
		})
		ui.Spacer(c)
		if rp := a.cb.rp; rp != nil {
			monoTxt(c, fmt.Sprintf("%.1f / %.1f s", a.cb.tick/rp.TickRate, rp.Duration/rp.TickRate), cMuted)
		}
		if flatBtn(c.Key("cb-panels"), "详情", a.cb.panels).Label("战斗 详情").Tooltip("单位、事件与统计").Clicked() {
			a.cb.panels = !a.cb.panels
		}
	})
}

func (a *App) combatViewport(c *ui.Context) {
	vp := ui.Box(c).Grow(1).MinHeight(0).Background(ui.Hex("#141518")).Label("战斗画面")
	vp.Draw(func(p *ui.Painter, r ui.Rect) {
		if a.cb.bmp != nil {
			p.Image(a.cb.bmp, r, ui.Contain)
		}
	})
	vp.Children(func() {
		ui.Column(c).Fill().Padding(10).Gap(6).Children(func() {
			msg := ""
			switch {
			case a.cb.loadErr != "":
				msg = a.cb.loadErr
			case a.cb.loading:
				msg = "正在读取回放…"
			case a.cb.rp == nil:
				msg = "没有找到回放。用上方「选择回放 ▾ → 打开回放文件…」选一个 studio.replay 文件。"
			case a.cb.src.Visuals == "" || a.cb.src.Stage == "":
				msg = "没找到与回放 " + a.cb.rp.ID + " 配套的 visuals / stage（约定名 visuals." + strings.ReplaceAll(a.cb.rp.ID, "-", "_") + ".json）。可在「选择回放 ▾」里手动指定；时间轴与单位状态不受影响。"
			case a.cb.renderErr != "":
				msg = a.cb.renderErr
			case a.cb.bmp == nil:
				msg = "studio-director 正在出第一帧…"
			}
			if msg != "" {
				ui.Text(c, msg).FontSize(12).TextColor(cAmberTxt).Wrap().Background(ui.Hex("#1e1f23cc")).Padding(6, 10).Radius(3)
			}
			ui.Spacer(c)
			if a.cb.bmp != nil {
				if a.cb.imgTick != math.Round(a.cb.tick) {
					ui.Text(c, "画面追赶中…").FontSize(11).TextColor(cMuted).Background(ui.Hex("#1e1f23cc")).Padding(3, 8).Radius(3)
				}
			}
		})
	})
}

func (a *App) combatLeft(c *ui.Context) {
	ui.Column(c).Width(260).Background(cPanel).MinHeight(0).Children(func() {
		ui.Row(c).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() { tabLabel(c, "参战单位", true) })
		ui.Scroll(c).Grow(1).Children(func() {
			ui.Column(c).Children(func() {
				if a.cb.rp == nil {
					return
				}
				for _, ac := range a.cb.rp.Actors {
					a.combatActorRow(c, ac)
				}
				a.combatRules(c)
			})
		})
	})
}

func (a *App) combatActorRow(c *ui.Context, ac replayActor) {
	u := a.unitAt(ac.ID, a.cb.tick)
	row := ui.Column(c.Key("cba:"+ac.ID)).Padding(5, 10).Gap(1).Label("单位 " + ac.ID)
	if a.cb.sel == ac.ID {
		row.Background(cSel)
	} else if row.Hovered() {
		row.Background(ui.Hex("#2a2b30"))
	}
	if row.Clicked() {
		a.cb.sel = ac.ID
		a.logf("combat select %s", ac.ID)
	}
	row.Children(func() {
		ui.Row(c).Gap(6).Children(func() {
			ui.Box(c).Size(8, 8).Radius(2).Background(a.actorColor(ac.ID))
			name := ac.ID
			col := cText
			if u == nil || !u.Alive {
				col = cDim
				if u == nil {
					name += "（未登场）"
				} else {
					name += "（阵亡）"
				}
			}
			monoTxt(c, name, col).Grow(1).Ellipsis("…")
			ui.Text(c, ac.Role).FontSize(11).TextColor(cDim)
		})
		if u != nil && u.Alive {
			line := u.Action
			if u.Ability != "" {
				line = u.Ability + " · " + u.Action
			}
			if u.Target != "" {
				line += " → " + u.Target
			}
			monoTxt(c, line, cDim).Ellipsis("…")
			ui.Box(c).Height(3).Background(ui.Hex("#2a2b30")).Radius(1).Draw(func(p *ui.Painter, r ui.Rect) {
				f := float32(0)
				if u.MaxHp > 0 {
					f = float32(u.Hp / u.MaxHp)
				}
				p.Fill(ui.Rect{X: r.X, Y: r.Y, W: r.W * f, H: r.H}, a.actorColor(ac.ID), 1)
			})
		}
	})
}

func (a *App) combatRules(c *ui.Context) {
	open := a.secState("cb-rules", true)
	section(c, "规则检查", open, nil)
	if !*open {
		return
	}
	switch {
	case a.cb.valErr != "":
		ui.Text(c, a.cb.valErr).FontSize(11).TextColor(cAmberTxt).Wrap().Padding(4, 10)
	case a.cb.val == nil:
		ui.Text(c, "studio-director validate 运行中…").FontSize(11).TextColor(cDim).Padding(4, 10)
	default:
		n := len(a.cb.val.Diagnostics)
		col, txt := cGreen, "导演规范化：无诊断"
		if n > 0 {
			col, txt = cAmber, fmt.Sprintf("导演规范化：%d 条诊断", n)
		}
		ui.Row(c).Padding(4, 10).Gap(8).Children(func() {
			ui.Box(c).Size(7, 7).Radius(4).Background(col)
			ui.Text(c, txt).FontSize(12).TextColor(cText).Grow(1)
		})
		for i, d := range a.cb.val.Diagnostics {
			if i >= 12 {
				break
			}
			msg, _ := d["message"].(string)
			if msg == "" {
				b, _ := json.Marshal(d)
				msg = string(b)
			}
			ui.Text(c, "· "+clip(msg, 160)).FontSize(11).TextColor(cDim).Wrap().Padding(1, 10)
		}
		interrupted := 0
		for _, in := range a.cb.val.Instances {
			if in.Interrupted {
				interrupted++
			}
		}
		roView(c, "技能实例", fmt.Sprintf("%d（被打断 %d）", len(a.cb.val.Instances), interrupted))
	}
	if rp := a.cb.rp; rp != nil {
		roView(c, "结果", rp.Summary.Winner+" · "+rp.Summary.Reason)
		roView(c, "种子 / 摘要", fmt.Sprintf("%d · %s", rp.Seed, rp.Summary.Digest))
	}
}

// ---- 时间线 ----

const cbLaneH = 26

func (a *App) combatTimeline(c *ui.Context) {
	ui.Column(c).Height(250).Background(cPanel).Children(func() {
		ui.Row(c).Height(26).Padding(0, 10).Gap(10).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			ui.Text(c, "战斗时间线").FontSize(12).TextColor(cBright)
			muted(c, "条 = 技能实例（暗：起手，亮：释放到收招；红框：被打断）· 点条或事件定位").FontSize(11).Grow(1).SingleLine().Ellipsis("…")
		})
		if a.cb.rp == nil {
			return
		}
		main, summons := a.laneActors()
		rows := len(main) + 2
		ui.Row(c).Grow(1).MinHeight(0).Children(func() {
			ui.Column(c).Width(130).Children(func() {
				ui.Box(c).Height(18)
				for _, ac := range main {
					ui.Row(c).Height(cbLaneH).Padding(0, 10).Gap(6).Children(func() {
						ui.Box(c).Size(8, 8).Radius(2).Background(a.actorColor(ac.ID))
						monoTxt(c, ac.ID, cText).Ellipsis("…")
					})
				}
				ui.Row(c).Height(cbLaneH).Padding(0, 10).Children(func() { monoTxt(c, fmt.Sprintf("召唤物 ×%d", len(summons)), cMuted) })
				ui.Row(c).Height(cbLaneH).Padding(0, 10).Children(func() { ui.Text(c, "关键事件").FontSize(12).TextColor(cMuted) })
			})
			lane := ui.Box(c).Grow(1).Height(float32(18 + rows*cbLaneH)).Label("战斗时间线轨道")
			lane.HandleInput(func(ev ui.InputEvent) bool { return a.combatLaneInput(ev, main, summons) })
			lane.Draw(func(p *ui.Painter, r ui.Rect) {
				a.cb.laneR = r
				a.drawCombatLanes(p, r, main, summons)
			})
		})
	})
}

func (a *App) cbX(t float64, r ui.Rect) float32 {
	return r.X + 6 + float32(t/math.Max(1, a.cb.rp.Duration))*(r.W-12)
}

func (a *App) cbT(x float32, r ui.Rect) float64 {
	return float64(x-r.X-6) / math.Max(1, float64(r.W-12)) * a.cb.rp.Duration
}

func (a *App) drawCombatLanes(p *ui.Painter, r ui.Rect, main, summons []replayActor) {
	rp := a.cb.rp
	step := 100.0
	if rp.Duration > 2000 {
		step = 200
	}
	for t := 0.0; t <= rp.Duration; t += step {
		x := a.cbX(t, r)
		p.Line(x, r.Y+14, x, r.Y+r.H, 1, ui.Hex("#2a2b30"))
		p.Text(x+3, r.Y+2, fmtNum(t), 10, cDim)
	}
	rowOf := map[string]int{}
	for i, ac := range main {
		rowOf[ac.ID] = i
		if ac.ID == a.cb.sel {
			p.Fill(ui.Rect{X: r.X, Y: r.Y + 18 + float32(i*cbLaneH), W: r.W, H: cbLaneH}, cSelSoft, 0)
		}
	}
	sumRow := len(main)
	if a.cb.val != nil {
		for _, in := range a.cb.val.Instances {
			row, ok := rowOf[in.Actor]
			col := ui.Hex("#9a9ea7")
			if ok {
				col = teamColors[row%len(teamColors)]
			} else {
				row = sumRow
			}
			y := r.Y + 18 + float32(row*cbLaneH) + 6
			x0, x1, xr := a.cbX(in.Start, r), a.cbX(in.End, r), a.cbX(in.Release, r)
			if x1-x0 < 2 {
				x1 = x0 + 2
			}
			if xr > x0 {
				p.Fill(ui.Rect{X: x0, Y: y, W: math32Max(xr-x0, 1), H: 14}, col.Alpha(0.35), 2)
			}
			if x1 > xr {
				p.Fill(ui.Rect{X: math32Max(xr, x0), Y: y, W: math32Max(x1-math32Max(xr, x0), 2), H: 14}, col.Alpha(0.85), 2)
			}
			if in.Interrupted {
				p.Stroke(ui.Rect{X: x0 - 1, Y: y - 1, W: x1 - x0 + 2, H: 16}, cRed, 2, 1.5)
			}
		}
	}
	ey := r.Y + 18 + float32((len(main)+1)*cbLaneH)
	lastX := float32(-100)
	for _, e := range rp.Events {
		name, ok := keyEventTypes[e.Type]
		if !ok {
			continue
		}
		x := a.cbX(e.Tick, r)
		col := map[string]ui.Color{"interrupt": cRed, "phase": ui.Hex("#c08cf0"), "death": ui.Hex("#e86a6a"), "spawn": cGreen, "cancel": cAmber}[e.Type]
		p.Line(x, ey+3, x, ey+cbLaneH-3, 2, col)
		label := name
		if e.Type == "phase" {
			label += " " + e.Phase
		}
		if x > lastX+6 {
			p.Text(x+3, ey+6, label, 10, col)
			w, _ := p.MeasureText(0, ui.Span{Text: label, Size: 10})
			lastX = x + 3 + w
		}
	}
	x := a.cbX(a.cb.tick, r)
	p.Line(x, r.Y, x, r.Y+r.H, 1, cBlue)
	p.Fill(ui.Rect{X: x - 16, Y: r.Y, W: 32, H: 14}, cBlue, 3)
	p.Text(x-13, r.Y+1, fmt.Sprint(int(math.Round(a.cb.tick))), 10, ui.Hex("#ffffff"))
}

func (a *App) combatLaneInput(ev ui.InputEvent, main, summons []replayActor) bool {
	r := ui.Rect{W: a.cb.laneR.W, H: a.cb.laneR.H}
	if a.cb.rp == nil || r.W <= 12 {
		return false
	}
	switch ev.Kind {
	case ui.InputPointerDown:
		if ev.Button != 0 {
			return false
		}
		row := int((ev.Y - 18) / cbLaneH)
		t := a.cbT(ev.X, r)
		if ev.Y >= 18 && row >= 0 {
			if hit := a.hitCombat(row, t, r, main); hit != nil {
				a.cb.sel = hit.actor
				a.CombatSeek(hit.tick)
				a.logf("combat locate %s tick %s", hit.actor, fmtNum(hit.tick))
				return true
			}
		}
		a.cb.scrub = true
		a.CombatSeek(math.Round(t))
		return true
	case ui.InputPointerMove:
		if a.cb.scrub && ev.Button >= 0 {
			a.CombatSeek(math.Round(a.cbT(ev.X, r)))
			return true
		}
	case ui.InputPointerUp:
		a.cb.scrub = false
		return true
	}
	return false
}

type combatHit struct {
	actor string
	tick  float64
}

// hitCombat：点中的技能实例（定位到其起点）或关键事件（定位到事件 tick）。
func (a *App) hitCombat(row int, t float64, r ui.Rect, main []replayActor) *combatHit {
	tol := 4 * a.cb.rp.Duration / math.Max(1, float64(r.W-12))
	if row == len(main)+1 {
		var best *replayEvent
		for i, e := range a.cb.rp.Events {
			if _, ok := keyEventTypes[e.Type]; ok && math.Abs(e.Tick-t) <= tol && (best == nil || math.Abs(e.Tick-t) < math.Abs(best.Tick-t)) {
				best = &a.cb.rp.Events[i]
			}
		}
		if best != nil {
			return &combatHit{best.Actor, best.Tick}
		}
		return nil
	}
	if a.cb.val == nil {
		return nil
	}
	for _, in := range a.cb.val.Instances {
		ri := len(main)
		for i, ac := range main {
			if ac.ID == in.Actor {
				ri = i
			}
		}
		if ri == row && t >= in.Start-tol && t <= math.Max(in.End, in.Start)+tol {
			return &combatHit{in.Actor, in.Start}
		}
	}
	return nil
}

// ---- 右侧 ----

func (a *App) combatRight(c *ui.Context) {
	ui.Column(c).Width(320).Background(cPanel).MinHeight(0).Children(func() {
		ui.Row(c).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			for i, name := range []string{"单位", "事件", "统计"} {
				i := i
				t := ui.ButtonBase(c.Key("cbt" + name)).Label("战斗 " + name).FocusRing(false)
				if t.Clicked() {
					a.cb.tab = i
				}
				t.Children(func() { tabLabel(c, name, a.cb.tab == i) })
			}
		})
		ui.Scroll(c).Grow(1).Children(func() {
			ui.Column(c).Children(func() {
				if a.cb.rp == nil {
					return
				}
				switch a.cb.tab {
				case 1:
					a.combatEvents(c)
				case 2:
					a.combatStats(c)
				default:
					a.combatUnit(c)
				}
			})
		})
	})
}

func (a *App) combatUnit(c *ui.Context) {
	ac := a.replayActor(a.cb.sel)
	if ac == nil {
		a.emptyHint(c, "在左侧选一个单位")
		return
	}
	t := math.Round(a.cb.tick)
	ui.Row(c).Padding(8, 10).Gap(8).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
		ui.Box(c).Size(10, 10).Radius(2).Background(a.actorColor(ac.ID))
		ui.Column(c).Grow(1).MinWidth(0).Children(func() {
			ui.Text(c, ac.Name).FontSize(13).Bold().TextColor(cBright).SingleLine().Ellipsis("…")
			monoTxt(c, ac.ID+" · "+ac.Team+" · "+ac.Role, cDim).Ellipsis("…")
		})
	})
	open := a.secState("cb-state", true)
	section(c, "状态 · tick "+fmtNum(t), open, nil)
	if *open {
		u := a.unitAt(ac.ID, t)
		switch {
		case u == nil:
			roView(c, "状态", fmt.Sprintf("未登场（tick %s 生成）", fmtNum(ac.Spawn)))
		default:
			roView(c, "生命", fmt.Sprintf("%s / %s", fmtNum(math.Round(u.Hp*10)/10), fmtNum(u.MaxHp)))
			if !u.Alive {
				roView(c, "存活", "已阵亡")
			}
			roView(c, "动作", u.Action+" · 进度 "+fmtNum(math.Round(u.Progress*100))+"%")
			if u.Ability != "" {
				roView(c, "技能", u.Ability)
			}
			if u.Anim != "" {
				roView(c, "动画", u.Anim)
			}
			if u.Target != "" {
				roView(c, "目标", u.Target)
			}
			roView(c, "位置", fmtVec([]float64{math.Round(u.Pos[0]*100) / 100, math.Round(u.Pos[1]*100) / 100, math.Round(u.Pos[2]*100) / 100}))
		}
		if ph, at := a.phaseAt(ac.ID, t); ph != "" {
			roView(c, "阶段", fmt.Sprintf("%s（tick %s 起）", ph, fmtNum(at)))
		}
		for _, e := range a.cb.rp.Events {
			if e.Tick > t && e.Actor == ac.ID && e.Type == "cast" {
				ui.Row(c).Padding(0, 10).Children(func() {
					muted(c, "下个技能").FontSize(12).Width(70)
					b := ui.ButtonBase(c.Key("cb-next")).Label("跳到下个技能").Children(func() {
						monoTxt(c, fmt.Sprintf("%s · tick %s ▸", e.Ability, fmtNum(e.Tick)), cBlue)
					})
					if b.Clicked() {
						a.CombatSeek(e.Tick)
					}
				})
				break
			}
		}
		roView(c, "模型", ac.Model)
	}
	if a.cb.val != nil {
		open := a.secState("cb-abil", true)
		section(c, "技能 · 施放次数", open, nil)
		if *open {
			type cnt struct {
				name       string
				total, now int
				broken     int
			}
			m := map[string]*cnt{}
			var names []string
			for _, in := range a.cb.val.Instances {
				if in.Actor != ac.ID {
					continue
				}
				x := m[in.Ability]
				if x == nil {
					x = &cnt{name: in.Ability}
					m[in.Ability] = x
					names = append(names, in.Ability)
				}
				x.total++
				if in.Start <= t {
					x.now++
				}
				if in.Interrupted {
					x.broken++
				}
			}
			sort.Slice(names, func(i, j int) bool { return m[names[i]].total > m[names[j]].total })
			if len(names) == 0 {
				a.emptyHint(c, "该单位没有技能实例")
			}
			for _, n := range names {
				x := m[n]
				v := fmt.Sprintf("%d / %d", x.now, x.total)
				if x.broken > 0 {
					v += fmt.Sprintf("（打断 %d）", x.broken)
				}
				roView(c, n, v)
			}
			ui.Text(c, "播放头前已施放 / 整场").FontSize(10).TextColor(cDim).Padding(2, 10)
		}
	}
	if st := a.cb.rp.Summary.Stats[ac.ID]; len(st) > 0 {
		open := a.secState("cb-sum", true)
		section(c, "整场统计（回放 summary）", open, nil)
		if *open {
			var ks []string
			for k := range st {
				ks = append(ks, k)
			}
			sort.Strings(ks)
			for _, k := range ks {
				v := st[k]
				if f, ok := v.(float64); ok {
					v = fmtNum(math.Round(f*10) / 10)
				}
				roView(c, k, fmt.Sprint(v))
			}
		}
	}
}

// combatEvents：选中单位在播放头附近的事件；点一条定位到它的 tick。
func (a *App) combatEvents(c *ui.Context) {
	t := math.Round(a.cb.tick)
	var idx []int
	for i, e := range a.cb.rp.Events {
		if e.Type == "decision" {
			continue
		}
		if a.cb.sel == "" || e.Actor == a.cb.sel || e.Target == a.cb.sel {
			idx = append(idx, i)
		}
	}
	at := sort.Search(len(idx), func(k int) bool { return a.cb.rp.Events[idx[k]].Tick > t })
	lo, hi := max(0, at-12), min(len(idx), at+12)
	ui.Text(c, fmt.Sprintf("%s 的事件 %d 条（不含决策），显示播放头前后", a.cb.sel, len(idx))).FontSize(11).TextColor(cDim).Wrap().Padding(6, 10)
	for k := lo; k < hi; k++ {
		e := a.cb.rp.Events[idx[k]]
		past := e.Tick <= t
		desc := e.Type
		if e.Ability != "" {
			desc += " " + e.Ability
		}
		if e.Target != "" && e.Target != e.Actor {
			desc += " → " + e.Target
		}
		if e.Amount != 0 {
			desc += " " + fmtNum(math.Round(e.Amount*10)/10)
		}
		if e.Phase != "" {
			desc += " " + e.Phase
		}
		if e.Actor != a.cb.sel {
			desc = e.Actor + " " + desc
		}
		row := ui.Row(c.Key(fmt.Sprint("cbe", idx[k]))).Padding(2, 10).Gap(8).Label("战斗事件 " + fmtNum(e.Tick) + " " + e.Type)
		if row.Hovered() {
			row.Background(ui.Hex("#2a2b30"))
		}
		if row.Clicked() {
			a.CombatSeek(e.Tick)
		}
		col := cText
		if !past {
			col = cDim
		}
		if _, ok := keyEventTypes[e.Type]; ok {
			col = cAmberTxt
		}
		row.Children(func() {
			monoTxt(c, fmtNum(e.Tick), cMuted).Width(40)
			monoTxt(c, desc, col).Grow(1).Ellipsis("…")
		})
		if k == at-1 {
			ui.Box(c).Height(1).Background(cBlue).Margin(1, 10, 1, 10)
		}
	}
}

func (a *App) combatStats(c *ui.Context) {
	rp := a.cb.rp
	cnt := map[string]int{}
	for _, e := range rp.Events {
		cnt[e.Type]++
	}
	open := a.secState("cb-stats", true)
	section(c, "整场", open, nil)
	if !*open {
		return
	}
	roView(c, "时长", fmt.Sprintf("%s tick · %.1f s", fmtNum(rp.Duration), rp.Duration/rp.TickRate))
	roView(c, "事件", fmt.Sprint(len(rp.Events)))
	for _, k := range []string{"cast", "hit", "heal", "interrupt", "death", "phase", "spawn"} {
		roView(c, k, fmt.Sprint(cnt[k]))
	}
	roView(c, "结果", rp.Summary.Winner+" · "+rp.Summary.Reason)
	var ids []string
	for id := range rp.Summary.Stats {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	section(c, "各单位输出 / 承伤", a.secState("cb-stats2", true), nil)
	for _, id := range ids {
		st := rp.Summary.Stats[id]
		f := func(k string) string {
			v, _ := st[k].(float64)
			return fmtNum(math.Round(v))
		}
		row := ui.Row(c.Key("cbs:"+id)).Padding(2, 10).Gap(6).Label("统计 " + id)
		if row.Clicked() {
			a.cb.sel, a.cb.tab = id, 0
		}
		row.Children(func() {
			monoTxt(c, id, cText).Grow(1).Ellipsis("…")
			monoTxt(c, f("damageDone")+" / "+f("damageTaken"), cMuted)
		})
	}
}
