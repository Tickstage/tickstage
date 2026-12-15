package main

import "testing"

// 将上次实际收到的旧帧安排在新场景已显示之后送达。
func TestLateFrameAfterExternalEdit(t *testing.T) {
	h := newHarness(t)
	a := h.a
	scene := h.lotus()
	a.Open(scene)
	h.pump(h.settled, "初始场景")
	old := a.frame
	rewriteJSON(t, scene, func(m map[string]any) { m["seed"] = 53.0 })
	h.pump(func() bool { return h.settled() && a.accepted != old.Rev }, "外部更新")
	current, count, dropped := a.frame, a.frameCount, a.staleFrames
	a.onFrame(old)
	if a.staleFrames != dropped+1 || a.frameCount != count || a.frame.Img != current.Img || a.frame.Rev != current.Rev {
		t.Fatal("迟到帧更新了当前画面，或未被记为过期")
	}
	h.pump(func() bool { return h.settled() && a.frameCount > count }, "丢弃旧帧后新版本继续出帧")
}
