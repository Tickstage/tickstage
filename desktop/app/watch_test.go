package main

import (
	"math"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/egoist/mygo/ui"
)

// 进阶编辑里才有的面板与工程信息：观看界面一个都不该出现。
var detailOnly = []string{"搜索对象", "摄影表", "大纲中展开的层级", "工作区 动画", "工作区 交付", "已选", "框选选中对象（F）", "颜色 十六进制"}

// 任何界面都不该再出现的工程信息。
var engineerNoise = []string{"TPS", "ms/帧", "往返", "wgpu", "监视", "种子", "展示实体", "外部保存", "外部改前", "lotus.json", "场景 JSON"}

func (h *harness) assertQuiet(where string) {
	h.t.Helper()
	for _, s := range detailOnly {
		if h.w.HasText(s) {
			h.t.Fatalf("%s 出现了进阶编辑的元素 %q", where, s)
		}
	}
	for _, s := range engineerNoise {
		if h.w.HasText(s) {
			h.t.Fatalf("%s 出现了工程信息 %q", where, s)
		}
	}
}

// 默认打开即观看：主视口占绝大部分，只有作品名、比较、编辑、更多与播放条。
func TestWatchDefaultIsQuiet(t *testing.T) {
	h := newHarness(t)
	a := h.a
	a.Open(h.lotus())
	h.pump(h.settled, "首帧")
	if a.detail || a.page != 1 {
		t.Fatalf("打开后 detail=%v page=%d", a.detail, a.page)
	}
	for _, s := range []string{"星莲机关", "比较", "编辑", "更多", "播放（空格）", "播放进度", "画面来源 离线预览", "返回项目页"} {
		if !h.w.HasText(s) {
			t.Fatalf("观看界面缺少 %q：%v", s, h.w.Texts())
		}
	}
	vp, ok := h.w.Find("3D 视口")
	if !ok {
		t.Fatal("找不到视口")
	}
	if share := vp.W * vp.H / (1440 * 900); share < 0.85 {
		t.Fatalf("视口只占窗口 %.0f%%", share*100)
	}
	h.assertQuiet("观看界面")

	// 反证：这些探针在编辑界面里确实能找到，上面的「没有」不是空检查。
	h.edit()
	a.Select("d:lotus.stone0")
	h.w.Frame()
	for _, s := range detailOnly {
		if !h.w.HasText(s) {
			t.Fatalf("编辑界面里找不到探针 %q", s)
		}
	}
	for _, s := range engineerNoise {
		if h.w.HasText(s) {
			t.Fatalf("编辑界面仍有工程信息 %q", s)
		}
	}
	h.click("返回观看")
	if a.detail {
		t.Fatal("没有回到观看")
	}
	h.assertQuiet("回到观看后")
}

// 播放条：点击播放、拖动进度条定位；播放中拖动先暂停，松手后接着播。
func TestWatchScrubAndPlay(t *testing.T) {
	h := newHarness(t)
	a := h.a
	a.Open(h.lotus())
	h.pump(h.settled, "首帧")
	bar, ok := h.w.Find("播放进度")
	if !ok {
		t.Fatal("找不到播放进度")
	}
	dur := a.model.Duration
	at := func(f float32) float32 { return bar.X + scrubPad + (bar.W-2*scrubPad)*f }
	y := bar.Y + bar.H/2
	h.w.Press(at(0.25), y)
	if math.Abs(a.tick-dur*0.25) > 2 {
		t.Fatalf("按下 25%% 处 tick=%v", a.tick)
	}
	for i := 1; i <= 5; i++ {
		h.w.Move(at(0.25+0.1*float32(i)), y)
		h.w.Frame()
	}
	h.w.Release(at(0.75), y)
	h.w.Frame()
	if math.Abs(a.tick-dur*0.75) > 2 {
		t.Fatalf("拖到 75%% 后 tick=%v（时长 %v）", a.tick, dur)
	}
	h.pump(func() bool { return h.idle() && math.Abs(a.frame.Tick-a.tick) < 1e-6 }, "画面跟上播放头")

	h.click("播放（空格）")
	if !a.playing {
		t.Fatal("点播放没有开始")
	}
	h.w.Press(at(0.1), y)
	if a.playing || math.Abs(a.tick-dur*0.1) > 2 {
		t.Fatalf("播放中按下进度条：playing=%v tick=%v", a.playing, a.tick)
	}
	h.w.Release(at(0.1), y)
	h.w.Frame()
	if !a.playing {
		t.Fatal("松手后没有接着播放")
	}
	h.w.Key(0, ui.KeySpace)
	h.w.Frame()
	if a.playing {
		t.Fatal("空格没有暂停")
	}
	if !h.w.HasText(a.timeText()) {
		t.Fatalf("时间显示不对：%q", a.timeText())
	}
	h.click("时间")
	if !a.wt.showTicks || !h.w.HasText(a.timeText()) {
		t.Fatal("点时间没有切到 tick")
	}
}

// 观看 ⇄ 编辑：相机、播放头、选中、本地修改与输入中的值都保留。
func TestDetailRoundTripKeepsView(t *testing.T) {
	h := newHarness(t)
	a := h.a
	a.Open(h.lotus())
	h.pump(h.settled, "首帧")
	vp, _ := h.w.Find("3D 视口")
	cx, cy := vp.X+vp.W/2, vp.Y+vp.H/2
	h.w.Press(cx, cy)
	for i := 1; i <= 6; i++ {
		h.w.Move(cx+float32(i*12), cy+float32(i*2))
		h.w.Frame()
	}
	h.w.Release(cx+72, cy+12)
	h.w.Frame()
	if a.camMode != 0 || !a.camTouched || !h.w.HasText("回到作品机位") {
		t.Fatalf("拖动后 camMode=%d touched=%v", a.camMode, a.camTouched)
	}
	if a.sel != "" {
		t.Fatalf("观看界面单击不应改选中：%q", a.sel)
	}
	a.SetTick(77)
	a.Select("d:lotus.stone0")
	h.pump(h.idle, "定位")
	orbit0, tick0 := a.orbit, a.tick

	h.edit()
	if a.orbit != orbit0 || a.tick != tick0 || a.sel != "d:lotus.stone0" {
		t.Fatalf("进入编辑后 tick=%v sel=%q", a.tick, a.sel)
	}
	h.click("颜色 十六进制")
	h.selectAllType("#20ff20")
	h.w.Key(0, ui.KeyEnter)
	h.w.Frame()
	h.click("尺寸 X")
	h.selectAllType("2.5") // 不回车：返回观看时结算
	h.click("返回观看")
	if a.detail || len(a.edits) != 2 {
		t.Fatalf("返回观看后 detail=%v edits=%s", a.detail, edPtrs(a))
	}
	h.pump(h.idle, "返回后出帧")
	if a.orbit != orbit0 || a.tick != tick0 || a.sel != "d:lotus.stone0" {
		t.Fatalf("返回观看后视图变了 tick=%v sel=%q", a.tick, a.sel)
	}
	if !h.w.HasText("2 项修改未保存") || !h.w.HasText("保存修改") {
		t.Fatal("观看界面没有未保存提示")
	}
	// 再进编辑：本地修改仍在，⌘Z 能撤销。
	h.edit()
	h.w.Key(ui.Cmd, ui.KeyZ)
	h.w.Frame()
	if len(a.edits) != 1 {
		t.Fatalf("⌘Z 后 edits=%s", edPtrs(a))
	}
	h.click("返回观看")
	h.click("回到作品机位")
	if a.camMode != 1 || h.w.HasText("回到作品机位") {
		t.Fatalf("回到作品机位 camMode=%d", a.camMode)
	}
	h.click("保存修改")
	h.pump(func() bool { return len(a.edits) == 0 && h.idle() }, "观看界面保存")
}

// 回到项目页再打开同一作品：恢复已有文档，不重开。本地稿、冲突、撤销、相机、时间都在；离开期间的外部修改可见。
func TestReopenSameWorkKeepsDraft(t *testing.T) {
	h := newHarness(t)
	a := h.a
	scene := h.lotus()
	a.Open(scene)
	h.pump(h.settled, "首帧")
	a.SetTick(77)
	h.pump(h.idle, "定位 77")
	h.edit()
	a.Select("d:lotus.stone0")
	h.w.Frame()
	h.click("颜色 十六进制")
	h.selectAllType("#ff2020")
	h.w.Key(0, ui.KeyEnter)
	h.w.Frame()
	h.pump(h.idle, "本地修改出帧")
	h.click("尺寸 Y")
	h.selectAllType("0.6")
	h.w.Key(0, ui.KeyEnter)
	h.w.Frame()
	h.pump(h.idle, "第二项修改")
	edits0, undo0, orbit0, rev0 := len(a.edits), len(a.editUndo), a.orbit, a.base.Rev
	if edits0 != 2 {
		t.Fatalf("edits=%s", edPtrs(a))
	}

	h.click("返回观看")
	h.click("返回项目页")
	if a.page != 0 {
		t.Fatal("没有回到项目页")
	}
	// 离开期间外部改了种子，也改了同一个颜色字段。
	rewriteJSON(t, scene, func(m map[string]any) {
		m["seed"] = 11.0
		m["displays"].([]any)[0].(map[string]any)["color"] = []any{0.1, 0.2, 0.9}
	})
	h.pump(func() bool { return a.base.Rev != rev0 && h.idle() }, "项目页期间的外部写入")
	h.w.Frame()
	card := "打开 " + a.displayTitle()
	if _, ok := h.w.Find(card); !ok {
		t.Fatalf("项目页找不到 %q：%v", card, h.w.Texts())
	}
	h.click(card)
	h.pump(h.idle, "回到作品")
	if a.page != 1 || a.confirm != nil {
		t.Fatalf("page=%d confirm=%v", a.page, a.confirm)
	}
	if len(a.edits) != edits0 || len(a.editUndo) != undo0 || a.tick != 77 || a.orbit != orbit0 || a.sel != "d:lotus.stone0" {
		t.Fatalf("回来后 edits=%d undo=%d tick=%v sel=%q", len(a.edits), len(a.editUndo), a.tick, a.sel)
	}
	if s, _ := a.effRoot.Get("seed").F(); s != 11 {
		t.Fatalf("外部修改不可见 seed=%v", s)
	}
	if len(a.conflicts) != 1 || a.conflicts[0].Ptr != "/displays/@lotus.stone0/color" {
		t.Fatalf("冲突没有保留：%+v", a.conflicts)
	}
	// 直接用同一路径再打开一次（外部命令的路径），同样只是恢复。
	if err := a.Open(scene); err != nil || len(a.edits) != edits0 || a.tick != 77 {
		t.Fatalf("同路径再次打开 err=%v edits=%d tick=%v", err, len(a.edits), a.tick)
	}
	h.w.Frame()
	if a.detail || !h.w.HasText("2 项修改未保存") {
		t.Fatal("回来后不在原来的观看界面或丢了未保存提示")
	}
	h.edit()
	if !h.w.HasText("尺寸 Y") || a.sel != "d:lotus.stone0" {
		t.Fatal("再进编辑时选中丢了")
	}
}

// 外部连续写入、半写与错误恢复：播放不断、视角不变；暂态不提示，持续问题一句话，修好自动消失；更新提示短暂出现后淡出。
func TestWatchExternalBurstAndRecovery(t *testing.T) {
	h := newHarness(t)
	a := h.a
	scene := h.lotus()
	a.Open(scene)
	h.pump(h.settled, "首帧")
	a.OrbitBy(30, 5)
	h.click("播放（空格）")
	orbit0 := a.orbit
	good, _ := os.ReadFile(scene)

	for i := 0; i < 4; i++ {
		v := float64(i) / 4
		rewriteJSON(t, scene, func(m map[string]any) {
			m["displays"].([]any)[0].(map[string]any)["color"] = []any{v, 1 - v, 0.5}
		})
		h.pump(func() bool { return a.extCount >= i+1 && h.idle() }, "第 i 次外部写入")
		if !a.playing || a.orbit != orbit0 {
			t.Fatalf("第 %d 次写入后 playing=%v", i+1, a.playing)
		}
		if !h.w.HasText("已更新 · stone0") {
			t.Fatalf("第 %d 次写入后没有更新提示：%v", i+1, h.w.Texts())
		}
	}
	h.assertQuiet("连续写入后")
	// 提示随时间淡出（界面时钟推进到强调期之后）。
	h.click("暂停（空格）")
	h.w.Advance(a.changes.At.Sub(h.w.Now()) + hintLife + 100*time.Millisecond)
	h.w.Frame()
	if h.w.HasText("外部更新提示") {
		t.Fatal("更新提示没有淡出")
	}

	// 半写：在提示门槛内修好，不出现任何错误。
	baseSha := sha(a.base.Raw)
	os.WriteFile(scene, good[:len(good)/2], 0o644)
	h.pump(func() bool { return a.problem != nil }, "读到半写文件")
	h.w.Frame()
	if h.w.HasText("还没写完整") || h.w.HasText("格式不对") || !a.hasFrame {
		t.Fatal("暂态半写闪出了错误")
	}
	os.WriteFile(scene, good, 0o644)
	h.pump(func() bool { return a.problem == nil && h.idle() }, "半写修好")
	if sha(a.base.Raw) == baseSha {
		t.Log("半写恢复后内容与之前相同（预期：原文件内容）")
	}

	// 持续半写：超过门槛后一句人话，画面保持上一版。
	os.WriteFile(scene, good[:len(good)/3], 0o644)
	h.pump(func() bool { return a.problem != nil }, "持续半写")
	time.Sleep(problemDelay + 100*time.Millisecond)
	h.w.Frame()
	if !h.w.HasText("lotus.json 还没写完整，画面保持上一版，改好后自动更新") || !a.hasFrame {
		t.Fatalf("持续问题没有一句话提示：%v", h.w.Texts())
	}
	if h.w.HasText("只写了一半") {
		t.Fatal("原始错误默认就展开了")
	}
	h.click("问题原因")
	if !h.w.HasText("只写了一半") {
		t.Fatal("展开原因后看不到原文")
	}
	rewriteJSON2(t, scene, good, func(m map[string]any) { m["seed"] = 5.0 })
	h.pump(func() bool { return a.problem == nil && h.idle() }, "修好后恢复")
	h.w.Frame()
	if h.w.HasText("还没写完整") || a.toast != nil {
		t.Fatalf("修好后还有提示 toast=%+v", a.toast)
	}
	if s, _ := a.effRoot.Get("seed").F(); s != 5 || a.orbit != orbit0 {
		t.Fatalf("恢复后 seed=%v", s)
	}
}

func rewriteJSON2(t *testing.T, path string, src []byte, fn func(m map[string]any)) {
	t.Helper()
	tmp := filepath.Join(t.TempDir(), "x.json")
	os.WriteFile(tmp, src, 0o644)
	rewriteJSON(t, tmp, fn)
	b, _ := os.ReadFile(tmp)
	if err := os.WriteFile(path, b, 0o644); err != nil {
		t.Fatal(err)
	}
}

// 外部命令直接打开：参数解析、回放直进战斗、tick 定位。
func TestLaunchArgs(t *testing.T) {
	p, o, err := parseLaunch([]string{"/x/proj", "--variant", "storm", "--shot=orbit", "--tick", "40"})
	if err != nil || p != "/x/proj" || o.Variant != "storm" || o.Shot != "orbit" || !o.HasTick || o.Tick != 40 {
		t.Fatalf("parseLaunch %q %+v %v", p, o, err)
	}
	if _, _, err := parseLaunch([]string{"a.json", "--zoom", "2"}); err == nil {
		t.Fatal("未知参数没有报错")
	}
	h := newHarness(t)
	a := h.a
	a.OpenWith(h.lotus(), OpenOpts{Tick: 30, HasTick: true})
	h.pump(h.settled, "首帧")
	if a.tick != 30 || a.detail {
		t.Fatalf("--tick 30 打开后 tick=%v detail=%v", a.tick, a.detail)
	}
	replay := filepath.Join(h.root, "examples/combat/prism-choir.replay.json")
	if !isReplay(replay) || isReplay(filepath.Join(h.root, "examples/layers/ensemble.json")) {
		t.Fatal("回放识别错误")
	}
	if err := a.Open(replay); err != nil {
		t.Fatal(err)
	}
	h.pump(func() bool { return a.cb.rp != nil || a.cb.loadErr != "" }, "回放")
	if a.ws != WsCombat || a.cb.rp == nil || a.cb.rp.ID != "prism-choir" || a.cb.src.Replay != replay {
		t.Fatalf("回放没有直接打开：ws=%v err=%q", a.ws, a.cb.loadErr)
	}
	if a.cb.panels || h.w.HasText("战斗 事件") {
		t.Fatal("回放默认不应展开侧栏")
	}
	// 回放不改动当前作品。
	if a.doc == nil || !strings.HasSuffix(a.doc.Path, "lotus.json") {
		t.Fatal("打开回放替换了当前作品")
	}
}
