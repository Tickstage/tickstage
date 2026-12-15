package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"syscall"
	"testing"
	"time"
)

func writeThumbScene(t *testing.T, path string, gray float64) {
	t.Helper()
	scene := map[string]any{
		"version": 1, "id": "t", "seed": 1, "durationTicks": 40,
		"camera":      map[string]any{"eye": []float64{0, 4, 9}, "target": []float64{0, 1, 0}, "fov": 55},
		"environment": map[string]any{"sky": []float64{0.55, 0.7, 0.95}, "ground": []float64{0.3, 0.45, 0.25}},
		"blocks":      []any{map[string]any{"position": []float64{0, 0.5, 0}, "size": []float64{1, 1, 1}, "color": []float64{gray, gray, gray}}},
		"emitters":    []any{},
		"displays":    []any{},
	}
	b, _ := json.Marshal(scene)
	if err := os.WriteFile(path, b, 0o644); err != nil {
		t.Fatal(err)
	}
}

// 回归：缩略图队列只在界面重建时推进一张。这里只调用一次 pumpThumbs，之后不再构建界面，
// 只执行后台回传的回调，所有卡片都应得到结果；未受信脚本不运行，缺失文件给出状态。
func TestThumbsAdvanceWithoutRedrawAndStates(t *testing.T) {
	h := newHarness(t)
	a := h.a
	a.thumbsOff = false
	t.Cleanup(a.closeThumbRig)
	dir := t.TempDir()
	var cards []card
	for i, g := range []float64{0.2, 0.5, 0.8} {
		p := filepath.Join(dir, "s"+string(rune('a'+i))+".json")
		writeThumbScene(t, p, g)
		cards = append(cards, card{Path: p})
	}
	missing := filepath.Join(dir, "gone.json")
	marker := filepath.Join(dir, "ran")
	script := filepath.Join(dir, "evil.ts")
	os.WriteFile(script, []byte("import { writeFileSync } from 'node:fs';\nwriteFileSync("+jsonStr(marker)+", 'x');\nexport default {};\n"), 0o644)
	cards = append(cards, card{Path: missing}, card{Path: script})

	a.pumpThumbs(cards)
	deadline := time.Now().Add(20 * time.Second)
	for time.Now().Before(deadline) && (a.thumbBusy || len(a.thumbs) < 3) {
		select {
		case fn := <-a.postQ:
			fn()
		case <-time.After(20 * time.Millisecond):
		}
	}
	for _, cd := range cards[:3] {
		if a.thumbs[cd.Path] == nil {
			t.Fatalf("%s 没有缩略图（err=%q）", cd.Path, a.thumbErr[cd.Path])
		}
	}
	if got := a.thumbErr[missing]; got != thumbMissing {
		t.Fatalf("缺失文件状态 = %q", got)
	}
	if got := a.thumbErr[script]; got != thumbUntrusted {
		t.Fatalf("未受信脚本状态 = %q", got)
	}
	if fileExists(marker) {
		t.Fatal("未受信脚本被执行了")
	}
	if a.thumbVD == nil {
		t.Fatal("应由主线程登记缩略图渲染进程，供关窗清理")
	}

	// 已出的图在源文件变化后自动失效并重画。
	writeThumbScene(t, cards[0].Path, 0.95)
	a.thumbAux().checked = time.Time{}
	a.pumpThumbs(cards)
	if a.thumbs[cards[0].Path] != nil {
		t.Fatal("源文件变了，旧缩略图应失效")
	}
	for time.Now().Before(deadline) && a.thumbs[cards[0].Path] == nil {
		select {
		case fn := <-a.postQ:
			fn()
		case <-time.After(20 * time.Millisecond):
		}
	}
	if a.thumbs[cards[0].Path] == nil {
		t.Fatal("改动后没有重画")
	}
}

// 磁盘缓存：命中时不需要渲染器；内容变化即失效；确定性的错误也缓存。
func TestThumbDiskCache(t *testing.T) {
	h := newHarness(t)
	env, dir := h.a.env, h.a.thumbCacheDir()
	rig := newThumbRig(env.ViewdBin)
	t.Cleanup(rig.vd.Close)
	p := filepath.Join(t.TempDir(), "scene.json")
	writeThumbScene(t, p, 0.4)
	d, _ := detectDoc(p)

	img, meta, transient := buildThumb(env, dir, rig, p, *d)
	if img == nil || transient || meta.Err != "" {
		t.Fatalf("首次渲染失败：%+v", meta)
	}
	if !fileExists(filepath.Join(dir, thumbKey(p)+".png")) {
		t.Fatal("没有写缓存")
	}
	if img, _, _ := buildThumb(env, dir, nil, p, *d); img == nil || img.Bounds().Dx() != thumbW {
		t.Fatal("缓存应在不启动渲染器时命中")
	}

	os.WriteFile(p, []byte(`{"version": 1, "id": `), 0o644)
	if img, meta, _ := buildThumb(env, dir, nil, p, *d); img != nil || meta.Err != "缺少渲染器" {
		t.Fatalf("内容变化后不应命中旧缓存：%+v", meta)
	}
	_, meta, transient = buildThumb(env, dir, rig, p, *d)
	if meta.Err == "" || transient {
		t.Fatalf("坏文件应得到确定性错误：%+v transient=%v", meta, transient)
	}
	if _, m2, _ := buildThumb(env, dir, nil, p, *d); m2.Err != meta.Err {
		t.Fatalf("错误应被缓存：%q vs %q", m2.Err, meta.Err)
	}
}

// 最近作品被移走后保留卡片，缩略图处显示简短状态。
func TestRecentMissingCard(t *testing.T) {
	h := newHarness(t)
	a := h.a
	a.thumbsOff = false
	t.Cleanup(a.closeThumbRig)
	gone := filepath.Join(t.TempDir(), "moved.json")
	a.env.Settings.Recent = []RecentItem{{Path: gone, Title: "搬走的作品"}}
	h.w.Frame()
	h.w.Frame()
	if !h.w.HasText("搬走的作品") || !h.w.HasText(thumbMissing) {
		t.Fatalf("缺失的最近作品应显示卡片与“%s”：%v", thumbMissing, h.w.Texts())
	}
	h.click("打开 搬走的作品")
	if a.page != 0 || a.doc != nil {
		t.Fatalf("点开缺失作品应留在项目页：page=%d", a.page)
	}
}

func jsonStr(s string) string { b, _ := json.Marshal(s); return string(b) }

// 渲染进程卡死：判为暂时性失败、不写缓存，卡死的进程被结束；源文件一改，换新进程重画成功。
func TestThumbHungRendererRecovers(t *testing.T) {
	h := newHarness(t)
	a := h.a
	a.thumbsOff = false
	t.Cleanup(a.closeThumbRig)
	old := thumbRenderTimeout
	thumbRenderTimeout = 300 * time.Millisecond
	t.Cleanup(func() { thumbRenderTimeout = old })
	realBin := a.env.ViewdBin
	fake := filepath.Join(t.TempDir(), "hung-viewd")
	os.WriteFile(fake, []byte("#!/bin/sh\nexec sleep 30\n"), 0o755)
	a.env.ViewdBin = fake

	p := filepath.Join(t.TempDir(), "scene.json")
	writeThumbScene(t, p, 0.3)
	cards := []card{{Path: p}}
	a.pumpThumbs(cards)
	hung := a.thumbAux().rig
	if hung == nil {
		t.Fatal("应已创建缩略图渲染进程")
	}
	drainUntil(t, a, func() bool { return !a.thumbBusy })
	if a.thumbErr[p] != thumbFailed || a.thumbs[p] != nil {
		t.Fatalf("卡死应显示失败：err=%q", a.thumbErr[p])
	}
	if a.thumbAux().rig != nil || a.thumbVD != nil {
		t.Fatal("卡死的渲染进程应被换下")
	}
	if fileExists(filepath.Join(a.thumbCacheDir(), thumbKey(p)+".json")) {
		t.Fatal("暂时性失败不应写缓存")
	}
	cmd := viewdCmd(hung.vd, 5*time.Second)
	if cmd == nil {
		t.Fatal("没有拿到卡死进程")
	}
	gone := false
	for i := 0; i < 160 && !gone; i++ {
		gone = cmd.Process.Signal(syscall.Signal(0)) != nil
		time.Sleep(50 * time.Millisecond)
	}
	if !gone {
		t.Fatal("卡死的渲染进程没有被结束")
	}

	a.env.ViewdBin = realBin
	writeThumbScene(t, p, 0.65)
	a.thumbAux().checked = time.Time{}
	a.pumpThumbs(cards)
	drainUntil(t, a, func() bool { return a.thumbs[p] != nil })
}

func drainUntil(t *testing.T, a *App, cond func() bool) {
	t.Helper()
	deadline := time.Now().Add(15 * time.Second)
	for !cond() {
		if time.Now().After(deadline) {
			t.Fatal("等待缩略图超时")
		}
		select {
		case fn := <-a.postQ:
			fn()
		case <-time.After(20 * time.Millisecond):
		}
	}
}
