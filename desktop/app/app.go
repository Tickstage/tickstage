package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/egoist/mygo"
	"github.com/egoist/mygo/ui"
)

type loadKind int

const (
	loadInitial loadKind = iota
	loadExternal
	loadLocal
	loadSelf
)

type pendingLoad struct {
	snap *Snapshot
	kind loadKind
	gen  uint64
	read uint64
	src  *LoadRequest
	edit *Edit // loadLocal：触发这次载入的修改
}

type Toast struct {
	Text  string
	Error bool
	At    time.Time
}

type App struct {
	env *Env
	win *mygo.Window
	vd  *Viewd

	page   int // 0 启动页，1 作品
	ws     Workspace
	detail bool // false：只看作品（默认）；true：进阶编辑（六个工作区）

	confirm       *Confirm
	preparing     bool
	viewer        *App // Independent read-only viewport, never replaces the editing document.
	target        *bundleView
	stage         *stageSession
	pane          *stagePane
	usesResources bool

	// 文档
	doc          *Doc
	base         *Snapshot
	pending      map[uint64]*pendingLoad // 仅一份已送出、等待 UI 处理回执的快照
	queued       *pendingLoad            // 合并后的意图，尚未生成预览数据
	source       *LoadRequest            // 当前画面对应的不可变输入
	docGen       uint64
	readSeq      uint64
	switching    bool
	saveFor      uint64 // 用户要求保存、但仍在等待校验的那一次修改
	invalidLocal bool
	closed       bool
	token        uint64
	accepted     uint64 // 已在界面生效的场景修订（渲染帧必须与之一致）
	edits        []Edit
	editUndo     [][]Edit
	conflicts    []Conflict
	problem      *Problem
	changes      *ChangeSet
	changeN      int
	extCount     int
	lastExtAt    time.Time
	eff          []byte
	effRoot      *JNode
	model        *Model
	warnings     []Issue
	reading      bool
	rereadWant   *loadKind
	adapter      string

	// 监视
	watchMu   sync.Mutex
	watch     []string
	known     map[string]fileSig
	watchGen  int
	watchDeps []string

	// 视图状态（重载从不改动）
	sel          string
	expanded     map[string]bool
	orbit        Orbit
	camMode      int // 0 自由相机，1 作品机位
	tick         float64
	playing      bool
	playT0       time.Time
	playFrom     float64
	rangeLo      float64
	rangeHi      float64
	panMode      bool
	camTouched   bool
	startTick    float64
	hasStartTick bool // 用户拖过视角（观看界面据此显示「回到作品机位」）
	showMark     bool
	showChg      bool
	propTab      int

	// 帧
	bitmap      *ui.Bitmap
	frame       FrameResult
	hasFrame    bool
	frameErr    []Issue
	reqKey      string
	vpW, vpH    float32
	vpScale     float32
	frameMs     []float64
	vdFailure   string
	vdFailAt    time.Time
	frameCount  int
	staleFrames int

	drafts map[string]string

	toast *Toast

	winW      float32
	winTitle  string
	winEdited bool

	qa *QA

	ed  editorUI
	wt  watchUI
	an  animUI
	fx  fxUI
	dl  deliverState
	cb  combatState
	cb2 compareState

	// 分析：独立 viewd 逐 tick 求值；分层报告来自渲染端载入结果
	ana          *Viewd
	scan         scanState
	layerReports []LayerReport
	playRate     float64

	postQ chan func() // 无窗口测试时代替 win.Update

	// 启动页
	startFilter int
	thumbs      map[string]*ui.Bitmap
	thumbVD     *Viewd
	thumbQueue  []string
	thumbBusy   bool
	thumbTokens map[uint64]string
	thumbErr    map[string]string
	newName     string
	thumbsOff   bool // 无窗口测试不渲染启动页缩略图
}

func NewApp(env *Env) *App {
	a := &App{
		env:         env,
		pending:     map[uint64]*pendingLoad{},
		expanded:    map[string]bool{"scene": true},
		known:       map[string]fileSig{},
		drafts:      map[string]string{},
		showMark:    true,
		showChg:     true,
		thumbs:      map[string]*ui.Bitmap{},
		thumbTokens: map[uint64]string{},
		thumbErr:    map[string]string{},
		orbit:       Orbit{Target: V3{0, 1, 0}, Dist: 12, Yaw: 0, Pitch: 20, Fov: 50},
	}
	a.vd = NewViewd(env.ViewdBin)
	a.vd.OnLoad = func(r LoadResult) {
		a.post(func() {
			if a.target != nil {
				a.bundleLoaded(r)
				return
			}
			a.onLoad(r)
		})
	}
	a.vd.OnFrame = func(r FrameResult) { a.post(func() { a.onFrame(r) }) }
	a.vd.OnFailure = func(token uint64, err error) {
		a.post(func() {
			if a.target != nil {
				if a.target.host.viewer == a && token == a.token {
					a.target.problem = previewRepair
					a.playing = false
				}
				return
			}
			if a.pending[token] != nil {
				a.onLoad(LoadResult{Token: token, Errors: []Issue{{Code: "renderer", Message: err.Error()}}})
				return
			}
			if token == a.accepted && !a.switching && len(a.pending) == 0 {
				a.renderFailure(err.Error())
			}
		})
	}
	return a
}

func (a *App) renderFailure(msg string) {
	if a.vdFailure == "" {
		a.vdFailAt = time.Now()
	}
	a.vdFailure = msg
	a.playing = false
	a.reqKey = ""
	a.logf("viewd: %s", msg)
}

// Close 在 UI 线程调用。先停止新任务并等侧车收回在途文件，再释放未消费回执的所有权。
func (a *App) Close() {
	if a.closed {
		return
	}
	a.closed = true
	a.clearCombatPreview()
	a.stopValidation()
	a.setWatch(nil, nil)
	a.closeViewer()
	a.vd.Close()
	a.cb.work.Wait()
	if a.thumbVD != nil {
		a.thumbVD.Close()
	}
	delete(thumbAuxes, a)
	if a.ana != nil {
		a.ana.Close()
	}
	a.closeCompare()
	a.pending, a.queued, a.source, a.rereadWant = nil, nil, nil, nil
	a.reading = false
}

func (a *App) post(fn func()) {
	run := func() {
		if !a.closed {
			fn()
		}
	}
	if a.win != nil {
		a.win.Update(run)
	} else if a.postQ != nil {
		select {
		case a.postQ <- run:
		case <-a.vd.ctx.Done():
		}
	}
}

func (a *App) logf(format string, args ...any) {
	msg := fmt.Sprintf(format, args...)
	if a.qa != nil {
		a.qa.event(msg)
	}
}

func (a *App) notify(text string, isErr bool) {
	a.toast = &Toast{Text: text, Error: isErr, At: time.Now()}
	a.logf("toast: %s", text)
}

// ---- 打开 ----

func detectDoc(path string) (*Doc, error) {
	if root, _ := stageLocation(path); root != "" {
		return nil, fmt.Errorf("请用只读预览打开 Stage 工作区")
	}
	abs, err := filepath.Abs(path)
	if err != nil {
		return nil, err
	}
	st, err := os.Stat(abs)
	if err != nil {
		return nil, err
	}
	if st.IsDir() {
		if fileExists(filepath.Join(abs, "tickstage.project.json")) {
			return &Doc{Kind: SrcProject, Path: abs, Title: filepath.Base(abs)}, nil
		}
		if fileExists(filepath.Join(abs, "scene.json")) {
			return &Doc{Kind: SrcScene, Path: filepath.Join(abs, "scene.json"), Title: filepath.Base(abs)}, nil
		}
		return nil, fmt.Errorf("%s 里没有 tickstage.project.json 或 scene.json", abs)
	}
	switch strings.ToLower(filepath.Ext(abs)) {
	case ".json":
		if filepath.Base(abs) == "tickstage.project.json" {
			return &Doc{Kind: SrcProject, Path: filepath.Dir(abs), Title: filepath.Base(filepath.Dir(abs))}, nil
		}
		return &Doc{Kind: SrcScene, Path: abs, Title: strings.TrimSuffix(filepath.Base(abs), ".json")}, nil
	case ".ts", ".mts":
		return &Doc{Kind: SrcScript, Path: abs, Title: strings.TrimSuffix(filepath.Base(abs), filepath.Ext(abs))}, nil
	}
	return nil, fmt.Errorf("不支持的文件类型：%s", filepath.Base(abs))
}

// OpenOpts：外部命令直接指定的变体、机位与时间（都可省略）。
type OpenOpts struct {
	Subject  stageSubject
	Revision string
	Effect   string
	Variant  string
	Shot     string
	Tick     float64
	HasTick  bool
}

func (a *App) Open(path string) error { return a.OpenWith(path, OpenOpts{}) }

// isReplay：studio.replay 回放（按约定文件名或文件头识别）。
func isReplay(path string) bool {
	if strings.HasSuffix(strings.ToLower(path), ".replay.json") {
		return true
	}
	if !strings.EqualFold(filepath.Ext(path), ".json") {
		return false
	}
	f, err := os.Open(path)
	if err != nil {
		return false
	}
	defer f.Close()
	head := make([]byte, 512)
	n, _ := f.Read(head)
	return strings.Contains(string(head[:n]), `"studio.replay"`)
}

// OpenReplay 直接进入战斗回放；配套的 visuals / stage 按约定自动配对。
func (a *App) OpenReplay(path string) {
	abs, _ := filepath.Abs(path)
	a.LoadReplay(abs)
	a.detail = true
	a.SwitchWorkspace(WsCombat)
	a.page = 1
}

func (a *App) OpenWith(path string, o OpenOpts) error {
	if root, pin := stageLocation(path); root != "" {
		err := a.openStage(root, pin, o)
		if err != nil {
			a.notify(err.Error(), true)
		}
		return err
	}
	if o.Subject.Kind != "" || o.Revision != "" {
		err := fmt.Errorf("请打开已运行 stage make 的工作区")
		a.notify(err.Error(), true)
		return err
	}
	if dir := bundleDir(path); dir != "" {
		a.openBundle(dir, o)
		return nil
	}
	if o.Effect != "" {
		err := fmt.Errorf("--effect 需要交付包目录")
		a.notify(err.Error(), true)
		return err
	}
	if isReplay(path) {
		a.closeViewer()
		a.OpenReplay(path)
		return nil
	}
	d, err := detectDoc(path)
	if err != nil {
		a.notify(err.Error(), true)
		return err
	}
	a.closeViewer()
	if o.Variant != "" {
		d.Variant = o.Variant
	}
	if o.Shot != "" {
		d.Shot = o.Shot
		if d.Variant == "" {
			d.Variant = "default"
		}
	}
	if a.doc != nil && (d.Path != a.doc.Path || o.Variant != "" || o.Shot != "") {
		a.settleDrafts()
	}
	if a.doc != nil && d.Path == a.doc.Path && (o.Variant != "" || o.Shot != "") && (d.Variant != a.doc.Variant || d.Shot != a.doc.Shot) && len(a.edits) == 0 {
		a.page = 1
		a.switchVariant(d.Variant, d.Shot)
		if o.HasTick {
			a.SetTick(o.Tick)
		}
		return nil
	}
	if a.doc != nil && d.Path == a.doc.Path {
		a.resume()
		if o.HasTick {
			a.SetTick(o.Tick)
		}
		return nil
	}
	if a.doc != nil && len(a.edits) > 0 {
		a.guardUnsaved("打开「" + d.Title + "」")
		a.notify("当前作品有未保存的本地修改，先保存或放弃后再打开其他作品", true)
		return fmt.Errorf("unsaved edits")
	}
	a.newGeneration()
	a.doc = d
	a.source, a.frame, a.reqKey = nil, FrameResult{}, ""
	a.bitmap = nil
	a.base, a.eff, a.effRoot, a.model = nil, nil, nil, nil
	a.edits, a.editUndo, a.conflicts, a.problem, a.changes = nil, nil, nil, nil, nil
	a.warnings, a.hasFrame, a.frameErr, a.accepted = nil, false, nil, 0
	a.sel, a.expanded = "", map[string]bool{"scene": true}
	a.tick, a.playing, a.rangeLo, a.rangeHi = 0, false, 0, 0
	a.camMode, a.camTouched = 0, false
	a.extCount = 0
	a.page = 1
	a.detail = false
	a.wt = watchUI{}
	a.startTick, a.hasStartTick = o.Tick, o.HasTick
	if !a.ws.needsDoc() {
		a.ws = WsLayout
	}
	a.resetDocDerived()
	a.setWatch(nil, nil)
	a.reload(loadInitial)
	a.env.AddRecent(RecentItem{Path: d.Path, Title: d.Title, Kind: d.Kind.String()})
	a.logf("open %s (%s)", d.Path, d.Kind)
	return nil
}

// resume 回到已打开的同一作品：不重读、不重置。本地修改、冲突、撤销、相机、播放头、选中都保留；
// 离开期间磁盘若有变化，按外部修改载入。
func (a *App) resume() {
	a.page = 1
	if !a.ws.needsDoc() {
		a.ws = WsLayout
	}
	a.watchMu.Lock()
	stale := false
	for _, f := range append(append([]string(nil), a.watch...), a.watchDeps...) {
		s, ok := sigOf(f)
		k, had := a.known[f]
		if ok != had || (ok && (s.Size != k.Size || !s.MTime.Equal(k.MTime))) {
			stale = true
			if ok {
				a.known[f] = s
			}
		}
	}
	a.watchMu.Unlock()
	if stale || (a.vdFailure != "" && !a.reading && len(a.pending) == 0) {
		a.reload(loadExternal)
	}
	a.logf("resume %s stale=%v edits=%d", a.doc.Path, stale, len(a.edits))
}

// ---- 读取 / 载入 ----

// 路径相同也可能已切换变体、机位，或离开后再回来。旧请求仍由原回执收尾，
// 但不能再提交基线、错误或相机，也不能把旧的重读意图带进新文档。
func (a *App) newGeneration() {
	a.docGen++
	a.queued, a.rereadWant = nil, nil
	a.switching, a.invalidLocal, a.saveFor = false, false, 0
	a.vdFailure, a.vdFailAt = "", time.Time{}
}

func (a *App) reload(kind loadKind) {
	if a.closed || a.doc == nil {
		return
	}
	if a.reading {
		a.rereadWant = &kind
		return
	}
	a.reading = true
	d, gen := *a.doc, a.docGen
	watchBefore := a.currentWatch()
	if d.Kind != SrcProject {
		watchBefore = append(watchBefore, d.Path)
	}
	sigsBefore := map[string]fileSig{}
	for _, f := range watchBefore {
		if s, ok := sigOf(f); ok {
			sigsBefore[f] = s
		}
	}
	go func() {
		r := readSnapshot(d, a.env)
		a.post(func() { a.onRead(r, kind, sigsBefore, gen) })
	}()
}

func (a *App) onRead(r readResult, kind loadKind, sigsBefore map[string]fileSig, gen uint64) {
	a.reading = false
	// 必须先接力，再判断这次读取是否已经过期。始终只运行一个读取任务。
	if want := a.rereadWant; want != nil {
		a.rereadWant = nil
		a.reload(*want)
		return
	}
	if a.closed || gen != a.docGen || a.doc == nil || r.doc.Path != a.doc.Path {
		return
	}
	a.readSeq++
	nd := r.doc
	a.doc = &nd
	// 记住读取时的文件签名：之后签名再变才算新的外部写入。
	known := map[string]fileSig{}
	for _, f := range r.watch {
		if s, ok := sigsBefore[f]; ok {
			known[f] = s
		} else if s, ok := sigOf(f); ok {
			known[f] = s
		}
	}
	if r.snap != nil {
		for f, s := range r.snap.Files {
			if before, ok := sigsBefore[f]; ok {
				// 合成或读文件期间发生的下一次保存不能算进本次基线。
				before.Hash = s.Hash
				r.snap.Files[f] = before
			} else {
				known[f] = s
			}
		}
	}
	a.setWatch(r.watch, known)

	if r.problem != nil {
		// 新文件只写了一半。未发送的旧磁盘版本失效，但不能连同最新编辑一起丢弃。
		if a.queued != nil && a.queued.kind != loadLocal {
			if a.base == nil {
				a.queued = nil
			} else {
				a.queued.kind, a.queued.snap = loadLocal, nil
			}
		}
		if a.problem == nil || a.problem.Message != r.problem.Message || a.problem.Line != r.problem.Line {
			if a.problem != nil {
				r.problem.Since = a.problem.Since // 持续出错从第一次算起
			}
			a.problem = r.problem
		}
		a.logf("problem: %s:%d:%d %s", filepath.Base(r.problem.File), r.problem.Line, r.problem.Col, r.problem.Message)
	} else if r.snap != nil {
		a.enqueueLoad(&pendingLoad{snap: r.snap, kind: kind, read: a.readSeq})
	}
}

// 每次编辑仍有独立的撤销步。只合并预览工作，直到上一份载入回执抵达才
// 在最新基线上应用当前 edits，避免拖动时反复生成、排队持有整份场景。
func (a *App) enqueueLoad(p *pendingLoad) {
	if a.closed {
		return
	}
	a.token++
	if p.kind == loadLocal && a.queued != nil && a.queued.kind != loadLocal {
		a.queued.edit = p.edit // 未发送的磁盘版本必须一起校验
	} else {
		p.gen = a.docGen
		a.queued = p
	}
	a.flushLoad()
}

func (a *App) flushLoad() {
	p := a.queued
	if p == nil || len(a.pending) != 0 || a.closed {
		return
	}
	a.queued = nil
	if p.kind == loadLocal {
		p.snap = a.base // 在途磁盘版本可能刚刚通过校验
	} else {
		p.snap.Rev = a.token
	}
	eff, _ := applyEdits(p.snap.Raw, a.edits)
	p.src = &LoadRequest{Token: a.token, Scene: eff, CacheDir: a.env.Cache, BaseDir: p.snap.BaseDir}
	if hasItemTracks(eff) {
		p.src.Visuals = &a.env.visuals
	}
	a.pending[a.token] = p
	a.reqKey = ""
	a.vd.Load(*p.src)
}

func (a *App) onLoad(r LoadResult) {
	p := a.pending[r.Token]
	if p == nil {
		return
	}
	delete(a.pending, r.Token)
	defer a.flushLoad()
	if p.gen != a.docGen {
		return
	}
	if p.kind != loadLocal && p.read != a.readSeq {
		// 新读取可能在解析阶段就失败了，没有后续 load 来恢复画面。
		if a.queued == nil && a.base != nil {
			a.applyLocal(nil)
		}
		return
	}
	if r.Token != a.token {
		// 只有本地修改在等待时才接纳这份磁盘基线。更新的读取、同路径
		// 重新打开和切换变体均不能由旧回执触发一次新的 applyLocal。
		if p.kind != loadLocal && a.queued != nil && a.queued.kind == loadLocal {
			if r.OK {
				a.adoptBase(p, r)
			} else {
				// 在途校验失败可能来自已被覆盖的旧编辑。用最新修改校验一次，
				// 只有这次的结果才能显示错误或撤回编辑。
				a.queued.kind, a.queued.snap, a.queued.read = p.kind, p.snap, p.read
			}
		}
		return
	}
	if r.Adapter != "" {
		a.adapter = r.Adapter
	}
	if !r.OK {
		iss := loadIssue(r)
		if iss.Code == "cache" || iss.Code == "renderer" {
			// 系统故障不能当成字段无效，更不能删除用户的编辑。
			a.renderFailure(iss.Message)
			a.notify(iss.Message, true)
			return
		}
		if p.kind == loadLocal {
			// 仅在上一步确实是已通过校验的场景时自动撤销。若一次合并了
			// 多个字段，不能把更早的错误归给最后一个有效输入。
			if p.edit != nil && len(a.editUndo) > 0 && a.previousEditValid() {
				a.UndoEdit() // 恢复同一字段上一笔值，以及被整项替换合并的子字段
				a.notify(fmt.Sprintf("「%s」的新值无效，已撤回：%s", p.edit.Label, iss.Message), true)
				return
			}
			a.invalidLocal = true
			a.notify("本地修改未通过校验，请修正或撤销后再保存："+iss.Message, true)
		} else {
			a.loadProblem(r)
			if a.base != nil && len(a.edits) != 0 {
				a.applyLocal(p.edit)
				return
			}
		}
		a.requestFrame()
		return
	}
	if p.kind != loadLocal {
		a.adoptBase(p, r)
		// 项目页的缩略图跟着磁盘最新版本重画。
		delete(a.thumbs, a.doc.Path)
		delete(a.thumbErr, a.doc.Path)
	}
	a.invalidLocal = false
	a.usesResources = r.UsesResources
	a.source, a.eff = p.src, p.src.Scene
	a.effRoot, _ = ParseJSON(a.eff)
	a.model = BuildModel(a.effRoot)
	if a.model.Duration > 0 {
		if a.rangeHi == 0 || a.rangeHi > a.model.Duration {
			a.rangeHi = a.model.Duration
		}
		if a.tick > a.model.Duration {
			a.tick = a.model.Duration
		}
	}
	a.accepted = r.Token
	a.layerReports = r.Layers
	a.reqKey = ""
	a.requestFrame()
	if r.Token == a.saveFor {
		a.saveFor = 0
		a.Save()
	}
	if a.ws == WsFx || a.ws == WsDeliver {
		a.ensureScan()
	}
}

func (a *App) previousEditValid() bool {
	previous, _ := applyEdits(a.base.Raw, a.editUndo[len(a.editUndo)-1])
	return bytes.Equal(previous, a.eff)
}

func loadIssue(r LoadResult) Issue {
	if len(r.Errors) > 0 {
		return r.Errors[0]
	}
	return Issue{Code: "invalid", Message: "场景校验失败"}
}

func (a *App) loadProblem(r LoadResult) {
	iss := loadIssue(r)
	msg := iss.Message
	if iss.Path != "" {
		msg = iss.Path + "：" + msg
	}
	since := time.Now()
	if a.problem != nil {
		since = a.problem.Since
	}
	a.problem = &Problem{File: a.doc.Path, Message: msg, Hint: iss.Hint, Stage: "validate", Since: since}
	a.logf("problem: validate %s", msg)
}

// adoptBase 让一份通过校验的磁盘快照成为新的 base，并计算与旧 base 的差异。
func (a *App) adoptBase(p *pendingLoad, r LoadResult) {
	{
		old := a.base
		a.base = p.snap
		a.switching = false
		a.base.Warnings, a.base.Deps = r.Warnings, nil
		for _, d := range r.Deps {
			if !filepath.IsAbs(d) {
				d = filepath.Join(r.Root, d)
			}
			a.base.Deps = append(a.base.Deps, d)
		}
		a.setDeps(a.base.Deps)
		a.warnings = r.Warnings
		a.problem = nil
		if p.kind == loadExternal && old != nil {
			cs := diffSnapshots(old.Root, a.base.Root, old.Raw)
			a.extCount++
			a.lastExtAt = time.Now()
			if !cs.Empty() {
				a.changes = cs
				a.changeN++
				a.logf("external change #%d applied rev=%d: %s", a.extCount, r.Token, cs.Summary)
			} else {
				a.logf("external save #%d applied rev=%d: no content change", a.extCount, r.Token)
			}
		} else if p.kind == loadSelf && old != nil {
			a.changes = nil
			a.logf("saved and reloaded rev=%d", r.Token)
		} else {
			a.logf("loaded rev=%d %s", r.Token, a.doc.Title)
			if old == nil && a.base.Root != nil {
				a.initView()
			}
			if t := strings.TrimSpace(a.base.Title); t != "" && t != a.doc.Title {
				a.env.AddRecent(RecentItem{Path: a.doc.Path, Title: t, Kind: a.doc.Kind.String()})
			}
		}
		a.checkConflicts()
	}
}

func jsonText(v any) string {
	b, err := json.Marshal(v)
	if err != nil {
		return fmt.Sprint(v)
	}
	return string(b)
}

// initView 在首次载入时把自由相机放到作品机位，之后外部修改不再动它。
func (a *App) initView() {
	cam := a.base.Root.Get("camera")
	pose := CamPose{Eye: [3]float64{0, 6, 14}, Target: [3]float64{0, 1, 0}, Fov: 50}
	if v, ok := cam.At("/pose/eye").Vec(); ok && len(v) == 3 {
		copy(pose.Eye[:], v)
	} else if v, ok := cam.Get("eye").Vec(); ok && len(v) == 3 {
		copy(pose.Eye[:], v)
	}
	if v, ok := cam.At("/pose/target").Vec(); ok && len(v) == 3 {
		copy(pose.Target[:], v)
	} else if v, ok := cam.Get("target").Vec(); ok && len(v) == 3 {
		copy(pose.Target[:], v)
	}
	if f, ok := cam.Get("fov").F(); ok {
		pose.Fov = f
	} else if f, ok := cam.At("/pose/fov").F(); ok {
		pose.Fov = f
	}
	if !a.camTouched {
		a.orbit = OrbitFrom(pose)
	}
	// 作品机位有动画时默认跟随它，看到的就是作者设计的镜头；拖动视口即转为自由相机。
	if !a.camTouched && cam.Get("keyframes").Len() > 0 {
		a.camMode = 1
	}
	d, _ := a.base.Root.Get("durationTicks").F()
	a.rangeLo, a.rangeHi = 0, d
	a.tick = math.Round(d / 2)
	if a.hasStartTick {
		a.tick = math.Max(0, math.Min(d, a.startTick))
		a.hasStartTick = false
	}
}

func (a *App) checkConflicts() {
	if a.base == nil {
		return
	}
	var out []Conflict
	for i := range a.edits {
		e := &a.edits[i]
		now := a.base.Root.At(e.Ptr).Text(a.base.Raw)
		if now != e.Orig {
			local := fmt.Sprint(jsonText(e.Value))
			out = append(out, Conflict{Ptr: e.Ptr, Label: e.Label, Local: local, External: now})
		}
	}
	if len(out) > 0 {
		a.logf("conflict: %d field(s) changed both locally and externally", len(out))
	}
	a.conflicts = out
}

// ---- 本地修改 ----

func (a *App) editable() bool {
	return a.doc != nil && a.base != nil && a.doc.Kind != SrcScript
}

func (a *App) SetEdit(ptr string, value any, label string) {
	if !a.editable() {
		a.notify("脚本生成的场景只读：请修改脚本源码", true)
		return
	}
	orig := a.base.Root.At(ptr)
	if orig == nil {
		a.notify("找不到 "+ptr, true)
		return
	}
	origText := orig.Text(a.base.Raw)
	val := jsonText(value)
	for _, e := range a.edits {
		if e.Ptr == ptr && jsonText(e.Value) == val {
			return // 同值重复提交（如回车后又失焦）不产生新的撤销步
		}
	}
	a.editUndo = append(a.editUndo, append([]Edit(nil), a.edits...))
	a.dropEdit(ptr)
	// 整体替换 ptr 时，其下按下标等记录的旧修改已包含在新值里（新值取自含本地修改的场景），一并合并掉，
	// 避免关键帧数组增删后，旧的 …/keyframes/<i>/… 修改按新下标错位。
	a.dropUnder(ptr)
	var e *Edit
	if val != origText {
		a.edits = append(a.edits, Edit{Ptr: ptr, Value: value, Orig: origText, Label: label})
		e = &a.edits[len(a.edits)-1]
	}
	a.resolveConflict(ptr)
	a.logf("edit %s = %s", ptr, val)
	a.applyLocal(e)
}

func (a *App) dropEdit(ptr string) {
	out := a.edits[:0]
	for _, e := range a.edits {
		if e.Ptr != ptr {
			out = append(out, e)
		}
	}
	a.edits = out
}

func (a *App) dropUnder(ptr string) {
	out := a.edits[:0]
	for _, e := range a.edits {
		if !strings.HasPrefix(e.Ptr, ptr+"/") {
			out = append(out, e)
		}
	}
	a.edits = out
	cs := a.conflicts[:0]
	for _, c := range a.conflicts {
		if !strings.HasPrefix(c.Ptr, ptr+"/") {
			cs = append(cs, c)
		}
	}
	a.conflicts = cs
}

func (a *App) resolveConflict(ptr string) {
	out := a.conflicts[:0]
	for _, c := range a.conflicts {
		if c.Ptr != ptr {
			out = append(out, c)
		}
	}
	a.conflicts = out
}

func (a *App) applyLocal(e *Edit) {
	if a.base == nil {
		return
	}
	var ec *Edit
	if e != nil {
		cp := *e
		ec = &cp
	}
	a.enqueueLoad(&pendingLoad{kind: loadLocal, edit: ec})
}

func (a *App) UndoEdit() {
	if len(a.editUndo) == 0 {
		return
	}
	a.edits = a.editUndo[len(a.editUndo)-1]
	a.editUndo = a.editUndo[:len(a.editUndo)-1]
	a.checkConflicts()
	a.logf("undo local edit (%d left)", len(a.edits))
	a.applyLocal(nil)
}

func (a *App) DiscardEdits() {
	if len(a.edits) == 0 {
		return
	}
	a.editUndo = append(a.editUndo, append([]Edit(nil), a.edits...))
	a.edits, a.conflicts = nil, nil
	a.logf("discard local edits")
	a.applyLocal(nil)
}

// KeepExternal 冲突时采用外部值（丢掉本地这项修改）。
func (a *App) KeepExternal(ptr string) {
	a.dropEdit(ptr)
	a.resolveConflict(ptr)
	a.logf("conflict %s: keep external", ptr)
	a.applyLocal(nil)
}

// KeepLocal 冲突时保留本地值（之后保存会覆盖外部值）。
func (a *App) KeepLocal(ptr string) {
	for i := range a.edits {
		if a.edits[i].Ptr == ptr {
			a.edits[i].Orig = a.base.Root.At(ptr).Text(a.base.Raw)
		}
	}
	a.resolveConflict(ptr)
	a.logf("conflict %s: keep local", ptr)
}

func (a *App) Save() {
	if a.doc == nil || len(a.edits) == 0 {
		return
	}
	if len(a.pending) != 0 {
		a.saveFor = a.token
		return
	}
	if a.invalidLocal {
		a.notify("本地修改未通过校验，请修正或撤销后再保存", true)
		return
	}
	if a.switching {
		a.notify("变体或机位还未载入成功，请等待预览更新后再保存", true)
		return
	}
	if len(a.conflicts) > 0 {
		a.notify("还有外部与本地同时修改的字段，请先在属性面板里选择保留哪一份", true)
		return
	}
	written, err := saveEdits(*a.doc, a.base, a.edits)
	if err != nil {
		a.notify("没有保存："+err.Error(), true)
		return
	}
	known := map[string]fileSig{}
	for _, f := range written {
		if s, ok := sigOf(f); ok {
			known[f] = s
		}
	}
	a.markKnown(known)
	n := len(a.edits)
	a.edits, a.editUndo = nil, nil
	a.notify(fmt.Sprintf("已保存 %d 项修改到 %s", n, strings.Join(baseNames(written), "、")), false)
	a.logf("save %d edit(s) -> %s", n, strings.Join(written, ", "))
	a.newGeneration()
	a.reload(loadSelf)
}

func baseNames(ps []string) []string {
	out := make([]string, len(ps))
	for i, p := range ps {
		out[i] = filepath.Base(p)
	}
	return out
}

// ---- 监视 ----

func (a *App) currentWatch() []string {
	a.watchMu.Lock()
	defer a.watchMu.Unlock()
	return append(append([]string(nil), a.watch...), a.watchDeps...)
}

func (a *App) setWatch(files []string, known map[string]fileSig) {
	a.watchMu.Lock()
	a.watch = files
	if known != nil {
		for _, f := range files {
			delete(a.known, f)
		}
		for f, s := range known {
			a.known[f] = s
		}
	} else {
		a.known = map[string]fileSig{}
		a.watchDeps = nil
	}
	a.watchGen++
	gen := a.watchGen
	a.watchMu.Unlock()
	if len(files) > 0 {
		go a.watchLoop(gen)
	}
}

func (a *App) setDeps(deps []string) {
	a.watchMu.Lock()
	a.watchDeps = deps
	for _, d := range deps {
		if _, ok := a.known[d]; !ok {
			if s, ok := sigOf(d); ok {
				a.known[d] = s
			}
		}
	}
	a.watchMu.Unlock()
}

func (a *App) markKnown(m map[string]fileSig) {
	a.watchMu.Lock()
	for f, s := range m {
		a.known[f] = s
	}
	a.watchMu.Unlock()
}

// watchLoop 每 120ms 比较文件签名；变化后等签名连续两次一致（写入稳定）再触发重读。
func (a *App) watchLoop(gen int) {
	var lastSeen map[string]fileSig
	for {
		time.Sleep(120 * time.Millisecond)
		a.watchMu.Lock()
		if gen != a.watchGen {
			a.watchMu.Unlock()
			return
		}
		files := append(append([]string(nil), a.watch...), a.watchDeps...)
		known := map[string]fileSig{}
		for k, v := range a.known {
			known[k] = v
		}
		a.watchMu.Unlock()
		now := map[string]fileSig{}
		changed := false
		for _, f := range files {
			s, ok := sigOf(f)
			if ok {
				now[f] = s
			}
			k, had := known[f]
			if ok != had || (ok && (s.Size != k.Size || !s.MTime.Equal(k.MTime))) {
				changed = true
			}
		}
		if !changed {
			lastSeen = nil
			continue
		}
		if lastSeen != nil && sigMapEqual(lastSeen, now) {
			lastSeen = nil
			a.post(func() {
				// 排队后可能已切换作品或自行保存。过期事件不重读当前作品。
				if gen != a.watchGen {
					return
				}
				if !sigMapEqual(known, a.known) {
					go a.watchLoop(gen) // 载入结果可能刚刚补充了依赖文件
					return
				}
				a.reload(loadExternal)
			})
			return
		}
		lastSeen = now
	}
}

func sigMapEqual(a, b map[string]fileSig) bool {
	if len(a) != len(b) {
		return false
	}
	for k, v := range a {
		w, ok := b[k]
		if !ok || v.Size != w.Size || !v.MTime.Equal(w.MTime) {
			return false
		}
	}
	return true
}

// ---- 帧 ----

func (a *App) frameSize() (int, int) {
	w, h := float64(a.vpW), float64(a.vpH)
	if w < 16 || h < 16 {
		return 960, 540
	}
	s := float64(a.vpScale)
	if s <= 0 {
		s = 1
	}
	s = math.Min(s, 1.5)
	pw, ph := w*s, h*s
	if pw > 1920 {
		k := 1920 / pw
		pw, ph = pw*k, ph*k
	}
	return int(pw), int(ph)
}

func (a *App) camPose() *CamPose {
	if a.pane != nil && a.pane.syncedCam != nil {
		return a.pane.syncedCam
	}
	if a.camMode == 1 {
		return nil
	}
	p := a.orbit.Pose()
	return &p
}

func (a *App) requestFrame() {
	if a.closed || a.accepted == 0 || len(a.pending) != 0 {
		return
	}
	if a.pane != nil && a.pane.director != nil {
		a.pane.requestReplay()
		return
	}
	w, h := a.frameSize()
	cam := a.camPose()
	key := fmt.Sprintf("%d|%.4f|%v|%dx%d", a.accepted, a.tick, cam, w, h)
	if key == a.reqKey {
		return
	}
	a.reqKey = key
	req := FrameRequest{Source: a.source, Key: key, Tick: a.tick, Cam: cam, W: w, H: h}
	if a.target != nil {
		a.requestBundleFrame(key, req)
		return
	}
	a.vd.RequestFrame(req)
}

func (a *App) onFrame(r FrameResult) {
	if a.target != nil {
		if !a.acceptBundleFrame(r) {
			return
		}
	}
	if a.accepted == 0 || r.Rev != a.accepted {
		a.staleFrames++
		a.logf("drop stale frame rev=%d (accepted %d)", r.Rev, a.accepted)
		if r.OK {
			a.reqKey = ""
			a.requestFrame()
		}
		return
	}
	// 拖动中的中间帧可以顺序显示，但不许迟到的旧帧退回镜头或遮住新结果。
	if a.target == nil && (r.Seq < a.frame.Seq || !r.OK && r.Key != a.reqKey) {
		a.staleFrames++
		return
	}
	if !r.OK {
		a.frameErr = r.Errors
		return
	}
	a.frameErr = nil
	a.vdFailure = ""
	a.vdFailAt = time.Time{}
	if a.bitmap == nil {
		a.bitmap = ui.NewBitmap(r.Img)
	} else {
		a.bitmap.Update(r.Img)
	}
	a.frame = r
	a.hasFrame = true
	a.frameCount++
	a.frameMs = append(a.frameMs, r.RoundMs)
	if len(a.frameMs) > 60 {
		a.frameMs = a.frameMs[len(a.frameMs)-60:]
	}
	if a.qa != nil {
		a.qa.onFrame()
	}
}

func (a *App) avgFrameMs() float64 {
	if len(a.frameMs) == 0 {
		return 0
	}
	s := append([]float64(nil), a.frameMs...)
	sort.Float64s(s)
	return s[len(s)/2]
}

// ---- 播放 ----

func (a *App) SetTick(t float64) {
	lo, hi := 0.0, 0.0
	if a.model != nil {
		hi = a.model.Duration
	}
	a.tick = math.Max(lo, math.Min(hi, t))
	if a.playing {
		a.playFrom, a.playT0 = a.tick, time.Now()
	}
	a.requestFrame()
}

func (a *App) TogglePlay() {
	a.playing = !a.playing
	if a.playing {
		if a.tick >= a.rangeHi {
			a.tick = a.rangeLo
		}
		a.playFrom, a.playT0 = a.tick, time.Now()
	} else {
		a.tick = math.Round(a.tick*10) / 10
		a.requestFrame()
	}
	a.logf("play=%v tick=%.1f", a.playing, a.tick)
}

func (a *App) advancePlay(now time.Time) {
	if !a.playing {
		return
	}
	span := a.rangeHi - a.rangeLo
	if span <= 0 {
		return
	}
	t := a.playFrom + now.Sub(a.playT0).Seconds()*20*a.rate()
	if t > a.rangeHi {
		t = a.rangeLo + math.Mod(t-a.rangeLo, span)
		a.playFrom, a.playT0 = t, now
	}
	a.tick = t
	// During playback, skip clock samples while a frame is in flight.
	// Explicit seeks and camera gestures still supersede that frame.
	if a.target != nil && a.target.wanted != 0 {
		return
	}
	a.requestFrame()
}

func (a *App) jumpKey(dir int) {
	if a.model == nil {
		return
	}
	ticks := a.model.AllTicks
	if n := a.model.ByKey[a.sel]; n != nil && len(n.Ticks) > 0 {
		ticks = n.Ticks
	}
	cur := math.Round(a.tick*1000) / 1000
	if dir > 0 {
		for _, t := range ticks {
			if t > cur+1e-6 {
				a.SetTick(t)
				return
			}
		}
	} else {
		for i := len(ticks) - 1; i >= 0; i-- {
			if ticks[i] < cur-1e-6 {
				a.SetTick(ticks[i])
				return
			}
		}
	}
}

// ---- 选择与相机 ----

func (a *App) Select(key string) {
	a.sel = key
	// 展开选中对象的父级（只展开，不收起用户展开的其他节点）。
	if a.model != nil {
		for n := a.model.ByKey[key]; n != nil && n.Parent != nil; n = n.Parent {
			a.expanded[n.Parent.Key] = true
		}
	}
	a.logf("select %s", key)
}

func (a *App) selectionCenter() (V3, bool) {
	if a.model == nil {
		return V3{}, false
	}
	n := a.model.ByKey[a.sel]
	if n == nil || !a.hasFrame {
		return V3{}, false
	}
	want := map[string]bool{}
	for _, id := range n.Members {
		want[id] = true
	}
	var sum V3
	cnt := 0
	for _, d := range a.frame.Disp {
		if want[d.ID] {
			sum = sum.Add(V3(d.T))
			cnt++
		}
	}
	if cnt == 0 {
		return V3{}, false
	}
	return sum.Mul(1 / float64(cnt)), true
}

func (a *App) FrameSelection() {
	if c, ok := a.selectionCenter(); ok {
		if a.camMode == 1 {
			a.toFreeCam()
		}
		a.orbit.Target = c
		a.orbit.Dist = math.Max(2.5, math.Min(a.orbit.Dist, 8))
		a.requestFrame()
		a.logf("frame selection %v", c)
	}
}

func (a *App) toFreeCam() {
	if a.camMode == 1 && a.hasFrame {
		a.orbit = OrbitFrom(a.frame.Cam)
	}
	a.camMode = 0
	a.camTouched = true
}

func (a *App) UseSceneCamera() {
	a.camMode = 1
	a.camTouched = false
	a.requestFrame()
	a.logf("camera mode: scene")
}

func (a *App) UseFreeCamera() {
	a.toFreeCam()
	a.requestFrame()
	a.logf("camera mode: free")
}

func (a *App) OrbitBy(dx, dy float64) {
	a.toFreeCam()
	a.orbit.Rotate(dx, dy)
	a.requestFrame()
}

func (a *App) PanBy(dx, dy float64) {
	a.toFreeCam()
	a.orbit.Pan(dx, dy, float64(a.vpH))
	a.requestFrame()
}

func (a *App) ZoomBy(f float64) {
	a.toFreeCam()
	a.orbit.Zoom(f)
	a.requestFrame()
}

func (a *App) SnapView(axis int, neg bool) {
	a.toFreeCam()
	switch axis {
	case 0:
		a.orbit.Pitch, a.orbit.Yaw = 0, 90
	case 1:
		a.orbit.Pitch, a.orbit.Yaw = 89, 0
	case 2:
		a.orbit.Pitch, a.orbit.Yaw = 0, 0
	}
	if neg {
		if axis == 1 {
			a.orbit.Pitch = -89
		} else {
			a.orbit.Yaw += 180
		}
	}
	a.requestFrame()
}

// Pick 在视口坐标 (x, y)（DIP）处选取最近的展示实体。
func (a *App) Pick(x, y float64) {
	if !a.hasFrame || a.model == nil {
		return
	}
	best, bestD := "", 22.0
	for _, d := range a.frame.Disp {
		if d.S[0] == 0 && d.S[1] == 0 && d.S[2] == 0 {
			continue
		}
		px, py, ok := Project(a.frame.Cam, V3(d.T), float64(a.vpW), float64(a.vpH))
		if !ok {
			continue
		}
		dist := math.Hypot(px-x, py-y)
		if dist < bestD {
			best, bestD = d.ID, dist
		}
	}
	if best == "" {
		a.sel = ""
		a.logf("pick none at %.0f,%.0f", x, y)
		return
	}
	a.Select("d:" + best)
}

// resetDocDerived 清掉与上一份作品绑定的派生状态（打开新作品时）。
func (a *App) resetDocDerived() {
	a.scan = scanState{}
	a.layerReports = nil
	a.an.keySel, a.an.keyOf = -1, ""
	a.dl = deliverState{}
}
