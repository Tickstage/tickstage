package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// 候选评审：当前作品磁盘版本 vs 含未保存修改的版本 / 项目变体；同 tick、同相机；差异；不改动当前作品。
func TestCompareWorkspace(t *testing.T) {
	h := newHarness(t)
	a := h.a
	src := filepath.Join(h.root, "examples/projects/lantern-orbit")
	dst := filepath.Join(t.TempDir(), "lantern-orbit")
	if err := os.CopyFS(dst, os.DirFS(src)); err != nil {
		t.Fatal(err)
	}
	a.Open(dst)
	h.pump(h.settled, "项目首帧")
	a.SetEdit("/displays/@lantern/size", []float64{1.5, 1.5, 1.5}, "尺寸")
	h.pump(h.idle, "本地修改")
	a.Select("d:lantern")
	a.SetTick(12)
	h.pump(h.idle, "选中")
	tick0, sel0, orbit0 := a.tick, a.sel, a.orbit

	h.click("比较")
	both := func() bool {
		for _, s := range a.cb2.sides {
			if s == nil || !s.loaded || s.bmp == nil {
				return false
			}
		}
		return true
	}
	h.pump(both, "A/B 首帧")
	h.click("评审 详情") // 候选列表与差异侧栏默认收起
	A, B := a.cb2.sides[0], a.cb2.sides[1]
	if A.cand.Local || !B.cand.Local {
		t.Fatalf("默认 A=%s B=%s", A.cand.id(), B.cand.id())
	}
	h.click("评审 实体差异")
	cs := a.compareDiff()
	if cs == nil || cs.Objs["d:lantern"] == nil || cs.Objs["d:lantern"].Fields["size"] == "" {
		t.Fatalf("未发现 lantern.size 差异：%+v", cs)
	}
	if !h.w.HasText("d:lantern") {
		t.Fatal("实体差异列表缺 d:lantern")
	}

	// B 换成 storm 变体：参数（种子 / 发射器 count）出现差异。
	h.click("设为 B " + a.doc.Title + " · storm")
	h.pump(func() bool { return both() && B.cand.Doc.Variant == "storm" && B.root != nil }, "storm 载入")
	cs = a.compareDiff()
	if cs.Objs["e:embers"] == nil || cs.Objs["e:embers"].Fields["count"] == "" {
		t.Fatalf("storm 的 embers.count 未出现在差异里：%v", cs.Order)
	}
	h.click("评审 参数差异")

	// 同一 tick：拖动评审时间轴，两侧都出这一 tick。
	bar, ok := h.w.Find("评审时间轴")
	if !ok {
		t.Fatal("找不到评审时间轴")
	}
	x := bar.X + bar.W*0.5
	h.w.Press(x, bar.Y+bar.H/2)
	h.w.Release(x, bar.Y+bar.H/2)
	h.w.Frame()
	want := a.cb2.tick
	if want <= 0 {
		t.Fatalf("tick=%v", want)
	}
	h.pump(func() bool { return A.fTick == want && B.fTick == want }, "两侧同 tick")

	// 同一自由相机：拖动 A，两侧都按新相机出帧。
	h.click("同一自由相机")
	vp, _ := h.w.Find("候选画面 A")
	yaw0 := a.cb2.orbit.Yaw
	h.w.Press(vp.X+vp.W/2, vp.Y+vp.H/2)
	h.w.Move(vp.X+vp.W/2+60, vp.Y+vp.H/2)
	h.w.Release(vp.X+vp.W/2+60, vp.Y+vp.H/2)
	h.w.Frame()
	if a.cb2.orbit.Yaw == yaw0 {
		t.Fatal("拖动没有改变共享相机")
	}
	if A.reqKey == "" || strings.SplitN(A.reqKey, "|", 2)[1] != strings.SplitN(B.reqKey, "|", 2)[1] {
		t.Fatalf("两侧请求的 tick/相机不同：%s vs %s", A.reqKey, B.reqKey)
	}

	// 在编辑器中打开 B：有未保存修改时只弹保护，不换作品。
	path0 := a.doc.Variant
	h.click("在编辑器中打开 B")
	if a.confirm == nil || a.doc.Variant != path0 {
		t.Fatalf("未保存修改没有被保护：confirm=%v variant=%s", a.confirm, a.doc.Variant)
	}
	h.click("取消")

	// 评审全程不动当前作品与视图状态。
	if len(a.edits) != 1 || a.tick != tick0 || a.sel != sel0 || a.orbit != orbit0 {
		t.Fatalf("当前作品被改动：edits=%d tick=%v sel=%s", len(a.edits), a.tick, a.sel)
	}
	h.click("工作区 布局")
	if a.ws != WsLayout {
		t.Fatal("回不到布局")
	}
}
