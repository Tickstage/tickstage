package main

import (
	"bytes"
	"errors"
	"math"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/egoist/mygo/ui"
)

const stoneSize = "/displays/@lotus.stone0/size"

func (h *harness) checkRevisions(max int) {
	h.t.Helper()
	a := h.a
	for _, pattern := range []string{"rev-*.json", "scan-*.json", "cmp-*.json"} {
		paths, err := filepath.Glob(filepath.Join(a.env.Cache, pattern))
		if err != nil || len(paths) > max || len(a.pending) > max ||
			(a.queued != nil && (max == 0 || a.queued.src != nil)) {
			h.t.Fatalf("未收回的快照 pending=%d queued=%t files=%v err=%v", len(a.pending), a.queued != nil, paths, err)
		}
	}
}

func (h *harness) checkStone(x, y float64) {
	h.t.Helper()
	a := h.a
	v, ok := a.effRoot.At(stoneSize).Vec()
	if !ok || len(v) != 3 || v[0] != x || v[1] != y {
		h.t.Fatalf("预览数据尺寸 %v，期望 %v %v", v, x, y)
	}
	for _, d := range a.frame.Disp {
		if d.ID == "lotus.stone0" {
			if math.Abs(d.Size[0]-x) > 1e-5 || math.Abs(d.Size[1]-y) > 1e-5 || a.frame.Rev != a.accepted {
				h.t.Fatalf("实际帧 %d 尺寸 %v，期望 %v %v", a.frame.Rev, d.Size, x, y)
			}
			return
		}
	}
	h.t.Fatal("渲染帧中没有 stone0")
}

// 期间不消费 UI 回执。即使渲染器在后台完成，主线程也只能持有一份已发送的快照。
func TestRevisionBurstRebaseAndSave(t *testing.T) {
	h := newHarness(t)
	a, scene := h.a, h.lotus()
	a.Open(scene)
	h.pump(h.settled, "初始场景")
	a.OrbitBy(17, 8)
	a.SetTick(47)
	a.Select("d:lotus.stone0")
	orbit, start := a.orbit, a.token
	worker := viewdCmd(a.vd, time.Second)

	// 磁盘版先发出，连续修改不能把它覆盖，也不能在每次修改时复制旧场景。
	rewriteJSON(t, scene, func(m map[string]any) { m["seed"] = 23 })
	a.reload(loadExternal)
	h.pump(func() bool { return !a.reading && a.pending[a.token] != nil }, "磁盘版进入渲染器")
	disk := a.token
	for i := 1; i <= 40; i++ {
		a.SetEdit(stoneSize, []float64{1 + float64(i)/10, 1, 1}, "尺寸")
		h.checkRevisions(1)
	}
	if a.token != start+41 || a.pending[disk] == nil || a.queued == nil || h.settled() {
		t.Fatalf("未保留在途基线，或提前结束 rev=%d disk=%d", a.token, disk)
	}
	h.pump(h.settled, "在途磁盘版叠加最后一次修改")
	h.checkStone(5, 1)
	h.checkRevisions(0)
	if a.base.Rev != disk || a.base.Root.Get("seed").Text(a.base.Raw) != "23" || len(a.editUndo) != 40 || a.extCount != 1 {
		t.Fatalf("磁盘版或撤销步丢失 base=%d undo=%d ext=%d", a.base.Rev, len(a.editUndo), a.extCount)
	}

	// 顺序反过来。本地版在途，连续两份磁盘快照和新编辑在排队。
	a.UndoEdit()
	for _, seed := range []int{24, 25} {
		rewriteJSON(t, scene, func(m map[string]any) {
			m["seed"] = seed
			m["displays"].([]any)[0].(map[string]any)["size"] = []float64{7, 8, 9}
		})
		a.onRead(readSnapshot(*a.doc, a.env), loadExternal, nil, a.docGen)
	}
	a.SetEdit(stoneSize, []float64{6, 2, 1}, "尺寸")
	if a.queued == nil || a.queued.kind != loadExternal {
		t.Fatal("未发出的磁盘基线被本地编辑替换")
	}
	h.pump(h.settled, "采用最新磁盘版")
	h.checkStone(6, 2)
	if len(a.conflicts) != 1 || a.conflicts[0].External != "[7,8,9]" || a.extCount != 2 || a.effRoot.Get("seed").Text(a.eff) != "25" {
		t.Fatalf("冲突或外部修改丢失 %+v ext=%d", a.conflicts, a.extCount)
	}
	a.UndoEdit()
	h.pump(h.settled, "跨外部修改撤销")
	h.checkStone(4.9, 1)
	a.KeepLocal(stoneSize)
	a.Save()
	h.pump(h.settled, "保存并重载")
	h.checkStone(4.9, 1)
	h.checkRevisions(0)
	b, err := os.ReadFile(scene)
	if err != nil || !bytes.Equal(b, a.eff) || len(a.edits)+len(a.editUndo) != 0 || a.extCount != 2 ||
		a.tick != 47 || a.frame.Tick != 47 || a.orbit != orbit || a.sel != "d:lotus.stone0" || viewdCmd(a.vd, time.Second) != worker {
		t.Fatalf("保存、视角或进程异常 tick=%v sel=%s edits=%v ext=%d err=%v", a.tick, a.sel, a.edits, a.extCount, err)
	}
	t.Logf("40 次调参，最多一份在途快照，最终帧=%d，磁盘与预览一致", a.frame.Rev)
}

func TestRevisionSwitchDuringReadAndLoad(t *testing.T) {
	h := newHarness(t)
	a, first := h.a, h.lotus()
	second := filepath.Join(t.TempDir(), "second.json")
	writeThumbScene(t, second, .2)
	// 确定地在读取回执之前切换，旧文档不得吞掉新读取。
	a.Open(first)
	a.OpenWith(second, OpenOpts{HasTick: true, Tick: 13})
	h.pump(h.settled, "读取中切换文档")
	if a.doc.Path != second || a.model.Duration != 40 || a.frame.Tick != 13 {
		t.Fatalf("读取串作品 %+v tick=%v", a.doc, a.frame.Tick)
	}

	// 返回相同路径前已经有该路径的旧版等待回执，路径比较不足以鉴别这两次打开。
	rewriteJSON(t, second, func(m map[string]any) { m["seed"] = 31 })
	a.reload(loadExternal)
	h.pump(func() bool { return !a.reading && len(a.pending) == 1 }, "旧版已送出")
	old := a.token
	a.Open(first)
	rewriteJSON(t, second, func(m map[string]any) { m["seed"] = 32 })
	a.OpenWith(second, OpenOpts{HasTick: true, Tick: 17})
	a.OrbitBy(14, 9)
	orbit := a.orbit
	h.pump(h.settled, "同路径重新打开")
	a.vd.OnFailure(old, errors.New("过期的错误"))
	a.onLoad(LoadResult{Token: old, OK: true})
	a.SetTick(19)
	h.pump(func() bool { return h.settled() && a.frame.Tick == 19 }, "迟到回执后仍能定位")
	if a.base.Root.Get("seed").Text(a.base.Raw) != "32" || a.extCount != 0 || a.orbit != orbit ||
		a.problem != nil || a.vdFailure != "" || a.doc.Path != second {
		t.Fatalf("旧回执影响新文档 base=%d ext=%d problem=%v", a.base.Rev, a.extCount, a.problem)
	}
	h.checkRevisions(0)

	project := filepath.Join(t.TempDir(), "project")
	if err := os.CopyFS(project, os.DirFS(filepath.Join(h.root, "examples/projects/lantern-orbit"))); err != nil {
		t.Fatal(err)
	}
	a.Open(project)
	h.pump(h.settled, "首个变体")
	a.OrbitBy(5, 3)
	orbit = a.orbit
	a.SetTick(12)
	a.switchVariant("storm", "front")
	a.switchVariant("dusk", "orbit")
	h.pump(func() bool { return !a.reading && len(a.pending) == 1 }, "新机位在途")
	a.SetEdit("/displays/@lantern/size", []float64{2, 2, 2}, "尺寸")
	h.pump(h.settled, "新机位上的编辑")
	if a.doc.Variant != "dusk" || a.doc.Shot != "orbit" || a.effRoot.At("/environment/sky").Text(a.eff) != "[0.16,0.12,0.22]" ||
		a.effRoot.At("/displays/@lantern/size").Text(a.eff) != "[2,2,2]" || a.orbit != orbit || a.tick != 12 || len(a.editUndo) != 1 {
		t.Fatalf("变体、机位或本地编辑串版 %+v %s", a.doc, edPtrs(a))
	}
	h.checkRevisions(0)
}

func TestRevisionRapidFields(t *testing.T) {
	h := newHarness(t)
	a := h.a
	a.Open(h.lotus())
	h.pump(h.settled, "初始场景")
	h.edit()
	a.Select("d:lotus.stone0")
	h.w.Frame()
	for i, name := range []string{"尺寸 X", "尺寸 Y"} {
		h.click(name)
		h.selectAllType([]string{"2", "3"}[i])
		h.w.Key(0, ui.KeyEnter)
		h.w.Frame()
	}
	h.pump(h.settled, "连续输入两个轴")
	h.checkStone(2, 3)
	if len(a.editUndo) != 2 {
		t.Fatalf("撤销步数 %d", len(a.editUndo))
	}
	a.UndoEdit()
	h.pump(h.settled, "撤销第二个轴")
	h.checkStone(2, .18)
	h.checkRevisions(0)
}

func TestRevisionFailureRecoveryAndClose(t *testing.T) {
	h := newHarness(t)
	a, scene := h.a, h.lotus()
	a.Open(scene)
	h.pump(h.settled, "初始场景")
	// 无法写入缓存时，不能撤销修改或遗留 pending。
	cache := a.env.Cache
	a.env.Cache = scene // 普通文件不能作为临时目录
	a.SetEdit(stoneSize, []float64{2, 1, 1}, "尺寸")
	h.pump(func() bool { return len(a.pending) == 0 && a.vdFailure != "" }, "缓存失败")
	a.env.Cache = cache
	if len(a.edits) != 1 || len(a.editUndo) != 1 {
		t.Fatal("系统错误导致编辑丢失")
	}
	a.applyLocal(nil)
	h.pump(h.settled, "恢复预览")
	h.checkStone(2, 1)
	h.checkRevisions(0)
	a.SetEdit(stoneSize, "invalid", "尺寸")
	a.SetEdit(stoneSize, []float64{3, 1, 1}, "尺寸")
	h.pump(h.settled, "较旧的校验错误不能撤销新修改")
	h.checkStone(3, 1)
	a.SetEdit(stoneSize, "invalid", "尺寸")
	h.pump(h.settled, "撤销无效值")
	h.checkStone(3, 1)

	// 仅结束本测试拥有的侧车，磁盘内容故意保持半写。重连必须从已接受的
	// 内存快照恢复本地修改，不能打开磁盘文件或已删除的临时路径。
	a.setWatch(nil, nil)
	if err := os.WriteFile(scene, []byte("{"), 0600); err != nil {
		t.Fatal(err)
	}
	prev, rev := viewdCmd(a.vd, time.Second), a.accepted
	if err := prev.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	a.SetTick(33)
	h.pump(func() bool { return h.settled() && a.frame.Tick == 33 }, "侧车恢复")
	if a.accepted != rev || viewdCmd(a.vd, time.Second) == prev || a.vdFailure != "" {
		t.Fatalf("重启后版本或进程不正确 rev=%d err=%q", a.accepted, a.vdFailure)
	}
	h.checkStone(3, 1)
	h.checkRevisions(0)
	a.SetEdit(stoneSize, []float64{4, 1, 1}, "尺寸")
	a.SetEdit(stoneSize, []float64{5, 1, 1}, "尺寸")
	a.Close()
	for len(a.postQ) > 0 {
		(<-a.postQ)()
	}
	h.checkRevisions(0)
	if a.reading || len(a.currentWatch()) != 0 || a.accepted != rev {
		t.Fatal("关闭后仍在处理回执")
	}
}

// 一个窗口内，交付预览的 token 从 1 重新开始，不能消费编辑器同号的回执。
func TestRevisionViewerIsolation(t *testing.T) {
	h, dir := resourcesFixture(t)
	a, scene := h.a, h.lotus()
	a.Open(scene)
	h.pump(h.settled, "初始场景")
	a.SetTick(41)
	a.OrbitBy(3, 6)
	orbit := a.orbit
	a.SetEdit(stoneSize, []float64{2, 1, 1}, "尺寸")
	a.SetEdit(stoneSize, []float64{3, 1, 1}, "尺寸")
	a.OpenWith(filepath.Join(dir, "bundle"), OpenOpts{Effect: "ribbon"})
	v := a.viewer
	first := v.token
	a.OpenWith(filepath.Join(dir, "bundle"), OpenOpts{Effect: "second", HasTick: true, Tick: 21})
	v.vd.OnFailure(first, errors.New("上一个交付预览延迟失败"))
	rewriteJSON(t, scene, func(m map[string]any) { m["seed"] = 57 })
	h.deliveryFrame(21)
	h.pump(func() bool { return h.settled() && a.extCount == 1 }, "查看交付期间草稿继续同步")
	if v.target.effect != "second" || v.target.problem != "" || v.frame.Tick != 21 || v.accepted != v.token {
		t.Fatal("上一交付预览污染了当前作品")
	}
	v.loadBundle(true)
	a.closeViewer()
	a.Open(scene)
	a.UndoEdit()
	h.pump(h.settled, "回到编辑器继续撤销")
	h.checkStone(2, 1)
	h.checkRevisions(0)
	if a.orbit != orbit || a.tick != 41 || a.frame.Tick != 41 || len(a.editUndo) != 1 || a.effRoot.Get("seed").Text(a.eff) != "57" {
		t.Fatal("交付查看器替换了编辑器的视角、时间、数据或撤销记录")
	}
}

func TestRevisionStartFailureAndImmediateSave(t *testing.T) {
	h := newHarness(t)
	a, scene := h.a, h.lotus()
	// 新建的 Viewd 在收到第一个请求后才会启动进程。
	a.vd.bin = filepath.Join(t.TempDir(), "missing-viewd")
	a.Open(scene)
	h.pump(func() bool { return a.vdFailure != "" && !a.reading && len(a.pending) == 0 }, "启动失败回收")
	h.checkRevisions(0)
	a.vd.bin = a.env.ViewdBin
	a.Open(scene)
	h.pump(h.settled, "原路径重试")
	start := a.accepted
	a.SetEdit(stoneSize, "bad", "尺寸")
	a.SetEdit("/seed", 73, "种子")
	a.Save()
	h.pump(func() bool { return len(a.pending) == 0 && a.queued == nil }, "错误与新修改同时到达")
	if len(a.edits) != 2 || !a.invalidLocal || a.accepted != start || !bytes.Equal(mustRead(scene), a.base.Raw) {
		t.Fatal("错误归因给了后一次修改或无效内容写入磁盘")
	}
	a.SetEdit(stoneSize, []float64{4, 1, 1}, "尺寸")
	a.SetEdit(stoneSize, []float64{5, 1, 1}, "尺寸")
	a.Save()
	h.pump(func() bool { return h.settled() && len(a.edits) == 0 }, "调参后立即保存")
	h.checkStone(5, 1)
	h.checkRevisions(0)
	if !bytes.Equal(mustRead(scene), a.eff) || a.effRoot.Get("seed").Text(a.eff) != "73" || a.extCount != 0 {
		t.Fatal("保存没有包含最新的有效修改")
	}
}

func TestRevisionPartialWriteDuringLoad(t *testing.T) {
	h := newHarness(t)
	a, scene := h.a, h.lotus()
	a.Open(scene)
	h.pump(h.settled, "初始场景")
	original := a.base
	a.SetEdit(stoneSize, []float64{2, 1, 1}, "尺寸")
	rewriteJSON(t, scene, func(m map[string]any) { m["seed"] = 46 })
	a.onRead(readSnapshot(*a.doc, a.env), loadExternal, nil, a.docGen)
	a.SetEdit(stoneSize, []float64{3, 1, 1}, "尺寸")
	if err := os.WriteFile(scene, []byte("{"), 0600); err != nil {
		t.Fatal(err)
	}
	a.onRead(readSnapshot(*a.doc, a.env), loadExternal, nil, a.docGen)
	h.pump(h.settled, "半写时在原基线上预览最新修改")
	if a.problem == nil || a.problem.Stage != "parse" || a.base != original {
		t.Fatal("旧载入覆盖了后续的半写提示或基线")
	}
	h.checkStone(3, 1)
	rewriteJSON2(t, scene, original.Raw, func(m map[string]any) { m["seed"] = 47 })
	h.pump(func() bool { return h.settled() && a.problem == nil && a.extCount == 1 }, "半写修复自动载入")
	h.checkStone(3, 1)
	h.checkRevisions(0)
	if a.effRoot.Get("seed").Text(a.eff) != "47" || len(a.editUndo) != 2 {
		t.Fatal("恢复后丢失作者修改或撤销记录")
	}
}
