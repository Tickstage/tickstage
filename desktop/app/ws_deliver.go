package main

// 交付工作区：诊断（磁盘读取 / 校验 / 渲染 / 分层警告 / 展示体出画）与 studio-fx 交付预检。
// 每条问题都能定位到对象与 tick；降级必须由用户逐项勾选并写理由，确认后才在本地新目录里打包并独立核验。
// 不部署、不发送到服务器。

import (
	"bytes"
	"encoding/json"
	"fmt"
	"math"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/egoist/mygo"
	"github.com/egoist/mygo/ui"
)

type fxFeature struct {
	Feature     string   `json:"feature"`
	Level       string   `json:"level"`
	Decision    string   `json:"decision"`
	Summary     string   `json:"summary"`
	Occurrences []string `json:"occurrences"`
}

type fxPrecheck struct {
	OK     bool    `json:"ok"`
	Fx     string  `json:"fx"`
	Errors []Issue `json:"errors"`
	Warns  []Issue `json:"warnings"`
	Layers []struct {
		ID           string `json:"id"`
		ScenePointer string `json:"scenePointer"`
		Decision     string `json:"decision"`
		Status       string `json:"status"`
	} `json:"layers"`
	Report struct {
		Target   string      `json:"target"`
		Status   string      `json:"status"`
		Features []fxFeature `json:"features"`
	} `json:"report"`
}

type acceptEntry struct {
	On     bool
	Action string
	Reason string
}

type deliverState struct {
	filter    string
	sel       int
	running   bool
	pre       *fxPrecheck
	preRev    uint64
	preErr    string
	preAt     time.Time
	preWith   int // 预检时带了几项降级确认
	accept    map[string]*acceptEntry
	ns        string
	outDir    string
	packing   bool
	packErr   string
	packLog   []string
	packOK    bool
	packDir   string
	verifyOut string
}

type diagIssue struct {
	Sev     string // E 错误 / W 警告 / D 待确认降级
	Cat     string
	Title   string
	Detail  string
	ObjKey  string
	Ptr     string
	Lo, Hi  float64
	HasSpan bool
	File    string
	Line    int
}

var diagCats = []struct{ key, label string }{
	{"disk", "磁盘读取与校验"},
	{"render", "渲染"},
	{"layer", "分层与渲染警告"},
	{"frame", "画面越界（作品机位）"},
	{"deliver", "交付降级待确认"},
	{"deliver-err", "交付错误"},
}

// ---- 问题收集 ----

func (a *App) diagIssues() []diagIssue {
	var out []diagIssue
	if p := a.problem; p != nil {
		out = append(out, diagIssue{Sev: "E", Cat: "disk", Title: p.Message, Detail: p.Hint, File: p.File, Line: p.Line})
	}
	for _, e := range a.frameErr {
		out = append(out, diagIssue{Sev: "E", Cat: "render", Title: e.Message, Detail: e.Code})
	}
	if a.vdFailure != "" {
		out = append(out, diagIssue{Sev: "E", Cat: "render", Title: a.vdFailure})
	}
	for _, w := range a.warnings {
		is := diagIssue{Sev: "W", Cat: "layer", Title: w.Message, Detail: w.Code, Ptr: w.Path}
		a.locate(&is)
		out = append(out, is)
	}
	out = append(out, a.frameIssues()...)
	if pre := a.dl.pre; pre != nil && a.dl.preRev == a.accepted {
		for _, e := range pre.Errors {
			is := diagIssue{Sev: "E", Cat: "deliver-err", Title: e.Message, Detail: e.Code, Ptr: a.scenePtr(e.Pointer + e.Path)}
			if e.Code == "capability_blocked" {
				is.Sev, is.Cat = "D", "deliver"
				if f := blockedFeature(e.Message); f != "" {
					is.Title = f + "：" + blockedSummary(e.Message)
					is.Detail = levelText(blockedLevel(e.Message))
				}
			}
			a.locate(&is)
			out = append(out, is)
		}
		for _, w := range pre.Warns {
			is := diagIssue{Sev: "W", Cat: "deliver-err", Title: w.Message, Detail: w.Code, Ptr: a.scenePtr(w.Pointer + w.Path)}
			a.locate(&is)
			out = append(out, is)
		}
	}
	return out
}

// frameIssues：展示体中心在作品机位下出画（基于 viewd 逐 tick 求值，16:9 画面）。
func (a *App) frameIssues() []diagIssue {
	r := a.scan.Res
	if r == nil || a.scan.Rev != a.accepted || a.model == nil {
		return nil
	}
	type span struct{ lo, hi float64 }
	spans := map[string][]span{}
	for _, s := range r.Samples {
		cam := s.Camera()
		for i, d := range s.D {
			if i >= len(r.IDs) || d[3] == 0 {
				continue
			}
			x, y, ok := Project(cam, V3{d[0], d[1], d[2]}, 1600, 900)
			out := !ok || x < 0 || x > 1600 || y < 0 || y > 900
			id := r.IDs[i]
			ss := spans[id]
			if out {
				if n := len(ss); n > 0 && s.T-ss[n-1].hi <= 2 {
					ss[n-1].hi = s.T
				} else {
					ss = append(ss, span{s.T, s.T})
				}
				spans[id] = ss
			}
		}
	}
	// 同一编号组合并成一条。
	type agg struct {
		key    string
		label  string
		ids    []string
		lo, hi float64
	}
	groups := map[string]*agg{}
	var order []string
	for _, id := range r.IDs {
		ss := spans[id]
		if len(ss) == 0 {
			continue
		}
		key := "d:" + id
		label := id
		if n := a.model.ByKey[key]; n != nil && n.Parent != nil && n.Parent.Kind == KGroup {
			key, label = n.Parent.Key, n.Parent.Label
		}
		g := groups[key]
		if g == nil {
			g = &agg{key: key, label: label, lo: math.Inf(1), hi: math.Inf(-1)}
			groups[key] = g
			order = append(order, key)
		}
		g.ids = append(g.ids, id)
		for _, s := range ss {
			g.lo, g.hi = math.Min(g.lo, s.lo), math.Max(g.hi, s.hi)
		}
	}
	var out []diagIssue
	for _, k := range order {
		g := groups[k]
		title := g.label + " 的中心离开作品机位画面"
		if len(g.ids) > 1 {
			title = fmt.Sprintf("%s 中 %d 个展示体的中心离开作品机位画面", g.label, len(g.ids))
		}
		out = append(out, diagIssue{Sev: "W", Cat: "frame", Title: title, Detail: "逐 tick 求值 · 16:9", ObjKey: g.key, Lo: g.lo, Hi: g.hi, HasSpan: true})
	}
	return out
}

var reFeature = regexp.MustCompile("^`([^`]+)`")
var reLevel = regexp.MustCompile(`等级为 (\w+)`)
var reAction = regexp.MustCompile(`"action":"(\w+)"`)

func blockedFeature(msg string) string {
	if m := reFeature.FindStringSubmatch(msg); m != nil {
		return m[1]
	}
	return ""
}

// blockedSummary：反引号特性名后全角括号里的说明（说明本身可含括号，取到最后一个「）在 」）。
func blockedSummary(msg string) string {
	i := strings.Index(msg, "`（")
	j := strings.LastIndex(msg, "）在 ")
	if i < 0 || j <= i {
		return ""
	}
	return msg[i+len("`（") : j]
}

func blockedLevel(msg string) string {
	if m := reLevel.FindStringSubmatch(msg); m != nil {
		return m[1]
	}
	return ""
}
func blockedAction(msg string) string {
	if m := reAction.FindStringSubmatch(msg); m != nil {
		return m[1]
	}
	return "omit"
}

func levelText(l string) string {
	switch strings.ToLower(l) {
	case "exact":
		return "精确"
	case "baked":
		return "烘焙"
	case "approximate":
		return "近似"
	case "requiresmod", "requires_mod":
		return "需要模组"
	case "unsupported":
		return "不支持"
	case "preview_only":
		return "仅预览"
	}
	return l
}

// scenePtr 把交付源中的 pointer（/layers/N…、/particles/N…）换回场景 pointer。
func (a *App) scenePtr(p string) string {
	if p == "" {
		return ""
	}
	segs := strings.SplitN(strings.TrimPrefix(p, "/"), "/", 3)
	if len(segs) >= 2 {
		i, err := strconv.Atoi(segs[1])
		if err == nil {
			switch segs[0] {
			case "layers":
				if pre := a.dl.pre; pre != nil && i < len(pre.Layers) && pre.Layers[i].ScenePointer != "" {
					return pre.Layers[i].ScenePointer
				}
				return fmt.Sprintf("/x-layers/%d", i)
			case "particles":
				return fmt.Sprintf("/emitters/%d", i)
			}
		}
	}
	return p
}

// locate：由场景 pointer 找到大纲对象与其活动区间。
func (a *App) locate(is *diagIssue) {
	if a.model == nil || a.effRoot == nil || is.Ptr == "" {
		return
	}
	segs := strings.SplitN(strings.TrimPrefix(is.Ptr, "/"), "/", 3)
	field := segs[0]
	prefix := map[string]string{"x-layers": "l", "emitters": "e", "displays": "d", "blocks": "b"}[field]
	switch {
	case field == "camera":
		is.ObjKey = "camera"
	case field == "environment":
		is.ObjKey = "env"
	case prefix != "" && len(segs) >= 2:
		arr := a.effRoot.Get(field)
		idx := -1
		if strings.HasPrefix(segs[1], "@") {
			for i, e := range arr.Items() {
				if e.Get("id").S() == segs[1][1:] {
					idx = i
				}
			}
		} else if i, err := strconv.Atoi(segs[1]); err == nil {
			idx = i
		}
		if idx >= 0 && idx < arr.Len() {
			if prefix == "d" {
				is.ObjKey = "d:" + arr.Idx(idx).Get("id").S()
			} else {
				is.ObjKey, _ = objKeyFor(prefix, arr, idx)
			}
		}
	}
	if n := a.model.ByKey[is.ObjKey]; n != nil && !is.HasSpan {
		if n.HasSpan {
			is.Lo, is.Hi, is.HasSpan = n.Span[0], n.Span[1], true
		} else if n.Kind == KLayer {
			for _, it := range a.fxItems() {
				if it.Key == n.Key {
					is.Lo, is.Hi, is.HasSpan = it.Start, it.End, true
				}
			}
		} else if len(n.Ticks) > 0 {
			is.Lo, is.Hi, is.HasSpan = n.Ticks[0], n.Ticks[len(n.Ticks)-1], true
		}
	}
}

// Navigate 定位问题：选中对象、播放头移到问题区间（当前 tick 已在区间内则不动）。
func (a *App) Navigate(is diagIssue) {
	if is.ObjKey != "" && a.model != nil && a.model.ByKey[is.ObjKey] != nil {
		a.Select(is.ObjKey)
	}
	if is.HasSpan && (a.tick < is.Lo || a.tick > is.Hi) {
		if a.playing {
			a.TogglePlay()
		}
		a.SetTick(math.Round(is.Lo))
	}
	a.logf("navigate %s %s tick %s–%s", is.Cat, is.ObjKey, fmtNum(is.Lo), fmtNum(is.Hi))
}

// ---- 预检与打包 ----

func sanitizeNS(s string) string {
	s = strings.ToLower(s)
	var b strings.Builder
	for _, r := range s {
		switch {
		case r >= 'a' && r <= 'z', r >= '0' && r <= '9', r == '_':
			b.WriteRune(r)
		case r == '-', r == '.', r == ' ':
			b.WriteRune('_')
		}
	}
	out := strings.Trim(b.String(), "_")
	if out == "" {
		out = "effect"
	}
	return out
}

func (a *App) deliverNS() string {
	if a.dl.ns == "" && a.effRoot != nil {
		a.dl.ns = sanitizeNS(a.effRoot.Get("id").S())
	}
	return a.dl.ns
}

func (a *App) acceptList() []string {
	var out []string
	for f, e := range a.dl.accept {
		if e.On && strings.TrimSpace(e.Reason) != "" {
			out = append(out, fmt.Sprintf("%s:%s:%s", f, e.Action, strings.ReplaceAll(strings.TrimSpace(e.Reason), ",", "，")))
		}
	}
	sort.Strings(out)
	return out
}

// writeSceneForDelivery：把要交付的场景字节写到缓存（磁盘版本，或含未保存修改的当前版本）。
func (a *App) writeSceneForDelivery(withEdits bool) (string, string, error) {
	raw := a.base.Raw
	if withEdits {
		raw = a.eff
	}
	p := filepath.Join(a.env.Cache, fmt.Sprintf("deliver-%d.json", time.Now().UnixNano()))
	return p, a.base.BaseDir, os.WriteFile(p, raw, 0o644)
}

// Precheck 运行 studio-fx from-scene 到缓存目录（不写用户目录），读出能力报告。
func (a *App) Precheck() {
	if a.base == nil || a.dl.running {
		return
	}
	fx := a.env.StudioFx()
	if !fx.Found {
		a.dl.preErr = fx.Hint
		return
	}
	scene, baseDir, err := a.writeSceneForDelivery(true)
	if err != nil {
		a.dl.preErr = err.Error()
		return
	}
	out := filepath.Join(a.env.Cache, fmt.Sprintf("precheck-%d", time.Now().UnixNano()))
	args := []string{"from-scene", scene, "--out", out, "--namespace", a.deliverNS(), "--layer-base", baseDir}
	acc := a.acceptList()
	if len(acc) > 0 {
		args = append(args, "--accept", strings.Join(acc, ","))
	}
	rev := a.accepted
	a.dl.running, a.dl.preErr = true, ""
	a.logf("precheck %s %s", fx.Path, strings.Join(args, " "))
	go func() {
		res, stderr, err := runJSON[fxPrecheck](fx.Path, args...)
		_ = os.Remove(scene)
		_ = os.RemoveAll(out)
		a.post(func() {
			a.dl.running = false
			if err != nil {
				a.dl.preErr = "studio-fx from-scene 失败：" + err.Error() + " " + clip(stderr, 300)
				return
			}
			a.dl.pre, a.dl.preRev, a.dl.preAt, a.dl.preWith = res, rev, time.Now(), len(acc)
			if a.dl.accept == nil {
				a.dl.accept = map[string]*acceptEntry{}
			}
			for _, e := range res.Errors {
				if e.Code == "capability_blocked" {
					f := blockedFeature(e.Message)
					if f != "" && a.dl.accept[f] == nil {
						a.dl.accept[f] = &acceptEntry{Action: blockedAction(e.Message)}
					}
				}
			}
			a.logf("precheck done ok=%v status=%s errors=%d", res.OK, res.Report.Status, len(res.Errors))
		})
	}()
}

func runJSON[T any](bin string, args ...string) (*T, string, error) {
	cmd := exec.Command(bin, args...)
	var stdout, stderr bytes.Buffer
	cmd.Stdout, cmd.Stderr = &stdout, &stderr
	runErr := cmd.Run()
	var v T
	if err := json.Unmarshal(stdout.Bytes(), &v); err != nil {
		if runErr != nil {
			return nil, stderr.String(), runErr
		}
		return nil, stderr.String(), fmt.Errorf("输出无法解析：%v", err)
	}
	return &v, stderr.String(), nil
}

func (a *App) defaultOutDir() string {
	base := a.env.Root
	if base == "" && a.doc != nil {
		base = a.doc.Dir()
	}
	return filepath.Join(base, "out", "delivery", a.deliverNS()+"-"+time.Now().Format("20060102-150405"))
}

// packReady：可以打包的条件与不满足时的原因。
func (a *App) packReady() (bool, string) {
	switch {
	case a.base == nil:
		return false, "尚未载入作品"
	case len(a.edits) > 0:
		return false, fmt.Sprintf("有 %d 项未保存的本地修改：先保存（⌘S），交付只打包磁盘上的版本", len(a.edits))
	case a.problem != nil:
		return false, "磁盘版本有错误，修好后再交付"
	case a.dl.pre == nil || a.dl.preRev != a.accepted:
		return false, "先对当前版本运行预检"
	case !a.dl.pre.OK:
		n := 0
		for _, e := range a.dl.pre.Errors {
			if e.Code == "capability_blocked" {
				n++
			}
		}
		if n > 0 {
			return false, fmt.Sprintf("还有 %d 处降级未确认：逐项勾选并写明理由后重新预检", n)
		}
		return false, "预检未通过，见问题列表"
	case a.dl.preWith != len(a.acceptList()):
		return false, "降级确认有变动，请重新预检"
	}
	return true, ""
}

// ConfirmPackage 弹出确认：列出将接受的降级与输出目录；用户确认后才打包。
func (a *App) ConfirmPackage() {
	ok, why := a.packReady()
	if !ok {
		a.notify(why, true)
		return
	}
	if a.dl.outDir == "" {
		a.dl.outDir = a.defaultOutDir()
	}
	acc := a.acceptList()
	body := "输出到新目录：" + a.dl.outDir + "\n"
	if len(acc) == 0 {
		body += "没有降级项。"
	} else {
		body += fmt.Sprintf("将按你的确认接受 %d 项降级：", len(acc))
		for _, x := range acc {
			parts := strings.SplitN(x, ":", 3)
			body += "\n· " + parts[0] + " → " + parts[1] + "（" + parts[2] + "）"
		}
	}
	body += "\n只在本机生成资源包与播放文件并独立核验，不部署、不发送到服务器。"
	a.confirm = &Confirm{Title: "确认交付打包", Body: body, Buttons: []ConfirmButton{
		{Label: "打包并核验", Primary: true, Do: a.Package},
		{Label: "取消", Do: func() {}},
	}}
}

// Package：from-scene（带用户确认的降级）→ build → verify，全部写在新目录里。
func (a *App) Package() {
	ok, why := a.packReady()
	if !ok {
		a.notify(why, true)
		return
	}
	fx := a.env.StudioFx()
	if !fx.Found {
		a.dl.packErr = fx.Hint
		return
	}
	dir := a.dl.outDir
	if dir == "" {
		dir = a.defaultOutDir()
	}
	if _, err := os.Stat(dir); err == nil {
		a.dl.packErr = dir + " 已存在：交付只写入新目录，不覆盖已有文件。请换一个目录。"
		return
	}
	scene, baseDir, err := a.writeSceneForDelivery(false)
	if err != nil {
		a.dl.packErr = err.Error()
		return
	}
	ns, acc := a.deliverNS(), a.acceptList()
	a.dl.packing, a.dl.packErr, a.dl.packLog, a.dl.packOK, a.dl.verifyOut = true, "", nil, false, ""
	a.logf("package to %s accept=%v", dir, acc)
	go func() {
		var log []string
		fail := func(msg string) {
			_ = os.Remove(scene)
			a.post(func() { a.dl.packing, a.dl.packErr, a.dl.packLog = false, msg, log })
		}
		if err := os.MkdirAll(dir, 0o755); err != nil {
			fail(err.Error())
			return
		}
		src := filepath.Join(dir, "source")
		args := []string{"from-scene", scene, "--out", src, "--namespace", ns, "--layer-base", baseDir}
		if len(acc) > 0 {
			args = append(args, "--accept", strings.Join(acc, ","))
		}
		pre, stderr, err := runJSON[fxPrecheck](fx.Path, args...)
		if err != nil || !pre.OK {
			msg := "生成交付源失败"
			if err != nil {
				msg += "：" + err.Error() + " " + clip(stderr, 200)
			} else if len(pre.Errors) > 0 {
				msg += "：" + pre.Errors[0].Message
			}
			fail(msg)
			return
		}
		log = append(log, "交付源 "+pre.Fx)
		_ = os.WriteFile(filepath.Join(dir, "scene.json"), mustRead(scene), 0o644)
		_ = os.Remove(scene)
		pkg := filepath.Join(dir, "package")
		var build struct {
			OK           bool    `json:"ok"`
			Errors       []Issue `json:"errors"`
			ResourcePack struct {
				Path    string `json:"path"`
				Size    int    `json:"size"`
				Sha256  string `json:"sha256"`
				Entries int    `json:"entries"`
			} `json:"resourcePack"`
		}
		cmd := exec.Command(fx.Path, "build", pre.Fx, "--out", pkg)
		out, _ := cmd.Output()
		if json.Unmarshal(out, &build) != nil || !build.OK {
			msg := "打包失败"
			if len(build.Errors) > 0 {
				msg += "：" + build.Errors[0].Message
			}
			fail(msg)
			return
		}
		log = append(log, fmt.Sprintf("资源包 %s · %d 项 · %d 字节 · sha256 %s", build.ResourcePack.Path, build.ResourcePack.Entries, build.ResourcePack.Size, clip(build.ResourcePack.Sha256, 16)))
		vout, _ := exec.Command(fx.Path, "verify", pkg).Output()
		var ver struct {
			OK     bool    `json:"ok"`
			Errors []Issue `json:"errors"`
		}
		if json.Unmarshal(vout, &ver) != nil {
			fail("核验输出无法解析")
			return
		}
		_ = os.WriteFile(filepath.Join(dir, "verify.json"), vout, 0o644)
		_ = os.WriteFile(filepath.Join(dir, "build.json"), out, 0o644)
		if !ver.OK {
			msg := "独立核验未通过"
			if len(ver.Errors) > 0 {
				msg += "：" + ver.Errors[0].Message
			}
			fail(msg)
			return
		}
		log = append(log, "独立核验通过（哈希 / ZIP / 播放文件 / 引用闭合 / 版本）")
		a.post(func() {
			a.dl.packing, a.dl.packOK, a.dl.packDir, a.dl.packLog, a.dl.verifyOut = false, true, dir, log, string(vout)
			a.dl.outDir = ""
			a.notify("交付包已生成并通过离线核验（尚未在游戏内验证）："+dir, false)
			a.logf("package ok %s", dir)
		})
	}()
}

func mustRead(p string) []byte {
	b, _ := os.ReadFile(p)
	return b
}

// ---- 界面 ----

func (a *App) deliverView(c *ui.Context) {
	issues := a.diagIssues()
	ui.Row(c).Grow(1).Gap(1).Background(cEdge).AlignItems(ui.Stretch).MinHeight(0).Children(func() {
		a.deliverLeft(c, issues)
		ui.Column(c).Grow(1).Gap(1).MinWidth(0).Background(cEdge).Children(func() {
			a.viewportSection(c)
			a.issueTable(c, issues)
		})
		a.deliverRight(c)
	})
}

func sevColor(s string) ui.Color {
	switch s {
	case "E":
		return cRed
	case "D":
		return cAmber
	}
	return ui.Hex("#d6b34a")
}

func (a *App) deliverLeft(c *ui.Context, issues []diagIssue) {
	ui.Column(c).Width(260).Background(cPanel).MinHeight(0).Children(func() {
		ui.Row(c).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() { tabLabel(c, "检查项", true) })
		ui.Column(c).Children(func() {
			all := ui.Row(c.Key("dc:all")).Height(26).Padding(0, 10).Gap(8).Label("检查项 全部")
			if a.dl.filter == "" {
				all.Background(cSelSoft)
			}
			if all.Clicked() {
				a.dl.filter = ""
			}
			all.Children(func() {
				ui.Text(c, "全部").FontSize(12).TextColor(cText).Grow(1)
				monoTxt(c, strconv.Itoa(len(issues)), cMuted)
			})
			for _, cat := range diagCats {
				cat := cat
				n, worst := 0, ""
				for _, is := range issues {
					if is.Cat == cat.key {
						n++
						if worst == "" || is.Sev == "E" {
							worst = is.Sev
						}
					}
				}
				row := ui.Row(c.Key("dc:"+cat.key)).Height(26).Padding(0, 10).Gap(8).Label("检查项 " + cat.label)
				if a.dl.filter == cat.key {
					row.Background(cSelSoft)
				} else if row.Hovered() {
					row.Background(ui.Hex("#2a2b30"))
				}
				if row.Clicked() {
					a.dl.filter = cat.key
				}
				row.Children(func() {
					col := cGreen
					if n > 0 {
						col = sevColor(worst)
					}
					pending := (cat.key == "frame" && (a.scan.Res == nil || a.scan.Rev != a.accepted)) ||
						(strings.HasPrefix(cat.key, "deliver") && (a.dl.pre == nil || a.dl.preRev != a.accepted))
					if pending {
						col = ui.Hex("#5d6068")
					}
					ui.Box(c).Size(7, 7).Radius(4).Background(col)
					ui.Text(c, cat.label).FontSize(12).TextColor(cText).Grow(1)
					if pending {
						monoTxt(c, "未检查", cDim)
					} else {
						monoTxt(c, strconv.Itoa(n), cMuted)
					}
				})
			}
		})
		ui.Column(c).Padding(10).Gap(6).Children(func() {
			label := "运行检查"
			if a.dl.running || a.scan.Busy {
				label = "检查中…"
			}
			if flatBtn(c.Key("dl-recheck"), label, false).Clicked() && !a.dl.running {
				a.scan.Rev = 0
				a.ensureScan()
				a.Precheck()
			}
			ui.Text(c, "磁盘与渲染诊断随每次载入自动更新；画面越界由 viewd 逐 tick 求值得出；交付项由 studio-fx from-scene 给出（只写入临时目录）。").FontSize(11).TextColor(cDim).Wrap()
			if fx := a.env.StudioFx(); !fx.Found {
				ui.Text(c, fx.Hint).FontSize(11).TextColor(cAmberTxt).Wrap()
			}
		})
	})
}

func (a *App) issueTable(c *ui.Context, issues []diagIssue) {
	var shown []diagIssue
	for _, is := range issues {
		if a.dl.filter == "" || is.Cat == a.dl.filter {
			shown = append(shown, is)
		}
	}
	dur := 1.0
	if a.model != nil && a.model.Duration > 0 {
		dur = a.model.Duration
	}
	ui.Column(c).Height(260).Background(cPanel).Children(func() {
		ui.Row(c).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			tabLabel(c, fmt.Sprintf("问题 %d", len(shown)), true)
			ui.Spacer(c)
			muted(c, "单击定位到对象与 tick").Margin(0, 10, 0, 0)
		})
		ui.Row(c).Height(22).Padding(0, 10).Gap(10).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			muted(c, "级别").Width(34)
			muted(c, "问题").Grow(1)
			muted(c, "对象").Width(140)
			muted(c, "Tick").Width(80)
			muted(c, "出现区间 · 0 — "+fmtNum(dur)).Width(180)
		})
		ui.Scroll(c).Grow(1).Children(func() {
			ui.Column(c).Children(func() {
				if len(shown) == 0 {
					a.emptyHint(c, "没有问题。")
				}
				for i, is := range shown {
					i, is := i, is
					row := ui.Row(c.Key(fmt.Sprintf("is:%d:%s", i, is.Title))).MinHeight(24).Padding(2, 10).Gap(10).BorderWidth(0, 0, 1, 0).BorderColor(cRowLine).Label("问题 " + is.Title)
					if a.dl.sel == i+1 {
						row.Background(ui.RGBA(229, 83, 75, 0.12))
					} else if row.Hovered() {
						row.Background(ui.Hex("#2a2b30"))
					}
					if row.Clicked() {
						a.dl.sel = i + 1
						a.Navigate(is)
					}
					row.Children(func() {
						tag := map[string]string{"E": "错误", "W": "警告", "D": "降级"}[is.Sev]
						ui.Text(c, tag).FontSize(11).Bold().TextColor(sevColor(is.Sev)).Width(34)
						ui.Column(c).Grow(1).MinWidth(0).Children(func() {
							ui.Text(c, is.Title).FontSize(12).TextColor(cText).Wrap()
							sub := is.Detail
							if is.File != "" {
								sub = strings.TrimSpace(filepath.Base(is.File) + lineSuffix(is.Line) + " " + sub)
							}
							if is.Ptr != "" {
								sub = strings.TrimSpace(sub + " · " + is.Ptr)
							}
							if sub != "" {
								ui.Text(c, sub).Font(mono).FontSize(10).TextColor(cDim).SingleLine().Ellipsis("…")
							}
						})
						obj := "—"
						if n := a.model.ByKey[is.ObjKey]; n != nil {
							obj = n.Label
						}
						monoTxt(c, obj, cText).Width(140).Ellipsis("…")
						tk := "全部"
						if is.HasSpan {
							tk = fmtNum(is.Lo) + " – " + fmtNum(is.Hi)
						}
						monoTxt(c, tk, cMuted).Width(80)
						bar := ui.Box(c).Width(180).Height(8).Radius(2).Background(ui.Hex("#1a1b1e"))
						bar.Draw(func(p *ui.Painter, r ui.Rect) {
							lo, hi := 0.0, dur
							if is.HasSpan {
								lo, hi = is.Lo, is.Hi
							}
							x0 := r.X + float32(lo/dur)*r.W
							x1 := r.X + float32(hi/dur)*r.W
							p.Fill(ui.Rect{X: x0, Y: r.Y, W: math32Max(x1-x0, 3), H: r.H}, sevColor(is.Sev).Alpha(0.85), 2)
							px := r.X + float32(a.tick/dur)*r.W
							p.Line(px, r.Y-2, px, r.Y+r.H+2, 1, cBlue)
						})
					})
				}
			})
		})
	})
}

func lineSuffix(l int) string {
	if l > 0 {
		return fmt.Sprintf(":%d", l)
	}
	return ""
}

func decisionColor(d string) ui.Color {
	switch d {
	case "exported", "baked":
		return cGreenTxt
	case "blocked":
		return cRedTxt
	case "preview_only":
		return cDim
	}
	return cAmberTxt
}

func (a *App) deliverRight(c *ui.Context) {
	ui.Column(c).Width(340).Background(cPanel).MinHeight(0).Children(func() {
		ui.Row(c).Height(26).Padding(0, 10).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cLine).Children(func() {
			ui.Text(c, "交付").FontSize(12).Bold().TextColor(cBright)
			ui.Spacer(c)
			if pre := a.dl.pre; pre != nil {
				monoTxt(c, pre.Report.Target, cDim)
			}
		})
		ui.Scroll(c).Grow(1).Children(func() {
			ui.Column(c).Children(func() {
				a.deliverStatus(c)
				a.deliverAccept(c)
				a.deliverExport(c)
				a.deliverMatrix(c)
			})
		})
	})
}

func (a *App) deliverStatus(c *ui.Context) {
	open := a.secState("dl-status", true)
	section(c, "预检", open, nil)
	if !*open {
		return
	}
	pre := a.dl.pre
	switch {
	case a.dl.preErr != "":
		ui.Text(c, a.dl.preErr).FontSize(12).TextColor(cRedTxt).Wrap().Padding(6, 10)
	case a.dl.running:
		ui.Text(c, "studio-fx 正在预检…").FontSize(12).TextColor(cMuted).Padding(6, 10)
	case pre == nil:
		ui.Text(c, "尚未预检。预检把当前版本交给 studio-fx from-scene，逐项列出资源包 / Paper 能否还原；只写临时目录。").FontSize(12).TextColor(cDim).Wrap().Padding(6, 10)
	default:
		stale := a.dl.preRev != a.accepted
		col, txt := cGreenTxt, "通过：可以打包"
		if !pre.OK {
			col, txt = cAmberTxt, fmt.Sprintf("未通过：%d 项需处理", len(pre.Errors))
		}
		if stale {
			col, txt = cDim, "作品已更新，预检结果过期"
		}
		ui.Row(c).Padding(6, 10).Gap(8).Children(func() {
			ui.Box(c).Size(7, 7).Radius(4).Background(col)
			ui.Text(c, txt).FontSize(12).TextColor(col).Grow(1)
			monoTxt(c, a.dl.preAt.Format("15:04:05"), cDim)
		})
		if len(a.edits) > 0 {
			ui.Text(c, fmt.Sprintf("预检的是含 %d 项未保存修改的当前版本；打包只用磁盘版本，须先保存。", len(a.edits))).FontSize(11).TextColor(cAmberTxt).Wrap().Padding(0, 10)
		}
	}
	ui.Row(c).Padding(4, 10).Gap(6).Children(func() {
		if flatBtn(c.Key("dl-pre"), "运行预检", a.dl.pre == nil).Clicked() {
			a.Precheck()
		}
		ui.Text(c, "命名空间").FontSize(11).TextColor(cMuted)
		ns := a.deliverNS()
		in := ui.TextInputBase(c.Key("dl-ns"), &ns).Label("交付命名空间").Font(mono).FontSize(11).TextColor(cBright).Grow(1).Height(20).Background(cField).Padding(0, 6)
		_ = in
		if s := sanitizeNS(ns); s != a.dl.ns && ns != "" {
			a.dl.ns = s
		}
	})
}

func (a *App) deliverAccept(c *ui.Context) {
	pre := a.dl.pre
	if pre == nil || len(a.dl.accept) == 0 {
		return
	}
	open := a.secState("dl-accept", true)
	section(c, fmt.Sprintf("降级确认 %d/%d", len(a.acceptList()), len(a.dl.accept)), open, nil)
	if !*open {
		return
	}
	ui.Text(c, "下列特性在目标平台无法精确还原。默认一项都不接受；逐项勾选并写明理由后重新预检，才能打包。").FontSize(11).TextColor(cDim).Wrap().Padding(6, 10)
	var fs []string
	for f := range a.dl.accept {
		fs = append(fs, f)
	}
	sort.Strings(fs)
	msgs := map[string]string{}
	for _, e := range pre.Errors {
		if f := blockedFeature(e.Message); f != "" {
			msgs[f] = e.Message
		}
	}
	for _, f := range fs {
		f := f
		e := a.dl.accept[f]
		ui.Column(c).Margin(2, 8).Padding(6).Gap(4).Radius(3).Border(1, cHover).Children(func() {
			b := ui.ButtonBase(c.Key("acc:" + f)).Gap(6).Label("接受降级 " + f).FocusRing(false)
			if b.Clicked() {
				e.On = !e.On
				a.logf("accept %s=%v", f, e.On)
			}
			b.Children(func() {
				box := ui.Box(c).Size(12, 12).Radius(2).Center().Border(1, ui.Hex("#5d6068"))
				if e.On {
					box.Background(cAmber).BorderColor(cAmber)
				}
				box.Children(func() {
					if e.On {
						ui.Text(c, "✓").FontSize(9).TextColor(ui.Hex("#1b1406"))
					}
				})
				monoTxt(c, f, cText).Grow(1).Ellipsis("…")
				monoTxt(c, e.Action+" · "+levelText(blockedLevel(msgs[f])), cAmberTxt)
			})
			if sum := blockedSummary(msgs[f]); sum != "" {
				ui.Text(c, sum).FontSize(11).TextColor(cDim).Wrap()
			}
			if e.On {
				ui.Row(c).Height(20).Background(cField).Border(1, cEdge).Radius(3).Padding(0, 6).Children(func() {
					ui.TextInputBase(c.Key("accr:"+f), &e.Reason).Label("降级理由 " + f).Placeholder("理由（必填）").FontSize(11).TextColor(cBright).Grow(1)
				})
			}
		})
	}
}

func (a *App) deliverMatrix(c *ui.Context) {
	pre := a.dl.pre
	if pre == nil {
		return
	}
	open := a.secState("dl-matrix", true)
	section(c, "交付矩阵", open, func() { monoTxt(c, pre.Report.Status, cDim) })
	if !*open {
		return
	}
	feats := append([]fxFeature(nil), pre.Report.Features...)
	rank := map[string]int{"blocked": 0, "approximated": 1, "omitted": 1, "baked": 2, "exported": 3, "preview_only": 4}
	sort.SliceStable(feats, func(i, j int) bool { return rank[feats[i].Decision] < rank[feats[j].Decision] })
	ui.Row(c).Height(20).Padding(0, 10).Gap(6).Children(func() {
		muted(c, "特性").FontSize(11).Grow(1)
		muted(c, "等级").FontSize(11).Width(64)
		muted(c, "结论").FontSize(11).Width(64)
	})
	for _, f := range feats {
		f := f
		row := ui.Row(c.Key("fm:"+f.Feature)).MinHeight(20).Padding(1, 10).Gap(6).Tooltip(f.Summary).Label("交付特性 " + f.Feature)
		if row.Hovered() {
			row.Background(ui.Hex("#2a2b30"))
		}
		if row.Clicked() && len(f.Occurrences) > 0 {
			is := diagIssue{Ptr: a.scenePtr(f.Occurrences[0])}
			a.locate(&is)
			a.Navigate(is)
		}
		row.Children(func() {
			monoTxt(c, f.Feature, cText).Grow(1).Ellipsis("…")
			ui.Text(c, levelText(f.Level)).FontSize(11).TextColor(cMuted).Width(64)
			ui.Text(c, map[string]string{"exported": "导出", "baked": "烘焙", "blocked": "待确认", "preview_only": "仅预览", "approximated": "已接受近似", "omitted": "已接受省略"}[f.Decision]+"").FontSize(11).TextColor(decisionColor(f.Decision)).Width(64)
		})
	}
}

func (a *App) deliverExport(c *ui.Context) {
	open := a.secState("dl-export", true)
	section(c, "导出", open, nil)
	if !*open {
		return
	}
	roView(c, "目标", "资源包 + Paper 播放文件（studio-fx）")
	dir := a.dl.outDir
	if dir == "" {
		dir = "（打包时生成新目录 out/delivery/" + a.deliverNS() + "-时间）"
	}
	roView(c, "输出到", dir)
	ui.Row(c).Padding(2, 10).Gap(6).Children(func() {
		if flatBtn(c.Key("dl-choose"), "选择目录…", false).Clicked() {
			go func() {
				paths, err := mygo.Dialog.Open(mygo.OpenDialogOptions{Parent: a.win, Title: "选择交付输出的父目录", Directory: true})
				if err != nil || len(paths) == 0 {
					return
				}
				a.post(func() {
					a.dl.outDir = filepath.Join(paths[0], a.deliverNS()+"-"+time.Now().Format("20060102-150405"))
				})
			}()
		}
	})
	ready, why := a.packReady()
	ui.Column(c).Padding(6, 10).Gap(6).Children(func() {
		lbl := "打包并核验…"
		if a.dl.packing {
			lbl = "正在打包…"
		}
		b := flatBtn(c.Key("dl-pack"), lbl, ready && !a.dl.packing)
		if b.Clicked() && !a.dl.packing {
			a.ConfirmPackage()
		}
		if !ready {
			ui.Text(c, why).FontSize(11).TextColor(cAmberTxt).Wrap()
		}
		d := ui.Row(c).Height(24).Padding(0, 10).Radius(3).Center().Border(1, cEdge).Tooltip("不提供：客户端不部署、不连接服务器。请把交付目录交给服务器管理员按 docs/delivery.md 部署并实机验证。")
		d.Children(func() { ui.Text(c, "发送到实机（不提供）").FontSize(12).TextColor(ui.Hex("#5d6068")) })
		if a.dl.packErr != "" {
			ui.Text(c, a.dl.packErr).FontSize(12).TextColor(cRedTxt).Wrap()
		}
		for _, l := range a.dl.packLog {
			ui.Text(c, "· "+l).Font(mono).FontSize(10).TextColor(cText).Wrap()
		}
		if a.dl.packOK {
			ui.Row(c).Gap(6).Children(func() {
				ui.Box(c).Size(7, 7).Radius(4).Background(cGreen)
				ui.Text(c, "已生成并通过独立核验").FontSize(12).TextColor(cGreenTxt)
				ui.Text(c, "离线核验，尚未在游戏内验证").FontSize(11).TextColor(cDim).Grow(1)
				if flatBtn(c.Key("dl-reveal"), "在访达中显示", false).Height(20).Clicked() {
					c.OpenURL("file://" + a.dl.packDir)
				}
			})
			if flatBtn(c.Key("dl-preview"), "查看交付预览", true).Clicked() {
				a.Open(filepath.Join(a.dl.packDir, "package"))
			}
			monoTxt(c, a.dl.packDir, cDim).Wrap()
		}
	})
}
