package main

import (
	"math"
	"testing"
	"time"

	"github.com/egoist/mygo/ui"
)

// 战斗模拟：真实回放 + studio-director；选角色、点技能条/关键事件定位、事件列表跳转、画面跟随播放头。
func TestCombatWorkspace(t *testing.T) {
	h := newHarness(t)
	a := h.a
	if d := a.env.Director(); !d.Found {
		t.Skip(d.Hint)
	}
	h.click("更多")
	if err := h.w.ChooseMenuItem("战斗回放"); err != nil {
		t.Fatal(err, h.w.Menu())
	}
	h.w.Frame()
	if a.ws != WsCombat || a.page != 1 {
		t.Fatalf("ws=%v page=%d", a.ws, a.page)
	}
	ready := func() bool { return a.cb.rp != nil && a.cb.val != nil && a.cb.bmp != nil && !a.cb.rendering }
	h.pump(func() bool { return ready() || a.cb.loadErr != "" || a.cb.valErr != "" || a.cb.renderErr != "" }, "回放与首帧")
	if !ready() {
		t.Fatalf("load=%q val=%q render=%q", a.cb.loadErr, a.cb.valErr, a.cb.renderErr)
	}
	h.click("选择回放")
	if err := h.w.ChooseMenuItem("prism-choir.replay.json"); err != nil {
		t.Fatal(err)
	}
	h.pump(func() bool { return a.cb.rp != nil && a.cb.rp.ID == "prism-choir" && ready() }, "切到 prism-choir")
	// 单位与事件侧栏默认收起，先打开再测旧交互。
	h.click("战斗 详情")
	if len(a.cb.val.Instances) < 300 {
		t.Fatalf("技能实例 %d", len(a.cb.val.Instances))
	}

	// 点 warden 行上的一个技能实例：选中 warden，播放头到实例起点，画面跟着出这一 tick。
	lane, ok := h.w.Find("战斗时间线轨道")
	if !ok {
		t.Fatal("找不到时间线")
	}
	main, _ := a.laneActors()
	row := -1
	for i, ac := range main {
		if ac.ID == "warden" {
			row = i
		}
	}
	var in abilityInst
	for _, x := range a.cb.val.Instances {
		if x.Actor == "warden" && x.Start > 200 {
			in = x
			break
		}
	}
	if in.Key == "" {
		t.Fatal("warden 没有可点的技能实例")
	}
	local := ui.Rect{W: lane.W, H: lane.H}
	x := lane.X + a.cbX((in.Start+in.End)/2, local)
	y := lane.Y + 18 + float32(row*cbLaneH) + 13
	a.cb.sel = "colossus"
	h.w.Press(x, y)
	h.w.Release(x, y)
	h.w.Frame()
	if a.cb.sel != "warden" || a.cb.tick != in.Start {
		t.Fatalf("点技能条后 sel=%s tick=%v，期望 warden %v", a.cb.sel, a.cb.tick, in.Start)
	}
	h.pump(func() bool { return !a.cb.rendering && a.cb.imgTick == in.Start }, "画面跟随定位")

	// 关键事件行：phase 事件 → colossus、该 tick；右侧显示阶段。
	var ph replayEvent
	for _, e := range a.cb.rp.Events {
		if e.Type == "phase" {
			ph = e
		}
	}
	x = lane.X + a.cbX(ph.Tick, local)
	y = lane.Y + 18 + float32((len(main)+1)*cbLaneH) + 13
	h.w.Press(x, y)
	h.w.Release(x, y)
	h.w.Frame()
	if a.cb.sel != ph.Actor || a.cb.tick != ph.Tick {
		t.Fatalf("点阶段事件后 sel=%s tick=%v", a.cb.sel, a.cb.tick)
	}
	if !h.w.HasText(ph.Phase + "（tick " + fmtNum(ph.Tick) + " 起）") {
		t.Fatal("单位面板没有显示阶段")
	}

	// 事件列表：点一条跳到它的 tick。
	h.click("战斗 事件")
	var next replayEvent
	for _, e := range a.cb.rp.Events {
		if e.Tick > ph.Tick && e.Type != "decision" && (e.Actor == ph.Actor || e.Target == ph.Actor) {
			next = e
			break
		}
	}
	h.click("战斗事件 " + fmtNum(next.Tick) + " " + next.Type)
	if a.cb.tick != next.Tick {
		t.Fatalf("事件跳转 tick=%v 期望 %v", a.cb.tick, next.Tick)
	}

	// 空格播放：播放头前进，画面在追帧。
	t0 := a.cb.tick
	h.w.Key(0, ui.KeySpace)
	h.w.Frame()
	if !a.cb.playing {
		t.Fatal("空格没有开始播放")
	}
	for i := 0; i < 90; i++ { // 虚拟时钟 1.5 s
		h.w.Advance(time.Second / 60)
		select {
		case fn := <-a.postQ:
			fn()
		default:
		}
	}
	if a.cb.tick <= t0+5 {
		t.Fatalf("播放 1.5 s 后 tick %v → %v", t0, a.cb.tick)
	}
	h.w.Key(0, ui.KeySpace)
	h.w.Frame()
	h.pump(func() bool { return !a.cb.rendering && a.cb.imgTick == math.Round(a.cb.tick) }, "暂停后画面对齐播放头")
	if a.doc != nil || len(a.edits) != 0 {
		t.Fatal("战斗工作区不应改动作品")
	}
}
