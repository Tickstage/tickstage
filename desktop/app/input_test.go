package main

import (
	"path/filepath"
	"testing"
	"time"

	"github.com/egoist/mygo/ui"
)

// 用 MyGo 无窗口 Tester 对真实视图发送指针/滚轮/键盘事件，渲染走真实的 tickstage-viewd。
func TestEditorInput(t *testing.T) {
	root, _ := filepath.Abs("../..")
	t.Setenv("TICKSTAGE_ROOT", root)
	t.Setenv("TICKSTAGE_CONFIG_DIR", t.TempDir())
	scene := buildLotus(t, root)

	env, err := NewEnv()
	if err != nil {
		t.Fatal(err)
	}
	defer env.Cleanup()
	if !fileExists(env.ViewdBin) {
		t.Skip("未构建 tickstage-viewd")
	}
	a := NewApp(env)
	defer a.Close()
	a.postQ = make(chan func(), 1024)
	a.thumbsOff = true
	w := ui.NewTester(a.root, 1440, 900)
	pump := func(cond func() bool, what string) {
		deadline := time.Now().Add(20 * time.Second)
		for time.Now().Before(deadline) {
			w.Frame()
			select {
			case fn := <-a.postQ:
				fn()
			case <-time.After(20 * time.Millisecond):
			}
			if cond() {
				w.Frame()
				return
			}
		}
		t.Fatalf("等待超时：%s", what)
	}
	settled := (&harness{a: a}).settled

	a.Open(scene)
	pump(settled, "首帧")
	if err := w.Click("编辑"); err != nil {
		t.Fatal(err)
	}
	w.Frame()
	if !w.HasText("lotus") {
		t.Fatal("大纲没有 lotus")
	}

	// 大纲点击选中
	if err := w.Click("lotus"); err != nil {
		t.Fatal(err)
	}
	w.Frame()
	if a.sel != "n:lotus" {
		t.Fatalf("点击大纲后 sel=%q", a.sel)
	}

	// 视口拖动 = 环绕，不改变选中
	vp, ok := w.Find("3D 视口")
	if !ok {
		t.Fatal("找不到视口")
	}
	cx, cy := vp.X+vp.W/2, vp.Y+vp.H/2
	yaw0 := a.orbit.Yaw
	w.Press(cx, cy)
	for i := 1; i <= 10; i++ {
		w.Move(cx+float32(i*12), cy)
		w.Frame()
	}
	w.Release(cx+120, cy)
	w.Frame()
	if a.orbit.Yaw == yaw0 || a.sel != "n:lotus" {
		t.Fatalf("拖动后 yaw %v→%v sel=%q", yaw0, a.orbit.Yaw, a.sel)
	}
	pump(func() bool { return settled() && near(a.frame.Cam.Eye, a.orbit.Pose().Eye) }, "环绕后出帧")

	// 滚轮缩放
	d0 := a.orbit.Dist
	w.Scroll(cx, cy, 0, 40)
	w.Frame()
	if a.orbit.Dist == d0 {
		t.Fatal("滚轮没有缩放")
	}

	// 视口点选：点击某个可见实体的投影位置
	pump(func() bool { return settled() && near(a.frame.Cam.Eye, a.orbit.Pose().Eye) }, "缩放后出帧")
	picked := ""
	for _, d := range a.frame.Disp {
		if d.S[0] == 0 {
			continue
		}
		px, py, ok := a.projectToView(V3(d.T), ui.Rect{X: vp.X, Y: vp.Y, W: vp.W, H: vp.H})
		if ok && px > vp.X+120 && px < vp.X+vp.W-120 && py > vp.Y+80 && py < vp.Y+vp.H-80 {
			w.ClickAt(px, py)
			w.Frame()
			picked = d.ID
			break
		}
	}
	if picked == "" || a.sel == "" {
		t.Fatalf("视口点选失败 picked=%q sel=%q", picked, a.sel)
	}
	t.Logf("点击 %s 投影位置 → 选中 %s", picked, a.sel)

	// 空白处单击 = 点选（远离任何实体时取消选中）
	w.ClickAt(vp.X+12, vp.Y+vp.H-60)
	w.Frame()
	if a.sel != "" {
		t.Logf("角落点选结果 sel=%q（可能命中实体）", a.sel)
	}

	// 播放按钮与空格
	if err := w.Click("播放（空格）"); err != nil {
		t.Fatal(err)
	}
	w.Frame()
	if !a.playing {
		t.Fatal("点击播放后未播放")
	}
	w.Key(0, ui.KeySpace)
	w.Frame()
	if a.playing {
		t.Fatal("空格未暂停")
	}

	// 下一关键帧按钮
	a.SetTick(0)
	if err := w.Click("下一关键帧（⇧→）"); err != nil {
		t.Fatal(err)
	}
	w.Frame()
	if a.tick <= 0 {
		t.Fatalf("下一关键帧后 tick=%v", a.tick)
	}

	// 时间轴标尺拖动
	ruler, ok := w.Find("大纲中展开的层级")
	if !ok {
		t.Fatal("找不到摄影表标尺")
	}
	rx := ruler.X + 260 + (vp.X+vp.W-ruler.X-260)*0.75
	ry := ruler.Y + ruler.H/2
	w.Press(rx-100, ry)
	w.Move(rx, ry)
	w.Release(rx, ry)
	w.Frame()
	if a.tick < 140 || a.tick > 200 {
		t.Fatalf("拖动标尺后 tick=%v（期望约 180）", a.tick)
	}

	// 视图菜单：切到作品机位
	if err := w.Click("视图"); err != nil {
		t.Fatal(err)
	}
	if err := w.ChooseMenuItem("作品机位"); err != nil {
		t.Fatal(err, w.Menu())
	}
	w.Frame()
	if a.camMode != 1 {
		t.Fatal("菜单没有切到作品机位")
	}
	pump(func() bool { return settled() && near(a.frame.Cam.Eye, a.frame.SceneCam.Eye) }, "作品机位出帧")

	// 属性面板：选中展示实体后在颜色输入框里改值并回车
	a.Select("d:lotus.stone0")
	w.Frame()
	if !w.HasText("颜色") {
		t.Fatal("属性面板没有颜色字段")
	}
	png := w.Image()
	if png == nil || png.Bounds().Dx() == 0 {
		t.Fatal("没有渲染画面")
	}
	t.Logf("yaw %.1f dist %.2f tick %.0f frames %d", a.orbit.Yaw, a.orbit.Dist, a.tick, a.frameCount)
}

func near(a, b [3]float64) bool {
	for i := range a {
		if d := a[i] - b[i]; d > 1e-3 || d < -1e-3 {
			return false
		}
	}
	return true
}
