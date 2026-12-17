package main

// QA 钩子：TICKSTAGE_QA_CMDS 指向一个只追加的 JSONL 命令文件，客户端每 100ms 读取新行并在主线程执行，
// 与界面按钮走同一套方法；事件与结果写到 TICKSTAGE_QA_LOG。不发送任何系统级鼠标、键盘事件。

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"sync"
	"time"

	"github.com/egoist/mygo"
)

type QA struct {
	a        *App
	cmdPath  string
	logPath  string
	mu       sync.Mutex
	logF     *os.File
	t0       time.Time
	waiters  []func()
	inflight sync.WaitGroup
}

func startQA(a *App) *QA {
	cmd := os.Getenv("TICKSTAGE_QA_CMDS")
	if cmd == "" {
		return nil
	}
	q := &QA{a: a, cmdPath: cmd, logPath: os.Getenv("TICKSTAGE_QA_LOG"), t0: time.Now()}
	if q.logPath != "" {
		f, err := os.OpenFile(q.logPath, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o644)
		if err == nil {
			q.logF = f
		}
	}
	go q.loop()
	return q
}

func (q *QA) write(v map[string]any) {
	v["ms"] = time.Since(q.t0).Milliseconds()
	b, _ := json.Marshal(v)
	q.mu.Lock()
	if q.logF != nil {
		q.logF.Write(append(b, '\n'))
	}
	q.mu.Unlock()
}

func (q *QA) event(msg string) { q.write(map[string]any{"event": msg}) }

func (q *QA) onFrame() {
	w := q.waiters
	q.waiters = nil
	for _, f := range w {
		f()
	}
}

func (q *QA) loop() {
	var off int64
	for {
		time.Sleep(100 * time.Millisecond)
		f, err := os.Open(q.cmdPath)
		if err != nil {
			continue
		}
		f.Seek(off, io.SeekStart)
		r := bufio.NewReader(f)
		for {
			line, err := r.ReadBytes('\n')
			if err != nil {
				break
			}
			off += int64(len(line))
			var c map[string]any
			if json.Unmarshal(line, &c) != nil {
				continue
			}
			done := make(chan struct{})
			q.a.post(func() { q.exec(c); close(done) })
			<-done
		}
		f.Close()
	}
}

func num(c map[string]any, k string) float64 {
	f, _ := c[k].(float64)
	return f
}

func str(c map[string]any, k string) string {
	s, _ := c[k].(string)
	return s
}

func (q *QA) exec(c map[string]any) {
	a := q.a
	name := str(c, "cmd")
	res := map[string]any{"cmd": name, "id": c["id"], "ok": true}
	if s := a.stage; s != nil {
		switch name {
		case "state":
			st := map[string]any{}
			if p := s.current; p != nil {
				st = p.stateJSON()
			}
			st["stage"] = s.state()
			res["state"] = st
			if path := str(c, "path"); path != "" {
				b, _ := json.MarshalIndent(st, "", "  ")
				_ = os.WriteFile(path, b, 0644)
			}
			q.write(res)
			return
		case "open", "home", "quit", "capture", "resize":
		case "stage_compare", "stage_select", "stage_pin", "stage_retry":
			switch name {
			case "stage_compare":
				s.toggleCompare()
			case "stage_select":
				s.load(s.selectedID(), stageSubject{Kind: str(c, "kind"), ID: str(c, "subject"), Take: str(c, "take")}, false)
			case "stage_pin":
				if id := str(c, "revision"); id == "" || stageID.MatchString(id) {
					s.pin = id
					s.load(s.selectedID(), s.want, false)
				} else {
					res["ok"] = false
				}
			case "stage_retry":
				s.load(s.selectedID(), s.want, false)
			}
			q.write(res)
			return
		case "orbit", "pan", "zoom", "scene_camera", "free_camera", "tick", "play", "pause", "select", "pick":
			if s.current == nil {
				res["ok"] = false
				q.write(res)
				return
			}
			a = s.current.App
		default:
			res["ok"], res["error"] = false, "Stage 版本只读"
			q.write(res)
			return
		}
	}
	if a.viewer != nil {
		switch name {
		case "orbit", "pan", "zoom", "scene_camera", "free_camera", "tick", "play", "pause", "state":
			a = a.viewer
		case "open", "home", "quit", "capture", "resize", "resource_info", "confirm":
		default:
			res["ok"], res["error"] = false, "交付预览只读"
			q.write(res)
			return
		}
	}
	switch name {
	case "resource_info":
		a.resourceInfo() // opens the offline notice only
	case "open":
		o := OpenOpts{Effect: str(c, "effect"), Variant: str(c, "variant"), Shot: str(c, "shot")}
		o.Revision = str(c, "revision")
		for _, key := range []string{"fx", "model", "encounter"} {
			if id := str(c, key); id != "" {
				o.Subject = stageSubject{Kind: key, ID: id, Take: str(c, "clip")}
			}
		}
		if _, ok := c["tick"]; ok {
			o.Tick, o.HasTick = num(c, "tick"), true
		}
		if err := a.OpenWith(str(c, "path"), o); err != nil {
			res["ok"], res["error"] = false, err.Error()
		}
	case "home":
		a.closeViewer()
		a.page = 0
	case "detail":
		a.EnterDetail()
	case "watch":
		a.LeaveDetail()
	case "tool":
		for i, n := range wsNames {
			if n == str(c, "ws") {
				a.openTool(Workspace(i))
			}
		}
	case "panels":
		on := c["on"] == true
		if str(c, "which") == "compare" {
			a.cb2.panels = on
		} else {
			a.cb.panels = on
		}
	case "start_page":
		a.startFilter = int(num(c, "page"))
	case "resize":
		a.win.SetContentSize(int(num(c, "w")), int(num(c, "h")))
	case "orbit":
		a.OrbitBy(num(c, "dx"), num(c, "dy"))
	case "pan":
		a.PanBy(num(c, "dx"), num(c, "dy"))
	case "zoom":
		a.ZoomBy(num(c, "f"))
	case "scene_camera":
		a.UseSceneCamera()
	case "free_camera":
		a.UseFreeCamera()
	case "select":
		a.Select(str(c, "key"))
	case "pick":
		a.Pick(num(c, "x"), num(c, "y"))
	case "expand":
		a.expanded[str(c, "key")] = true
	case "frame_selection":
		a.FrameSelection()
	case "tick":
		a.SetTick(num(c, "t"))
	case "play":
		if !a.playing {
			a.TogglePlay()
		}
	case "pause":
		if a.playing {
			a.TogglePlay()
		}
	case "edit":
		a.SetEdit(str(c, "ptr"), c["value"], str(c, "label"))
	case "save":
		a.Save()
	case "undo":
		a.UndoEdit()
	case "discard":
		a.DiscardEdits()
	case "keep_external":
		a.KeepExternal(str(c, "ptr"))
	case "keep_local":
		a.KeepLocal(str(c, "ptr"))
	case "trust":
		if a.doc != nil {
			a.TrustCurrent()
		}
	case "workspace":
		for i, n := range wsNames {
			if n == str(c, "ws") {
				a.SwitchWorkspace(Workspace(i))
			}
		}
	case "anim_tab":
		a.an.tab = int(num(c, "tab"))
	case "anim_channel":
		a.an.chanSel = int(num(c, "i"))
	case "rate":
		a.SetRate(num(c, "rate"))
	case "fx_left_tab":
		a.fx.leftTab = int(num(c, "tab"))
	case "precheck":
		a.Precheck()
	case "accept":
		if e := a.dl.accept[str(c, "feature")]; e != nil {
			e.On, e.Reason = true, str(c, "reason")
		} else {
			res["ok"], res["error"] = false, "no such feature"
		}
	case "deliver_filter":
		a.dl.filter = str(c, "cat")
	case "navigate":
		is := a.diagIssues()
		if i := int(num(c, "i")); i >= 0 && i < len(is) {
			a.Navigate(is[i])
		}
	case "package":
		a.dl.outDir = str(c, "dir")
		a.ConfirmPackage()
	case "confirm":
		if a.confirm != nil && a.confirm.WindowOnly {
			if str(c, "label") == "取消" {
				a.confirm = nil
			} else {
				res["ok"], res["error"] = false, "请在窗口内确认"
			}
			break
		}
		if a.confirm != nil {
			for _, b := range a.confirm.Buttons {
				if b.Label == str(c, "label") {
					a.confirm = nil
					b.Do()
					break
				}
			}
		}
	case "combat_replay":
		a.LoadReplay(str(c, "path"))
	case "combat_select":
		a.cb.sel = str(c, "actor")
	case "combat_seek":
		a.CombatSeek(num(c, "t"))
	case "combat_play":
		if !a.cb.playing {
			a.CombatTogglePlay()
		}
	case "combat_pause":
		if a.cb.playing {
			a.CombatTogglePlay()
		}
	case "combat_tab":
		a.cb.tab = int(num(c, "tab"))
	case "combat_shot":
		for _, p := range a.combatShots() {
			if shotName(p) == str(c, "name") {
				a.setCombatShot(p)
			}
		}
	case "compare_side":
		found := false
		for _, cd := range a.compareCands() {
			if cd.Title == str(c, "title") {
				a.SetCompareSide(int(num(c, "side")), cd)
				found = true
				break
			}
		}
		if !found {
			res["ok"], res["error"] = false, "no such candidate"
		}
	case "compare_seek":
		a.CompareSeek(num(c, "t"))
	case "compare_free_cam":
		a.cb2.camFree = c["on"] == true
		a.compareFrames()
	case "compare_orbit":
		a.cb2.orbit.Rotate(num(c, "dx"), num(c, "dy"))
		a.compareFrames()
	case "compare_tab":
		a.cb2.tab = int(num(c, "tab"))
	case "prop_tab":
		a.propTab = int(num(c, "tab"))
	case "capture":
		path := str(c, "path")
		q.inflight.Add(1)
		go func() {
			defer q.inflight.Done()
			png, err := a.win.CapturePage()
			r := map[string]any{"cmd": "capture_done", "id": c["id"], "path": path, "ok": err == nil}
			if err == nil {
				err = os.WriteFile(path, png, 0o644)
			}
			if err != nil {
				r["ok"], r["error"] = false, err.Error()
			}
			q.write(r)
		}()
	case "state":
		st := a.stateJSON()
		if p := str(c, "path"); p != "" {
			b, _ := json.MarshalIndent(st, "", "  ")
			_ = os.WriteFile(p, b, 0o644)
		}
		res["state"] = st
	case "quit":
		go func() {
			q.inflight.Wait()
			q.write(res)
			a.post(func() { mygo.App.Quit() })
		}()
		return
	default:
		res["ok"], res["error"] = false, fmt.Sprintf("unknown cmd %q", name)
	}
	q.write(res)
}

func (a *App) stateJSON() map[string]any {
	st := map[string]any{
		"page": a.page, "detail": a.detail, "camTouched": a.camTouched, "problemVisible": a.problemVisible(time.Now()), "sel": a.sel, "tick": a.tick, "playing": a.playing, "camMode": a.camMode,
		"token": a.token, "pending": len(a.pending), "queued": a.queued != nil,
		"orbit": a.orbit, "accepted": a.accepted, "frameRev": a.frame.Rev, "frameTick": a.frame.Tick,
		"frameCount": a.frameCount, "frameMedianMs": a.avgFrameMs(), "hasFrame": a.hasFrame,
		"edits": a.edits, "conflicts": a.conflicts, "extCount": a.extCount, "viewport": []float32{a.vpW, a.vpH},
		"frameCam": a.frame.Cam, "expanded": a.expanded, "reading": a.reading, "reqKey": a.reqKey, "staleFrames": a.staleFrames,
	}
	st["usesResources"] = a.usesResources
	if b := a.target; b != nil {
		st["page"] = 1
		st["delivery"] = map[string]any{"effect": b.effect, "effects": b.effects, "problem": b.problem, "partial": b.partial, "cacheHits": b.hits}
		if cf := b.host.confirm; cf != nil {
			st["confirm"] = map[string]any{"title": cf.Title, "body": cf.Body}
		}
	}
	if a.toast != nil {
		st["toast"] = a.toast.Text
	}
	st["workspace"] = a.ws.String()
	if a.confirm != nil {
		st["confirm"] = map[string]any{"title": a.confirm.Title, "body": a.confirm.Body}
	}
	if a.scan.Res != nil {
		peak, at := a.scanPeak()
		st["scan"] = map[string]any{"rev": a.scan.Rev, "samples": len(a.scan.Res.Samples), "peak": peak, "peakAt": at}
	}
	if a.dl.pre != nil || a.dl.preErr != "" || a.dl.packOK || a.dl.packErr != "" {
		acc := a.acceptList()
		var blocked []string
		for f := range a.dl.accept {
			blocked = append(blocked, f)
		}
		ready, why := a.packReady()
		d := map[string]any{"preErr": a.dl.preErr, "accepted": acc, "blocked": blocked, "ready": ready, "why": why,
			"packOK": a.dl.packOK, "packErr": a.dl.packErr, "packDir": a.dl.packDir, "packLog": a.dl.packLog}
		if a.dl.pre != nil {
			d["ok"], d["status"], d["errors"] = a.dl.pre.OK, a.dl.pre.Report.Status, len(a.dl.pre.Errors)
		}
		var issues []string
		for _, is := range a.diagIssues() {
			issues = append(issues, is.Sev+" "+is.Cat+" "+is.ObjKey+" "+is.Title)
		}
		d["issues"] = issues
		st["deliver"] = d
	}
	if a.cb.rp != nil {
		cb := map[string]any{"replay": a.cb.rp.ID, "sel": a.cb.sel, "tick": a.cb.tick, "playing": a.cb.playing,
			"imgTick": a.cb.imgTick, "shot": shotName(a.cb.imgShot), "renderMs": a.cb.renderMs, "renderErr": a.cb.renderErr,
			"visuals": a.cb.src.Visuals, "stage": a.cb.src.Stage}
		if a.cb.val != nil {
			cb["instances"], cb["diagnostics"] = len(a.cb.val.Instances), len(a.cb.val.Diagnostics)
		}
		if u := a.unitAt(a.cb.sel, a.cb.tick); u != nil {
			cb["unit"] = u
		}
		st["combat"] = cb
	}
	var sides []any
	for _, sd := range a.cb2.sides {
		if sd == nil {
			sides = append(sides, nil)
			continue
		}
		sides = append(sides, map[string]any{"title": sd.cand.Title, "variant": sd.cand.Doc.Variant, "local": sd.cand.Local,
			"loaded": sd.loaded, "err": sd.err, "frameTick": sd.fTick, "reqKey": sd.reqKey})
	}
	if sides != nil {
		cmp := map[string]any{"sides": sides, "tick": a.cb2.tick, "camFree": a.cb2.camFree}
		if cs := a.compareDiff(); cs != nil {
			cmp["diffObjs"] = cs.Order
		}
		st["compare"] = cmp
	}
	if a.doc != nil {
		st["doc"] = map[string]any{"path": a.doc.Path, "kind": a.doc.Kind.String(), "title": a.doc.Title, "variant": a.doc.Variant}
	}
	if a.base != nil {
		st["baseRev"] = a.base.Rev
		st["baseSha"] = sha(a.base.Raw)
		st["warnings"] = len(a.base.Warnings)
	}
	if a.problem != nil {
		st["problem"] = a.problem
	}
	if a.changes != nil {
		objs := map[string]any{}
		for k, v := range a.changes.Objs {
			objs[k] = v
		}
		st["changes"] = map[string]any{"summary": a.changes.Summary, "objs": objs, "params": a.changes.Params}
	}
	if a.model != nil {
		var vis []string
		for _, n := range a.visibleNodes() {
			vis = append(vis, n.Key)
		}
		st["visible"] = vis
		st["displays"] = len(a.model.Displays)
		st["duration"] = a.model.Duration
	}
	if a.hasFrame && a.sel != "" && a.model != nil {
		if n := a.model.ByKey[a.sel]; n != nil {
			var ds []DisplayState
			want := map[string]bool{}
			for _, id := range n.Members {
				want[id] = true
			}
			for _, d := range a.frame.Disp {
				if want[d.ID] {
					ds = append(ds, d)
				}
			}
			if len(ds) > 3 {
				ds = ds[:3]
			}
			st["selDisplays"] = ds
		}
	}
	return st
}

func (s *stageSession) state() map[string]any {
	st := map[string]any{"latest": s.latest, "pin": s.pin, "problem": s.problem, "loading": s.pending != nil, "compare": s.compare, "previous": s.predecessor()}
	if p := s.current; p != nil {
		st["rendered"] = p.hasFrame && !p.busy && p.frame.Key == p.reqKey
		st["revision"], st["subject"], st["evidence"], st["seed"] = p.id, p.data.Subject, p.data.Evidence, p.data.Seed
	}
	if len(s.runs) > 0 {
		st["lastRun"] = s.runs[0]
	}
	if s.compare && s.previous != nil {
		st["sameSize"] = s.previous.frame.Img.Bounds() == s.current.frame.Img.Bounds()
		st["previousTick"], st["previousCamera"], st["changes"] = s.previous.frame.Tick, s.previous.frame.Cam, s.changedFiles()
	}
	return st
}
