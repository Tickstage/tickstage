package main

import "testing"

func TestViewportHUDButtons(t *testing.T) {
	h := newHarness(t)
	a := h.a
	a.Open(h.lotus())
	h.pump(h.settled, "首帧")
	h.edit()
	sel0 := a.sel
	h.click("框选选中对象（F）")
	h.click("切换到作品机位")
	if a.camMode != 1 {
		t.Fatalf("视口叠加按钮无效 camMode=%d", a.camMode)
	}
	_ = sel0
}
