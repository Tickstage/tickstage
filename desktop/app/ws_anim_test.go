package main

import (
	"encoding/json"
	"math"
	"os"
	"testing"

	"github.com/egoist/mygo/ui"
)

func (h *harness) idle() bool { return h.settled() && len(h.a.pending) == 0 }

// 动画工作区：通道曲线、拖动关键帧、添加/删除/缓动，求值与渲染端一致，保存写回。
func TestAnimWorkspace(t *testing.T) {
	h := newHarness(t)
	a := h.a
	scene := h.lotus()
	a.Open(scene)
	h.pump(h.settled, "首帧")
	h.edit()
	h.click("工作区 动画")
	if a.ws != WsAnim {
		t.Fatalf("ws=%v", a.ws)
	}
	if !h.w.HasText("在左侧大纲或视口里选一个部件") {
		t.Fatal("未选中时缺少提示")
	}
	a.Select("d:lotus.stone0")
	a.SetTick(30)
	h.pump(h.idle, "选中后出帧")
	tr := a.animTrack()
	if tr == nil || tr.Arr.Len() < 3 || len(tr.Chans) != 9 {
		t.Fatalf("轨道 %+v", tr)
	}
	// 曲线求值等于渲染端变换。
	keys := tr.Arr.Items()
	for _, d := range a.frame.Disp {
		if d.ID == "lotus.stone0" {
			for i := 0; i < 3; i++ {
				if v := evalChan(keys, tr.Chans[i], a.frame.Tick); math.Abs(v-d.T[i]) > 1e-3 {
					t.Fatalf("位置 %d 求值 %v ≠ 渲染 %v", i, v, d.T[i])
				}
			}
		}
	}
	h.click("通道 位置 Y")
	if a.an.chanSel != 1 {
		t.Fatalf("chanSel=%d", a.an.chanSel)
	}
	// 拖动第 3 个关键帧（下标 2）向右、向上。
	cv, ok := h.w.Find("曲线画布")
	if !ok {
		t.Fatal("找不到曲线编辑器")
	}
	g := a.curveGeom(ui.Rect{W: cv.W, H: cv.H}, tr)
	k := keys[2]
	t0, v0 := keyTick(k), chanValue(k, tr.Chans[1])
	x, y := cv.X+g.x(t0), cv.Y+g.y(v0)
	n0 := tr.Arr.Len()
	h.w.Press(x, y)
	for i := 1; i <= 6; i++ {
		h.w.Move(x+float32(i)*2, y-float32(i)*6)
		h.w.Frame()
	}
	h.w.Release(x+12, y-36)
	h.w.Frame()
	if len(a.edits) != 1 || a.edits[0].Ptr != "/displays/@lotus.stone0/keyframes" {
		t.Fatalf("拖动后 edits=%s", edPtrs(a))
	}
	h.pump(h.idle, "拖动后出帧")
	nk := a.animTrack().Arr.Idx(2)
	if keyTick(nk) <= t0 || chanValue(nk, tr.Chans[1]) <= v0 {
		t.Fatalf("拖动结果 tick %v→%v 值 %v→%v", t0, keyTick(nk), v0, chanValue(nk, tr.Chans[1]))
	}
	// 播放头添加关键帧：曲线形状不变（新帧取曲线当前值）。
	a.SetTick(101)
	h.pump(h.idle, "移动播放头")
	before := evalChan(a.animTrack().Arr.Items(), tr.Chans[0], 101)
	h.click("在播放头 101 添加关键帧")
	h.pump(h.idle, "添加后出帧")
	tr2 := a.animTrack()
	if tr2.Arr.Len() != n0+1 {
		t.Fatalf("添加后 %d 帧", tr2.Arr.Len())
	}
	if got := evalChan(tr2.Arr.Items(), tr.Chans[0], 101); math.Abs(got-before) > 1e-3 {
		t.Fatalf("添加关键帧改变了曲线 %v→%v", before, got)
	}
	// 缓动菜单与删除。
	h.click("缓动")
	if err := h.w.ChooseMenuItem("阶跃（保持）"); err != nil {
		t.Fatal(err, h.w.Menu())
	}
	h.pump(h.idle, "缓动后出帧")
	if e := a.animTrack().Arr.Idx(a.an.keySel).Get("ease").S(); e != "step" {
		t.Fatalf("ease=%q", e)
	}
	h.click("删除关键帧")
	h.pump(h.idle, "删除后出帧")
	if a.animTrack().Arr.Len() != n0 || len(a.edits) != 1 {
		t.Fatalf("删除后 %d 帧 edits=%s", a.animTrack().Arr.Len(), edPtrs(a))
	}
	// 属性栏按下标改过的值与数组修改合并，不会错位。
	a.SetEdit("/displays/@lotus.stone0/keyframes/1/translation", []float64{0, 1, 2}, "位置")
	h.pump(h.idle, "下标修改")
	a.AddKeyframe(1)
	h.pump(h.idle, "再添加")
	if len(a.edits) != 1 {
		t.Fatalf("数组修改未合并下标修改：%s", edPtrs(a))
	}
	if v, _ := a.animTrack().Arr.Idx(2).Get("translation").Vec(); v[2] != 2 {
		t.Fatalf("合并后下标 1 的值丢失：%v", v)
	}
	h.w.Key(ui.Cmd, ui.KeyS)
	h.pump(func() bool { return len(a.edits) == 0 && h.idle() }, "保存")
	var disk struct {
		Displays []struct {
			ID        string           `json:"id"`
			Keyframes []map[string]any `json:"keyframes"`
		} `json:"displays"`
	}
	b, _ := os.ReadFile(scene)
	json.Unmarshal(b, &disk)
	if len(disk.Displays[0].Keyframes) != n0+1 {
		t.Fatalf("写回后 %d 帧", len(disk.Displays[0].Keyframes))
	}
	if a.extCount != 0 {
		t.Fatalf("自己保存被记为外部修改 %d", a.extCount)
	}
}

// 切换工作区时，输入中的草稿被结算为本地修改，不会在切回时延迟提交。
func TestWorkspaceSwitchSettlesDraft(t *testing.T) {
	h := newHarness(t)
	a := h.a
	a.Open(h.lotus())
	h.pump(h.settled, "首帧")
	h.edit()
	a.Select("d:lotus.stone0")
	h.w.Frame()
	h.click("尺寸 X")
	h.selectAllType("3")
	if len(a.edits) != 0 {
		t.Fatal("输入中就提交了")
	}
	h.click("工作区 动画")
	if len(a.edits) != 1 || a.edits[0].Ptr != "/displays/@lotus.stone0/size" {
		t.Fatalf("切换后 edits=%s", edPtrs(a))
	}
	h.pump(h.idle, "出帧")
	h.click("工作区 布局")
	h.w.Frame()
	h.w.Frame()
	if len(a.edits) != 1 || len(a.editUndo) != 1 {
		t.Fatalf("切回后重复提交 edits=%d undo=%d", len(a.edits), len(a.editUndo))
	}
	// 有未保存修改时打开其他作品被拦下，并给出确认框。
	if err := a.Open(h.lotus()); err == nil || a.confirm == nil {
		t.Fatal("未保存修改时打开其他作品没有拦截")
	}
	h.w.Frame()
	h.click("取消")
}
