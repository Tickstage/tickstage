package main

import (
	"context"
	"fmt"
	"math"
	"os"
	"path/filepath"
)

// A preview never takes ownership of the editor document. Prepare the next
// pane independently and switch only after it has produced a valid frame.
type stageSession struct {
	host                       *App
	root, latest, pin, problem string
	retryReference             string
	want                       stageSubject
	started, compare           bool
	start                      OpenOpts
	cancel                     context.CancelFunc
	runs                       []stageRun
	list                       []stageSubject
	current, previous, pending *stagePane
}

type stagePane struct {
	*App
	session   *stageSession
	id, dir   string
	data      stageData
	reference bool
	syncedCam *CamPose
	director  *combatPreview
	busy      bool
}

func (a *App) openStage(root, pin string, o OpenOpts) error {
	if o.Revision != "" {
		pin = o.Revision
	}
	if pin != "" && !stageID.MatchString(pin) {
		return fmt.Errorf("需要完整版本号")
	}
	subject := o.Subject
	if o.Effect != "" {
		if subject.Kind != "" {
			return fmt.Errorf("请选择一个预览对象")
		}
		subject.Kind, subject.ID = "fx", o.Effect
	}
	if subject.Kind == "encounter" {
		subject.Take = o.Shot
	}
	a.closeViewer()
	a.settleDrafts()
	ctx, cancel := context.WithCancel(a.vd.ctx)
	s := &stageSession{host: a, root: root, pin: pin, want: subject, start: o, cancel: cancel}
	a.stage = s
	go s.observe(ctx)
	return nil
}

func (p *stagePane) release() {
	if p == nil {
		return
	}
	if p.director != nil {
		p.director.cancel()
	}
	p.Close()
	_ = os.RemoveAll(p.dir)
}

func (s *stageSession) abort() {
	s.pending.release()
	s.pending = nil
}

func (s *stageSession) close() {
	s.cancel()
	s.abort()
	s.current.release()
	s.previous.release()
}

func (s *stageSession) selectedID() string {
	if s.pin != "" {
		return s.pin
	}
	return s.latest
}

func (s *stageSession) predecessor() string {
	if s.current == nil {
		return ""
	}
	if s.previous != nil {
		return s.previous.id
	}
	seen := false
	for _, r := range s.runs {
		if !r.OK || !r.Activated {
			continue
		}
		if r.Revision == s.current.id {
			seen = true
		} else if seen {
			return r.Revision
		}
	}
	return ""
}

func (s *stageSession) load(id string, want stageSubject, ref bool) {
	s.retryReference = ""
	if ref {
		s.retryReference = id
	}
	if id == "" {
		s.problem = "未找到有效的 latest，请先运行 ./stage make"
		return
	}
	s.abort()
	if !ref {
		s.want = want
	}
	dir, err := os.MkdirTemp(s.host.env.Cache, "stage-")
	if err != nil {
		s.problem = err.Error()
		return
	}
	v := NewApp(s.host.env)
	v.postQ, v.win = s.host.postQ, s.host.win
	v.wt.showTicks = true
	p := &stagePane{App: v, session: s, id: id, dir: dir, reference: ref}
	v.pane = p
	s.pending, s.problem = p, ""
	evidence := map[string]string{}
	for _, r := range s.runs {
		if r.OK && r.Revision == id && r.Preview.Encounter != "" && evidence[r.Preview.Encounter] == "" {
			evidence[r.Preview.Encounter] = r.Name
		}
	}
	go func() {
		data := prepareStage(v.vd.ctx, v.env, s.root, id, dir, want, evidence)
		v.post(func() { p.ready(data) })
	}()
}

func (s *stageSession) retry() {
	if id := s.retryReference; id != "" && s.current != nil {
		s.load(id, s.current.data.Subject, true)
		return
	}
	s.load(s.selectedID(), s.want, false)
}

func (p *stagePane) fail(msg string) {
	s := p.session
	if p.reference || p == s.previous {
		s.retryReference = p.id
	} else {
		s.retryReference = ""
	}
	s.problem = p.id[:10] + " · " + msg
	s.host.logf("stage %s: %s", p.id, msg)
	if s.pending == p {
		s.abort()
	} else {
		p.playing = false
		p.reqKey = ""
	}
}

func (p *stagePane) ready(data stageData) {
	// If the selection disappeared, offer the new revision's subjects while
	// leaving the last good image on screen.
	if !p.reference && len(data.List) > 0 {
		p.session.list = data.List
	}
	if data.Error != "" {
		p.fail(data.Error)
		return
	}
	p.data = data
	p.token = 1
	if data.Replay != "" {
		bin := p.env.Director()
		if !bin.Found {
			p.fail(bin.Hint)
			return
		}
		p.model = &Model{Duration: data.Duration}
		shot := data.Shot
		if p.reference && p.session.current != nil {
			shot = p.session.current.data.Shot
		}
		p.startDirector(bin.Path, shot)
		p.begin()
		return
	}
	root, err := ParseJSON(data.Scene)
	if err != nil {
		p.fail(err.Error())
		return
	}
	p.model = BuildModel(root)
	p.base = &Snapshot{Root: root, Raw: data.Scene, BaseDir: p.dir}
	p.initView()
	for _, layer := range root.Get("x-layers").Items() {
		if key := "l:" + layer.Get("id").S(); p.model.ByKey[key] != nil {
			p.sel = key
			break
		}
	}
	p.source = &LoadRequest{Token: 1, Scene: data.Scene, CacheDir: p.dir, BaseDir: p.dir}
	p.vd.OnFailure = func(_ uint64, err error) { p.post(func() { p.fail(err.Error()) }) }
	p.vd.OnLoad = func(r LoadResult) {
		p.post(func() {
			if !r.OK {
				p.fail(loadIssue(r).Message)
				return
			}
			p.adapter = r.Adapter
			p.begin()
		})
	}
	p.vd.OnFrame = func(r FrameResult) { p.post(func() { p.receive(r) }) }
	p.vd.Load(*p.source)
}

func (p *stagePane) startDirector(bin, shot string) {
	if p.director != nil {
		p.director.cancel()
	}
	data := p.data
	d := newCombatPreview(bin, combatSrc{Replay: data.Replay, Stage: data.Stage, Visuals: data.Visuals}, shot, p.dir)
	p.director, p.busy, p.hasFrame = d, false, false
	go d.loop(previewIdle, func(r combatResult) {
		p.post(func() {
			if p.director != d {
				return
			}
			p.busy = false
			if r.err != nil {
				p.fail(r.err.Error())
				return
			}
			p.receive(FrameResult{Rev: 1, OK: true, Tick: float64(r.tick), Img: r.img, RoundMs: r.ms})
			p.requestFrame()
		})
	})
}

func (p *stagePane) begin() {
	s := p.session
	if p.model.Duration <= 0 {
		p.fail("无有效播放时长")
		return
	}
	p.accepted = 1
	p.rangeHi = p.model.Duration
	p.tick = p.data.Sample
	if s.current == nil && s.start.HasTick {
		p.tick = s.start.Tick
	}
	if p.director != nil {
		p.camMode = 1
	}
	if old := s.current; old != nil && old.data.Subject == p.data.Subject {
		p.copyView(old)
	}
	p.SetTick(p.tick)
}

func (p *stagePane) copyView(old *stagePane) {
	p.tick = math.Min(p.duration(), old.tick)
	p.orbit, p.camMode, p.camTouched = old.orbit, old.camMode, old.camTouched
	p.sel, p.wt.showTicks = old.sel, old.wt.showTicks
	p.vpW, p.vpH, p.vpScale = old.vpW, old.vpH, old.vpScale
	if p.model.ByKey[p.sel] == nil {
		p.sel = ""
	}
}

func (p *stagePane) receive(r FrameResult) {
	if !r.OK || r.Img == nil {
		msg := "无法显示画面"
		if len(r.Errors) > 0 {
			msg = r.Errors[0].Message
		}
		p.fail(msg)
		return
	}
	p.onFrame(r)
	s := p.session
	if s.pending != p {
		if s.current == p {
			s.syncReference()
		}
		return
	}
	if !p.reference && s.pin == "" {
		// The pointer may have advanced again while loading a model or replay.
		if id, err := stageLatest(s.root); err != nil || id != p.id {
			s.abort()
			s.started = false
			if err == nil {
				s.latest = id
				s.load(id, s.want, false)
				s.started = true
			}
			if err != nil {
				s.problem = err.Error()
			}
			return
		}
	}
	s.pending = nil
	s.retryReference = ""
	if p.reference {
		s.previous.release()
		s.previous, s.compare = p, true
		s.syncReference()
		return
	}
	old := s.current
	same := old != nil && old.data.Subject == p.data.Subject
	if same {
		p.copyView(old)
		p.playing = old.playing
		p.SetTick(p.tick)
	}
	if !same || old.id != p.id {
		s.previous.release()
		s.previous = nil
		if same && s.pin == "" && old.id != p.id {
			old.playing = false
			s.previous, old = old, nil
		} else {
			s.compare = false
		}
	}
	old.release()
	s.current, s.want = p, p.data.Subject
	s.syncReference()
	s.host.logf("stage active %s %s", p.id, p.data.Subject.label())
}

// Sync to the displayed frame, including animated cameras. A second draw
// isn't guaranteed after a resize, so use the completed frame's pixel size.
func (s *stageSession) syncReference() {
	active, ref := s.current, s.previous
	if !s.compare || ref == nil || active == nil || !active.hasFrame {
		return
	}
	if ref.director != nil && ref.director.shot != active.data.Shot {
		// Keep the prior replay and stage, but project both through the
		// current shot. A same-named camera can change between revisions.
		ref.startDirector(ref.director.bin, active.data.Shot)
	} else if ref.director == nil {
		cam := active.frame.Cam
		ref.syncedCam = &cam
		size := active.frame.Img.Bounds()
		ref.vpW, ref.vpH, ref.vpScale = float32(size.Dx()), float32(size.Dy()), 1
	}
	ref.SetTick(active.frame.Tick)
}

func (s *stageSession) toggleCompare() {
	if s.compare || s.previous != nil {
		s.compare = !s.compare
		s.syncReference()
		return
	}
	if id := s.predecessor(); id != "" {
		s.load(id, s.current.data.Subject, true)
	}
}

func (p *stagePane) requestReplay() {
	if p.busy {
		return
	}
	tick := min(int(p.tick), int(p.duration())-1)
	if p.hasFrame && int(p.frame.Tick) == tick {
		return
	}
	p.busy = true
	p.director.request <- combatRequest{tick: tick}
}

func (s *stageSession) title() string {
	if s.current != nil {
		return s.current.data.Title
	}
	return filepath.Base(s.root)
}
