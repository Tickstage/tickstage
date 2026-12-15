package main

import (
	"bytes"
	"crypto/sha256"
	"errors"
	"image"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestCombatPipeRejectsBadFrames(t *testing.T) {
	for _, tc := range []struct {
		name, data string
		want       error
	}{
		{"old", "", errNoPreview},
		{"bad version", "TSP0", nil},
		{"truncated hello", "TS", io.ErrUnexpectedEOF},
		{"wrong tick", "TSP1\x04\x00\x00\x00", nil},
		{"short pixels", "TSP1\x03\x00\x00\x00\xaa", io.ErrUnexpectedEOF},
	} {
		t.Run(tc.name, func(t *testing.T) {
			d := directorPipe{out: io.NopCloser(strings.NewReader(tc.data)), in: nopWriteCloser{io.Discard}}
			img, err := d.frame(combatRequest{tick: 3}, true)
			if img != nil || err == nil || tc.want != nil && !errors.Is(err, tc.want) {
				t.Fatalf("img=%v err=%v", img != nil, err)
			}
		})
	}
}

type nopWriteCloser struct{ io.Writer }

func (nopWriteCloser) Close() error { return nil }

// 用暂停状态构造确定的回执顺序。中间 1000 次请求不得排队，迟到的旧帧也不能盖过缓存命中。
func TestCombatLatestSeekAndPrefetch(t *testing.T) {
	a := &App{}
	c := &a.cb
	c.rp = &replayDoc{Duration: 1599, TickRate: 20}
	c.src = combatSrc{"r", "v", "s"}
	c.shot = "shot"
	c.preview = newCombatPreview("", c.src, c.shot, "")
	defer c.preview.cancel()
	pixel := func() *image.RGBA { return image.NewRGBA(image.Rect(0, 0, 1, 1)) }
	q := c.preview.request
	take := func() combatRequest {
		t.Helper()
		select {
		case req := <-q:
			return req
		default:
			t.Fatal("缺少出帧请求")
			return combatRequest{}
		}
	}
	a.CombatSeek(10)
	first := take()
	for i := 0; i < 1000; i++ {
		a.CombatSeek(float64(i))
	}
	if len(q) != 0 {
		t.Fatal("在途时累积请求")
	}
	a.combatFrame(combatResult{combatRequest: first, img: pixel()})
	if c.bmp != nil || len(q) != 1 {
		t.Fatal("显示过期帧或丢失最新目标")
	}
	last := take()
	if last.tick != 999 {
		t.Fatal(last)
	}
	a.CombatSeek(10)
	a.combatFrame(combatResult{combatRequest: last, img: pixel()})
	if c.imgTick != 10 || c.bmp == nil || c.rendering || len(q) != 0 {
		t.Fatal("迟到帧覆盖缓存命中")
	}
	a.CombatTogglePlay()
	next := take()
	a.combatFrame(combatResult{combatRequest: next, img: pixel()})
	if next.tick != 11 || c.imgTick != 10 || c.rendering || len(q) != 0 {
		t.Fatal("提前显示或过度预取")
	}
	c.tick = 11
	a.requestStill()
	if c.imgTick != 11 || len(q) != 1 {
		t.Fatal("未按时显示预取帧")
	}
	a.CombatTogglePlay()
	a.combatFrame(combatResult{combatRequest: take(), err: io.ErrUnexpectedEOF})
	if c.imgTick != 11 || c.rendering || c.renderErr != "" {
		t.Fatal("暂停后越过播放头")
	}
	for i := 0; i < 100; i++ {
		a.cacheStill(i, pixel())
	}
	if len(c.order) != combatFrameLimit || len(c.frames) != combatFrameLimit {
		t.Fatal("缓存上限失效")
	}
}

// 走真实的 CLI、GPU、管道和原 still PNG 解码路径。倒序、重复和大跳转
// 共同验证渲染器没有带入上一个 tick 的动态状态。
func TestCombatPreviewMatchesStill(t *testing.T) {
	root, err := filepath.Abs("../..")
	if err != nil {
		t.Fatal(err)
	}
	d := (&Env{Root: root}).Director()
	if !d.Found {
		t.Skip(d.Hint)
	}
	for _, tc := range []struct {
		name, shot string
		ticks      []int
	}{
		{"prism-choir", "auto_full", []int{0, 542, 1535, 30, 542}},
		{"prism-choir", "pc_first_starcaller", []int{657, 88}},
		{"prism-choir", "actors/shots/act_auto", []int{542, 657, 30}},
		{"bramble-gate", "auto_full", []int{180, 785, 30}},
		{"terrain/pillar-gate", "terrain/shots/pg_auto", []int{848, 320}},
	} {
		t.Run(tc.name+"/"+tc.shot, func(t *testing.T) {
			dir := filepath.Join(root, "examples", "director")
			base := filepath.Join(dir, filepath.Dir(tc.name))
			id := strings.ReplaceAll(filepath.Base(tc.name), "-", "_")
			src := combatSrc{filepath.Join(root, "examples", "combat", tc.name+".replay.json"),
				filepath.Join(base, "visuals."+id+".json"), filepath.Join(base, "stage."+id+".json")}
			if strings.HasPrefix(tc.shot, "actors/") {
				src.Visuals = filepath.Join(dir, "actors", "visuals."+id+".actors.json")
			}
			shot := filepath.Join(dir, "shots", tc.shot+".json")
			if filepath.Dir(tc.shot) != "." {
				shot = filepath.Join(dir, tc.shot+".json")
			}
			p := newCombatPreview(d.Path, src, shot, t.TempDir())
			defer p.cancel()
			pipe, err := p.start()
			if err != nil {
				t.Fatal(err)
			}
			defer pipe.stop()
			oldShot, err := previewShot(p.cache, p.shot)
			if err != nil {
				t.Fatal(err)
			}
			if baseline := os.Getenv("TICKSTAGE_QA_STILL_BIN"); baseline != "" {
				p.bin = baseline
			}
			for i, tick := range tc.ticks {
				start := time.Now()
				img, err := pipe.frame(combatRequest{tick: tick}, i == 0)
				if errors.Is(err, errNoPreview) {
					t.Skip("旧版导演无 preview 命令")
				}
				if err != nil {
					t.Fatal(err)
				}
				elapsed := time.Since(start)
				start = time.Now()
				want, err := p.still(oldShot, tick)
				if err != nil {
					t.Fatal(err)
				}
				if img.Rect != want.Rect || !bytes.Equal(img.Pix, want.Pix) {
					t.Fatalf("tick %d: preview %x still %x", tick, sha256.Sum256(img.Pix), sha256.Sum256(want.Pix))
				}
				t.Logf("tick=%d preview=%s still=%s rgba=%x", tick, elapsed, time.Since(start), sha256.Sum256(img.Pix))
			}
		})
	}
}

// 单独终止本测试启动的导演。相同进程可跨 tick 复用，崩溃后下一帧只重启一次，
// 空闲关闭后仍可按需唤醒，最后取消在途请求并等待进程回收。
func TestCombatPreviewLifecycle(t *testing.T) {
	root, _ := filepath.Abs("../..")
	d := (&Env{Root: root}).Director()
	if !d.Found {
		t.Skip(d.Hint)
	}
	base := filepath.Join(root, "examples", "director")
	src := combatSrc{filepath.Join(root, "examples", "combat", "bramble-gate.replay.json"),
		filepath.Join(base, "visuals.bramble_gate.json"), filepath.Join(base, "stage.bramble_gate.json")}
	p := newCombatPreview(d.Path, src, filepath.Join(base, "shots", "auto_full.json"), t.TempDir())
	type output struct {
		combatResult
		child *directorPipe
	}
	got := make(chan output, 1)
	done := make(chan struct{})
	go func() {
		defer close(done)
		p.loop(500*time.Millisecond, func(r combatResult) { got <- output{r, p.pipe} })
	}()
	wait := func(ch <-chan struct{}) {
		t.Helper()
		select {
		case <-ch:
		case <-time.After(3 * time.Second):
			t.Fatal("未及时回收导演")
		}
	}
	t.Cleanup(func() { p.cancel(); wait(done) })
	frame := func(tick int) output {
		t.Helper()
		p.request <- combatRequest{tick: tick}
		select {
		case result := <-got:
			if result.err != nil || result.img == nil || result.tick != tick {
				t.Fatalf("tick=%d err=%v", result.tick, result.err)
			}
			return result
		case <-time.After(20 * time.Second):
			t.Fatal("等待出帧超时")
			return output{}
		}
	}
	first := frame(30)
	second := frame(180)
	if first.legacy {
		if !second.legacy || first.child != nil || second.child != nil {
			t.Fatal("旧版导演没有持续回退 still")
		}
		p.cancel()
		wait(done)
		files, err := os.ReadDir(p.cache)
		if err != nil || len(files) != 0 {
			t.Fatalf("旧版临时文件未清理: %v %v", files, err)
		}
		t.Log("旧版 still 回退及清理通过")
		return
	}
	if first.child != second.child || bytes.Equal(first.img.Pix, second.img.Pix) {
		t.Fatal("未跨 tick 复用进程或像素未变化")
	}
	if err := first.child.cmd.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	wait(first.child.done)
	third := frame(30)
	if third.child == first.child || !bytes.Equal(first.img.Pix, third.img.Pix) {
		t.Fatal("崩溃重连未还原相同像素")
	}
	wait(third.child.done)
	fourth := frame(180)
	if fourth.child == third.child || !bytes.Equal(second.img.Pix, fourth.img.Pix) {
		t.Fatal("空闲后未重新出帧")
	}
	p.request <- combatRequest{tick: 100}
	p.cancel()
	wait(done)
	wait(fourth.child.done)
}

func TestCombatSwitchWhileRendering(t *testing.T) {
	h := newHarness(t)
	a := h.a
	if d := a.env.Director(); !d.Found {
		t.Skip(d.Hint)
	}
	choir := filepath.Join(h.root, "examples/combat/prism-choir.replay.json")
	gate := filepath.Join(h.root, "examples/combat/bramble-gate.replay.json")
	a.OpenReplay(choir)
	ready := func() bool { return a.cb.rp != nil && a.cb.val != nil && a.cb.bmp != nil && !a.cb.rendering }
	h.pump(ready, "首帧")
	if a.cb.playing || a.cb.panels {
		t.Fatal("默认播放或面板发生变化")
	}
	first := a.cb.preview
	shot := a.cb.shot
	original := sha256.Sum256(a.cb.frames[0].Pix)
	a.CombatSeek(542)
	// 确保旧帧已经排到主线程，随后按原顺序执行回执。
	var delayed func()
	select {
	case delayed = <-a.postQ:
	case <-time.After(5 * time.Second):
		t.Fatal("旧帧未到达")
	}
	a.setCombatShot(filepath.Join(h.root, "examples/director/shots/pc_overview.json"))
	a.setCombatShot(shot)
	a.CombatSeek(0)
	delayed()
	if a.cb.bmp != nil || a.cb.preview == first || !a.cb.rendering {
		t.Fatal("A→B→A 采纳了旧会话回执")
	}
	h.pump(ready, "切回原机位")
	if a.cb.imgTick != 0 || sha256.Sum256(a.cb.frames[0].Pix) != original {
		t.Fatal("切回原镜头图像不同")
	}
	a.CombatSeek(1535)
	a.LoadReplay(choir)
	a.LoadReplay(gate)
	if a.cb.bmp != nil || a.cb.rp != nil {
		t.Fatal("切回放时仍在展示旧数据")
	}
	h.pump(ready, "切回放")
	if a.cb.rp.ID != "bramble-gate" || a.cb.imgTick != 786 || a.cb.imgShot != shot || len(a.cb.frames) != 1 {
		t.Fatal("切回放后串帧")
	}
	a.CombatSeek(100)
	a.page = 0
	h.w.Frame()
	if a.cb.preview != nil || a.cb.bmp != nil || len(a.cb.frames) != 0 {
		t.Fatal("离开战斗未释放会话和缓存")
	}
	a.page = 1
	h.pump(ready, "重返战斗")
	if a.cb.imgTick != 100 {
		t.Fatal("播放头没有保留")
	}
}
