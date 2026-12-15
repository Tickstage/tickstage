package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/egoist/mygo/ui"
)

func (h *harness) scanned() bool {
	a := h.a
	return h.idle() && a.scan.Res != nil && a.scan.Rev == a.accepted && !a.scan.Busy
}

// 特效工作区：真实分层样例、逐 tick 粒子数、选发射器改参数、拖动图层起点、慢放。
func TestFxWorkspace(t *testing.T) {
	h := newHarness(t)
	a := h.a
	a.Open(filepath.Join(h.root, "examples/layers/ensemble.json"))
	h.pump(h.settled, "首帧")
	h.edit()
	h.click("工作区 特效")
	h.pump(h.scanned, "逐 tick 求值")

	items := a.fxItems()
	if len(items) != 8 {
		t.Fatalf("fxItems=%d", len(items))
	}
	if len(a.layerReports) != 6 {
		t.Fatalf("layerReports=%d", len(a.layerReports))
	}
	for _, it := range items {
		if it.Key == "l:ripple-core" && (it.Start != 60 || it.End <= it.Start) {
			t.Fatalf("ripple-core 区间 %v–%v", it.Start, it.End)
		}
	}
	peak, _ := a.scanPeak()
	if peak <= 0 {
		t.Fatal("扫描得到的峰值粒子数为 0")
	}

	h.click("图层项 e#0")
	if a.sel != "e#0" {
		t.Fatalf("sel=%q", a.sel)
	}
	a.SetTick(70)
	h.pump(h.idle, "tick 70")
	s := a.scanAt(70)
	if s == nil || len(s.PE) < 1 || s.PE[0] <= 0 {
		t.Fatalf("tick 70 环形发射器无粒子：%+v", s)
	}
	before := s.PE[0]
	if !h.w.HasText("当前粒子") {
		t.Fatal("右侧缺少实测粒子数")
	}

	h.click("count 数值")
	h.selectAllType("9")
	h.w.Key(0, ui.KeyEnter)
	h.w.Frame()
	if v, ok := editAt(a, "/emitters/0/count"); !ok || v.Value != 9.0 {
		t.Fatalf("count 修改未记录：%s", edPtrs(a))
	}
	h.pump(h.scanned, "修改后重新求值")
	if got := a.scanAt(70).PE[0]; got <= before {
		t.Fatalf("count 3→9 后粒子数未增加：%d → %d", before, got)
	}

	// 拖动 bands 图层条右移。
	lane, ok := h.w.Find("图层时间线轨道")
	if !ok {
		t.Fatal("找不到图层时间线")
	}
	local := ui.Rect{W: lane.W, H: lane.H}
	row := -1
	var it fxItem
	for i, x := range a.fxItems() {
		if x.Key == "l:bands" {
			row, it = i, x
		}
	}
	if row < 0 {
		t.Fatal("没有 bands 图层")
	}
	x0 := lane.X + a.tickToX(it.Start, local) + 4
	y := lane.Y + float32(row*26) + 13
	h.w.Press(x0, y)
	h.w.Move(x0+30, y)
	h.w.Move(x0+80, y)
	h.w.Release(x0+80, y)
	h.w.Frame()
	e, ok := editAt(a, "/x-layers/@bands/startTick")
	if !ok {
		t.Fatalf("拖动未产生 startTick 修改：%s", edPtrs(a))
	}
	if v, _ := e.Value.(float64); v <= 24 {
		t.Fatalf("startTick=%v", e.Value)
	}
	if a.sel != "l:bands" {
		t.Fatalf("拖动后选中 %q", a.sel)
	}

	h.click("播放速度 0.5×")
	if a.rate() != 0.5 {
		t.Fatalf("rate=%v", a.rate())
	}
	h.pump(h.scanned, "拖动后重新求值")
}

// 交付工作区：预检不自动接受降级；逐项确认 + 理由后重新预检；确认后打包并独立核验；问题行导航到对象。
func TestDeliverWorkspace(t *testing.T) {
	h := newHarness(t)
	a := h.a
	if fx := a.env.StudioFx(); !fx.Found {
		t.Skip(fx.Hint)
	}
	a.Open(filepath.Join(h.root, "examples/layers/crystal-ripple.json"))
	h.pump(h.settled, "首帧")
	h.edit()
	h.click("工作区 交付")
	h.click("运行预检")
	h.pump(func() bool { return !a.dl.running && (a.dl.pre != nil || a.dl.preErr != "") }, "预检")
	if a.dl.preErr != "" {
		t.Fatal(a.dl.preErr)
	}
	if a.dl.pre.OK || len(a.dl.accept) == 0 {
		t.Fatalf("crystal-ripple 应有待确认降级：ok=%v accept=%d", a.dl.pre.OK, len(a.dl.accept))
	}
	for f, e := range a.dl.accept {
		if e.On {
			t.Fatalf("降级 %s 被默认接受", f)
		}
	}
	if ok, why := a.packReady(); ok || !strings.Contains(why, "降级未确认") {
		t.Fatalf("packReady=%v %q", ok, why)
	}

	// 问题行：点一条指向分层的交付问题，选中对应对象。
	var target diagIssue
	for _, is := range a.diagIssues() {
		if is.Cat == "deliver" && strings.HasPrefix(is.ObjKey, "l:") {
			target = is
			break
		}
	}
	if target.ObjKey == "" {
		t.Fatalf("交付问题没有定位到对象：%+v", a.diagIssues())
	}
	a.Select("")
	h.click("问题 " + target.Title)
	if a.sel != target.ObjKey {
		t.Fatalf("导航后 sel=%q，期望 %q", a.sel, target.ObjKey)
	}

	// 只勾选不写理由不算接受。
	var feats []string
	for f := range a.dl.accept {
		feats = append(feats, f)
	}
	h.click("接受降级 " + feats[0])
	if len(a.acceptList()) != 0 {
		t.Fatal("没写理由就被计入接受")
	}
	h.click("接受降级 " + feats[0])
	for _, f := range feats {
		h.click("接受降级 " + f)
		h.click("降级理由 " + f)
		h.w.Type("测试确认")
		h.w.Frame()
	}
	if n := len(a.acceptList()); n != len(feats) {
		t.Fatalf("acceptList=%d/%d", n, len(feats))
	}
	if ok, _ := a.packReady(); ok {
		t.Fatal("改了确认项未重新预检却可以打包")
	}
	h.click("运行预检")
	h.pump(func() bool { return !a.dl.running }, "重新预检")
	if a.dl.preErr != "" || !a.dl.pre.OK {
		t.Fatalf("确认后预检仍未通过：%s %+v", a.dl.preErr, a.dl.pre.Errors)
	}

	out := filepath.Join(t.TempDir(), "pkg")
	a.dl.outDir = out
	h.w.Frame() // 预检结果改变了右栏布局，多走一帧再按位置点击
	h.click("打包并核验…")
	if a.confirm == nil || !strings.Contains(a.confirm.Body, "不部署") {
		ok, why := a.packReady()
		t.Fatalf("打包前没有确认：%+v ready=%v %s", a.confirm, ok, why)
	}
	if _, err := os.Stat(out); err == nil {
		t.Fatal("确认前就写了输出目录")
	}
	h.click("打包并核验")
	h.pump(func() bool { return !a.dl.packing && (a.dl.packOK || a.dl.packErr != "") }, "打包")
	if !a.dl.packOK {
		t.Fatalf("打包失败：%s %v", a.dl.packErr, a.dl.packLog)
	}
	for _, f := range []string{"scene.json", "verify.json", "build.json", "package"} {
		if _, err := os.Stat(filepath.Join(out, f)); err != nil {
			t.Fatalf("缺少 %s", f)
		}
	}
	if !h.w.HasText("已生成并通过独立核验") {
		t.Fatal("界面没有显示核验结果")
	}
}

func editAt(a *App, ptr string) (Edit, bool) {
	for _, e := range a.edits {
		if e.Ptr == ptr {
			return e, true
		}
	}
	return Edit{}, false
}
