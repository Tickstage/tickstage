package main

import (
	"encoding/json"
	"math"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/egoist/mygo/ui"
)

type harness struct {
	t    *testing.T
	a    *App
	w    *ui.Tester
	root string
}

func newHarness(t *testing.T) *harness {
	root, _ := filepath.Abs("../..")
	t.Setenv("TICKSTAGE_ROOT", root)
	t.Setenv("TICKSTAGE_CONFIG_DIR", t.TempDir())
	env, err := NewEnv()
	if err != nil {
		t.Fatal(err)
	}
	if !fileExists(env.ViewdBin) {
		t.Skip("未构建 tickstage-viewd")
	}
	env.visuals.run = func(...string) resourceReply { return resourceReply{OK: true, State: "missing"} }
	a := NewApp(env)
	a.postQ = make(chan func(), 4096)
	a.thumbsOff = true
	t.Cleanup(func() {
		a.Close()
		env.Cleanup()
	})
	return &harness{t: t, a: a, w: ui.NewTester(a.root, 1440, 900), root: root}
}

func (h *harness) pump(cond func() bool, what string) {
	h.t.Helper()
	deadline := time.Now().Add(40 * time.Second)
	for time.Now().Before(deadline) {
		h.w.Frame()
		select {
		case fn := <-h.a.postQ:
			fn()
		case <-time.After(15 * time.Millisecond):
		}
		if cond() {
			h.w.Frame()
			return
		}
	}
	h.t.Fatalf("等待超时：%s", what)
}

func (h *harness) settled() bool {
	a := h.a
	return a.accepted > 0 && a.accepted == a.token && a.frame.Rev == a.accepted && a.hasFrame &&
		!a.reading && a.rereadWant == nil && a.queued == nil && len(a.pending) == 0
}

func (h *harness) click(s string) {
	h.t.Helper()
	if err := h.w.Click(s); err != nil {
		h.t.Fatalf("点击 %q：%v", s, err)
	}
	h.w.Frame()
}

func (h *harness) lotus() string {
	return buildLotus(h.t, h.root)
}

func rewriteJSON(t *testing.T, path string, fn func(m map[string]any)) {
	var m map[string]any
	b, _ := os.ReadFile(path)
	if err := json.Unmarshal(b, &m); err != nil {
		t.Fatal(err)
	}
	fn(m)
	out, _ := json.MarshalIndent(m, "", " ")
	if err := os.WriteFile(path, out, 0o644); err != nil {
		t.Fatal(err)
	}
}

func (h *harness) edit() {
	h.t.Helper()
	h.click("编辑")
	if !h.a.detail {
		h.t.Fatal("点「编辑」没有进入编辑")
	}
}

func (h *harness) selectAllType(s string) {
	h.w.Key(ui.Cmd, ui.KeyA)
	h.w.Type(s)
	h.w.Frame()
}

func TestPropertyFieldsAndExternalWrites(t *testing.T) {
	h := newHarness(t)
	a := h.a
	scene := h.lotus()
	a.Open(scene)
	h.pump(h.settled, "首帧")
	h.edit()
	a.Select("d:lotus.stone0")
	h.w.Frame()

	h.click("颜色 十六进制")
	h.selectAllType("#ff2020")
	h.w.Key(0, ui.KeyEnter)
	h.w.Frame()
	if len(a.edits) != 1 || a.edits[0].Ptr != "/displays/@lotus.stone0/color" {
		t.Fatalf("颜色回车后 edits=%+v", a.edits)
	}
	h.pump(func() bool { return h.settled() && len(a.pending) == 0 }, "本地修改出帧")

	h.click("尺寸 X")
	h.selectAllType("2")
	h.w.Key(0, ui.KeyTab)
	h.w.Frame()
	if !strings.Contains(edPtrs(a), "/displays/@lotus.stone0/size") {
		t.Fatalf("尺寸失焦后 edits=%s", edPtrs(a))
	}
	h.pump(func() bool { return h.settled() && len(a.pending) == 0 }, "尺寸出帧")

	h.click("尺寸 Y")
	h.selectAllType("0.5")
	key := "f:/displays/@lotus.stone0/size:Y"
	rev0 := a.base.Rev
	rewriteJSON(t, scene, func(m map[string]any) { m["seed"] = 9.0 })
	h.pump(func() bool { return a.base.Rev != rev0 && h.settled() }, "外部写入载入")
	if a.drafts[key] != "0.5" || !a.ed.wasFocused[key] {
		t.Fatalf("外部写入后草稿=%q 焦点=%v", a.drafts[key], a.ed.wasFocused[key])
	}
	if strings.Count(edPtrs(a), "size") != 1 {
		t.Fatalf("外部写入误提交了草稿：%s", edPtrs(a))
	}
	if len(a.edits) != 2 {
		t.Fatalf("外部写入后本地修改丢失：%s", edPtrs(a))
	}
	h.w.Key(0, ui.KeyEnter)
	h.w.Frame()
	for _, e := range a.edits {
		if e.Ptr == "/displays/@lotus.stone0/size" {
			v := e.Value.([]float64)
			if v[0] != 2 || v[1] != 0.5 {
				t.Fatalf("尺寸=%v", v)
			}
		}
	}

	vp, _ := h.w.Find("3D 视口")
	h.w.ClickAt(vp.X+vp.W-150, vp.Y+vp.H-60)
	h.w.Frame()
	h.w.Key(ui.Cmd, ui.KeyZ)
	h.w.Frame()
	for _, e := range a.edits {
		if e.Ptr == "/displays/@lotus.stone0/size" && e.Value.([]float64)[1] != 0.18 {
			t.Fatalf("⌘Z 后尺寸=%v", e.Value)
		}
	}
	h.pump(func() bool { return h.settled() && len(a.pending) == 0 }, "撤销后出帧")
	h.w.Key(ui.Cmd, ui.KeyS)
	h.pump(func() bool { return len(a.edits) == 0 && h.settled() && len(a.pending) == 0 }, "⌘S 保存")
	var disk map[string]any
	b, _ := os.ReadFile(scene)
	json.Unmarshal(b, &disk)
	d0 := disk["displays"].([]any)[0].(map[string]any)
	if d0["color"].([]any)[0].(float64) != 1 || d0["size"].([]any)[0].(float64) != 2 || d0["size"].([]any)[1].(float64) != 0.18 || disk["seed"].(float64) != 9 {
		t.Fatalf("保存结果 color=%v size=%v seed=%v", d0["color"], d0["size"], disk["seed"])
	}
	if a.extCount != 1 {
		t.Fatalf("extCount=%d（自己保存不应计为外部修改）", a.extCount)
	}
}

func edPtrs(a *App) string {
	var s []string
	for _, e := range a.edits {
		s = append(s, e.Ptr)
	}
	return strings.Join(s, ",")
}

func TestDragAcrossExternalWrite(t *testing.T) {
	h := newHarness(t)
	a := h.a
	scene := h.lotus()
	a.Open(scene)
	h.pump(h.settled, "首帧")
	a.Select("g:lotus.stone")
	vp, _ := h.w.Find("3D 视口")
	cx, cy := vp.X+vp.W/2, vp.Y+vp.H/2
	yaw0 := a.orbit.Yaw
	h.w.Press(cx, cy)
	for i := 1; i <= 5; i++ {
		h.w.Move(cx+float32(i*10), cy)
		h.w.Frame()
	}
	rev0 := a.base.Rev
	rewriteJSON(t, scene, func(m map[string]any) { m["seed"] = 4.0 })
	h.pump(func() bool { return a.base.Rev != rev0 && h.settled() }, "拖动中外部写入")
	for i := 6; i <= 10; i++ {
		h.w.Move(cx+float32(i*10), cy)
		h.w.Frame()
	}
	h.w.Release(cx+100, cy)
	h.w.Frame()
	got := math.Abs(a.orbit.Yaw - yaw0)
	if got < 35 || got > 41 || a.sel != "g:lotus.stone" || !a.ed.dragMoved {
		t.Fatalf("Δyaw=%.1f sel=%q", got, a.sel)
	}
	if a.extCount != 1 {
		t.Fatalf("extCount=%d", a.extCount)
	}
}

func TestShortcutsYieldToTextInput(t *testing.T) {
	h := newHarness(t)
	a := h.a
	a.Open(h.lotus())
	h.pump(h.settled, "首帧")
	h.edit()
	a.Select("g:lotus.stone")
	tick0, orbit0 := a.tick, a.orbit
	h.click("搜索对象")
	h.w.Type("f s")
	h.w.Key(0, ui.KeySpace)
	h.w.Key(0, ui.KeyLeft)
	h.w.Frame()
	if a.playing || a.tick != tick0 || a.orbit != orbit0 {
		t.Fatalf("文本框中按键触发了快捷键 playing=%v tick=%v→%v", a.playing, tick0, a.tick)
	}
	if !strings.HasPrefix(a.ed.filter, "f s") {
		t.Fatalf("搜索框内容=%q", a.ed.filter)
	}
	h.w.Key(0, ui.KeyEscape)
	a.ed.filter = ""
	h.w.Frame()
	h.click("lotus")
	h.w.Key(0, ui.KeySpace)
	h.w.Frame()
	if !a.playing {
		t.Fatal("点击大纲行后空格未播放")
	}
}

func TestMenusAndVariants(t *testing.T) {
	h := newHarness(t)
	a := h.a
	src := filepath.Join(h.root, "examples/projects/lantern-orbit")
	dst := filepath.Join(t.TempDir(), "lantern-orbit")
	if err := os.CopyFS(dst, os.DirFS(src)); err != nil {
		t.Fatal(err)
	}
	a.Open(dst)
	h.pump(h.settled, "项目首帧")
	h.edit()
	sky0 := a.effRoot.At("/environment/sky").Text(a.eff)
	h.click("变体 · default")
	if err := h.w.ChooseMenuItem("dusk"); err != nil {
		t.Fatal(err, h.w.Menu())
	}
	h.pump(func() bool {
		return a.doc.Variant == "dusk" && h.settled() && a.base != nil && a.effRoot.At("/environment/sky").Text(a.eff) != sky0
	}, "切换 dusk")
	h.click("变体 · dusk")
	if err := h.w.ChooseMenuItem("机位 · orbit"); err != nil {
		t.Fatal(err, h.w.Menu())
	}
	h.pump(func() bool { return a.doc.Shot == "orbit" && h.settled() }, "切换机位 orbit")

	a.SetEdit("/displays/@lantern/size", []float64{1, 1, 1}, "尺寸")
	h.pump(func() bool { return h.settled() && len(a.pending) == 0 }, "本地修改")
	h.click("文件")
	if err := h.w.ChooseMenuItem("保存本地修改（1 项）"); err != nil {
		t.Fatal(err, h.w.Menu())
	}
	h.pump(func() bool { return len(a.edits) == 0 && h.settled() }, "菜单保存")
	b, _ := os.ReadFile(filepath.Join(dst, "scene/base.json"))
	var m struct {
		Displays []struct {
			ID   string    `json:"id"`
			Size []float64 `json:"size"`
		} `json:"displays"`
	}
	json.Unmarshal(b, &m)
	if len(m.Displays) == 0 || m.Displays[0].Size[0] != 1 || m.Displays[0].Size[1] != 1 {
		t.Fatalf("base.json 未写入：%+v", m.Displays)
	}
}

func TestUntrustedScript(t *testing.T) {
	h := newHarness(t)
	a := h.a
	src, err := os.ReadFile(filepath.Join(h.root, "examples/effects/astral-lotus.ts"))
	if err != nil {
		t.Skip(err)
	}
	dir := t.TempDir()
	code := strings.ReplaceAll(string(src), "'../../sdk/src/index.ts'", "'"+filepath.Join(h.root, "sdk/src/index.ts")+"'")
	ts := filepath.Join(dir, "lotus.ts")
	os.WriteFile(ts, []byte(code), 0o644)
	a.Open(ts)
	h.pump(func() bool { return a.problem != nil }, "未受信提示")
	if a.problem.Stage != "untrusted" || a.base != nil {
		t.Fatalf("problem=%+v", a.problem)
	}
	if entries, _ := os.ReadDir(a.env.Cache); len(entries) != 0 {
		t.Fatalf("未受信时生成了构建产物：%v", entries)
	}
	h.click("信任此目录并构建")
	deadline := time.Now().Add(60 * time.Second)
	for !(h.settled() && a.problem == nil) && time.Now().Before(deadline) {
		h.w.Frame()
		select {
		case fn := <-a.postQ:
			fn()
		case <-time.After(15 * time.Millisecond):
		}
	}
	if a.problem != nil || !h.settled() {
		t.Fatalf("信任后未构建成功：problem=%+v reading=%v trusted=%v", a.problem, a.reading, a.env.Trusted(ts))
	}
	if a.model == nil || len(a.model.Displays) != 51 || !a.env.Trusted(ts) {
		t.Fatalf("信任后 displays=%d", len(a.model.Displays))
	}
}
