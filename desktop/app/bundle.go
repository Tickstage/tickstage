package main

import (
	"math"
	"path/filepath"
	"time"

	"github.com/egoist/mygo/ui"
)

// A delivery has its own playback state and resident renderer. The editor
// remains alive, with its watch list, unsaved edits and camera intact.
type bundleView struct {
	host                *App
	dir, effect         string
	effects             []string
	problem             string
	partial, refreshing bool
	wanted              uint64
	frames              []FrameResult
	hits                int
}

const previewRepair = "缺少交付预览组件，请用 desktop/run.sh 重新启动。"

func bundleDir(path string) string {
	abs, err := filepath.Abs(path)
	if err != nil {
		return ""
	}
	if filepath.Base(abs) == "manifest.json" {
		abs = filepath.Dir(abs)
	}
	if fileExists(filepath.Join(abs, "manifest.json")) && (fileExists(filepath.Join(abs, "resourcepack.zip")) ||
		!fileExists(filepath.Join(abs, "scene.json")) && !fileExists(filepath.Join(abs, "tickstage.project.json"))) {
		return abs
	}
	return ""
}

func (b *bundleView) title() string {
	if b.effect != "" {
		return b.effect
	}
	return filepath.Base(b.dir)
}

func (a *App) closeViewer() {
	if a.stage != nil {
		a.stage.close()
		a.stage = nil
		if a.playing {
			a.playFrom, a.playT0 = a.tick, time.Now()
		}
	}
	if a.viewer != nil {
		v := a.viewer
		a.viewer = nil
		v.Close()
		if a.playing {
			a.playFrom, a.playT0 = a.tick, time.Now()
		}
	}
}

func (a *App) openBundle(dir string, o OpenOpts) {
	if a.stage != nil {
		a.closeViewer()
	}
	if a.viewer == nil {
		a.settleDrafts()
		a.viewer = NewApp(a.env)
		a.viewer.win, a.viewer.postQ, a.viewer.qa = a.win, a.postQ, a.qa
	}
	v := a.viewer
	v.target = &bundleView{host: a, dir: dir, effect: o.Effect}
	v.startTick, v.hasStartTick = o.Tick, o.HasTick
	v.loadBundle(false)
}

func (a *App) loadBundle(keepView bool) {
	b := a.target
	a.token++
	b.problem, b.refreshing, b.frames = "", keepView, nil
	a.accepted, b.wanted = 0, 0
	if !keepView {
		a.playing, a.hasFrame, a.camTouched = false, false, false
		a.frame = FrameResult{}
		a.camMode, a.tick = 1, 0
		a.model = &Model{}
		a.wt = watchUI{}
	}
	a.source = &LoadRequest{Token: a.token, Bundle: true, Path: b.dir, Effect: b.effect, Visuals: &a.env.visuals}
	a.vd.Load(*a.source)
}

func (a *App) bundleLoaded(r LoadResult) {
	b := a.target
	if r.Token != a.token || b.host.viewer != a {
		return
	}
	if !r.OK || len(r.Effects) == 0 {
		b.problem = previewRepair
		a.playing = false
		if len(r.Errors) > 0 {
			switch r.Errors[0].Code {
			case "bundle":
				b.problem = "交付包不完整或核验失败，请重新打包。"
			case "effect":
				b.problem = "交付包中找不到这个特效。"
			case "scratch":
				b.problem = "无法使用本机预览缓存，请检查可用空间与权限。"
			}
		}
		return
	}
	b.effects, b.effect, b.partial = r.Effects, r.SceneID, r.Partial
	a.usesResources = r.UsesResources
	a.model = &Model{Duration: float64(r.Duration)}
	a.rangeLo, a.rangeHi = 0, a.model.Duration
	if !b.refreshing {
		a.orbit = OrbitFrom(r.SceneCamera)
		a.tick = math.Round(float64(r.EffectTicks) / 2)
		if a.hasStartTick {
			a.tick = a.startTick
		}
	}
	a.accepted, a.reqKey = r.Token, ""
	a.SetTick(a.tick)
}

func (a *App) bundleMenu(m *ui.Menu) {
	b := a.target
	if m.Item("打开其他作品…").Chosen() {
		b.host.openDialog(false)
	}
	if m.Item("打开文件夹…").Chosen() {
		b.host.openDialog(true)
	}
	if len(b.effects) > 1 {
		m.Separator()
		for _, id := range b.effects {
			if m.Item(id).Checked(id == b.effect).Chosen() && id != b.effect {
				b.host.openBundle(b.dir, OpenOpts{Effect: id})
			}
		}
	}
	m.Separator()
	b.host.resourceMenu(m)
	if m.Item("重新载入交付包").Chosen() {
		a.loadBundle(a.hasFrame)
	}
}

func (a *App) bundleFeedback(c *ui.Context) {
	if msg := a.target.problem; msg != "" {
		hudBox(c, cRed, func() {
			ui.Text(c, msg).FontSize(12).TextColor(cRedTxt).Wrap()
			if flatBtn(c.Key("bundle-retry"), "重试", false).Clicked() {
				a.loadBundle(a.hasFrame)
			}
		})
	} else if !a.hasFrame {
		hudBox(c, cEdge, func() { ui.Text(c, "正在打开交付包…").FontSize(12).TextColor(cText) })
	}
}

// A tiny in-memory cache for revisiting frames. Keys include the load
// revision, tick, exact camera and resolution. No frame goes to disk.
func (a *App) requestBundleFrame(key string, req FrameRequest) {
	b := a.target
	if b.problem != "" {
		return
	}
	for i, r := range b.frames {
		if r.Key == key {
			b.hits++
			b.frames = append(b.frames[:i], b.frames[i+1:]...)
			b.wanted, r.Seq = 0, 0
			a.onFrame(r)
			return
		}
	}
	req.Key = key
	b.wanted = a.vd.RequestFrame(req)
}

func (a *App) acceptBundleFrame(r FrameResult) bool {
	b := a.target
	if b.host.viewer != a || r.Rev != a.accepted || a.accepted == 0 ||
		r.Seq != b.wanted || r.Key != a.reqKey {
		a.staleFrames++
		return false
	}
	b.wanted = 0
	if !r.OK || r.Img == nil {
		a.playing = false
		b.problem = "这一帧无法显示，请重试。"
		return false
	}
	b.frames = append(b.frames, r)
	budget := 48 << 20
	for i := len(b.frames) - 1; i >= 0; i-- {
		budget -= len(b.frames[i].Img.Pix)
		if budget < 0 || len(b.frames)-i > 16 {
			clear(b.frames[:i+1])
			b.frames = b.frames[i+1:]
			break
		}
	}
	return true
}
