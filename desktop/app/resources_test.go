package main

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"image"
	"image/draw"
	"image/png"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func (h *harness) resourceDialog() {
	h.t.Helper()
	h.click("更多")
	if err := h.w.ChooseMenuItem("准备游戏资源"); err != nil {
		h.t.Fatal(err, h.w.Menu())
	}
	h.pump(func() bool { return h.a.confirm != nil && strings.Contains(h.a.confirm.Body, "Mojang") }, "本机检查")
}

func TestResourceConsent(t *testing.T) {
	h := newHarness(t)
	a := h.a
	var network atomic.Int32
	a.env.visuals.run = func(args ...string) resourceReply {
		if args[0] != "resolve" {
			network.Add(1)
			return resourceReply{Code: "network"}
		}
		return resourceReply{OK: true, State: "missing"}
	}
	h.w.Frame()
	if h.w.HasText("准备游戏资源") || a.confirm != nil {
		t.Fatal("首页主动弹出资源入口")
	}
	h.resourceDialog()
	for _, s := range []string{"1.21.11", "本人", "使用", "64 MiB", "不代签"} {
		if !strings.Contains(a.confirm.Body, s) {
			t.Fatalf("确认内容缺少 %s", s)
		}
	}
	q := QA{a: a, t0: time.Now()}
	q.exec(map[string]any{"cmd": "confirm", "label": "我有使用权，查询大小"})
	if a.confirm == nil || network.Load() != 0 {
		t.Fatal("QA 越过授权")
	}
	h.click("取消")
	if network.Load() != 0 {
		t.Fatal("取消时联网")
	}
	h.resourceDialog()
	h.click("我有使用权，查询大小")
	h.pump(func() bool { return a.confirm != nil && strings.Contains(a.confirm.Body, "重试") }, "失败反馈")
	h.click("重试")
	h.pump(func() bool { return a.confirm != nil && strings.Contains(a.confirm.Body, "64 MiB") }, "重试须重新确认")
	if network.Load() != 1 {
		t.Fatal("失败重试自动联网")
	}
	for _, flag := range []string{"--authorized", "--online", "--prepare", "--client-jar"} {
		if _, _, err := parseLaunch([]string{"dir", flag, "yes"}); err == nil {
			t.Fatal(flag)
		}
	}
}

func resourcesFixture(t *testing.T) (*harness, string) {
	t.Helper()
	h := newHarness(t)
	dir := filepath.Join(t.TempDir(), "synthetic")
	fx := h.a.env.StudioFx()
	if !fx.Found {
		t.Skip(fx.Hint)
	}
	cmd := exec.Command("python3", "-B", filepath.Join(h.root, "desktop/qa/resources.py"), "fixtures", dir, fx.Path)
	if b, err := cmd.CombinedOutput(); err != nil {
		t.Fatal(err, string(b))
	}
	t.Setenv("HOME", filepath.Join(dir, "home"))
	t.Setenv("XDG_CACHE_HOME", filepath.Join(dir, "home"))
	h.a.env.visuals.run = func(args ...string) resourceReply {
		return resourceCommand(context.Background(), filepath.Join(dir, "runtime"), args...)
	}
	return h, dir
}

func (h *harness) deliveryFrame(tick float64) *App {
	h.t.Helper()
	v := h.a.viewer
	h.pump(func() bool {
		if v.target.problem != "" {
			h.t.Fatal(v.target.problem)
		}
		return v.accepted != 0 && v.hasFrame && v.frame.Rev == v.accepted && v.frame.Tick == tick && v.frame.Key == v.reqKey
	}, "交付帧")
	return v
}

func compareWithCLI(t *testing.T, dir, zip string, img *image.RGBA, tick int) {
	t.Helper()
	bin := os.Getenv("STUDIO_FX_PREVIEW_BIN")
	if bin == "" {
		t.Log("未设置 STUDIO_FX_PREVIEW_BIN，跳过独立 CLI 像素比对")
		return
	}
	out, err := os.MkdirTemp(filepath.Join(dir, "home"), "reference-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(out)
	args := []string{filepath.Join(dir, "bundle"), "--effect", "ribbon", "--size", fmt.Sprintf("%dx%d", img.Rect.Dx(), img.Rect.Dy()), "--ticks", fmt.Sprint(tick), "--out", out, "--no-video"}
	want := 1 // missing texture diagnostics still produce the fallback image
	if zip != "" {
		args = append(args, "--client-jar", zip)
		want = 0
	}
	cmd := exec.Command(bin, args...)
	_ = cmd.Run()
	if cmd.ProcessState == nil || cmd.ProcessState.ExitCode() != want {
		t.Fatal("独立预览未得到预期状态", cmd.ProcessState)
	}
	f, err := os.Open(filepath.Join(out, "ribbon", "frames", fmt.Sprintf("tick_%d.png", tick)))
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	ref, err := png.Decode(f)
	if err != nil {
		t.Fatal(err)
	}
	rgba := image.NewRGBA(ref.Bounds())
	draw.Draw(rgba, rgba.Rect, ref, image.Point{}, draw.Src)
	if !bytes.Equal(img.Pix, rgba.Pix) {
		t.Fatalf("交付帧与 studio-fx-preview 不一致 %s %s", sha(img.Pix), sha(rgba.Pix))
	}
	t.Logf("CLI 逐像素一致，使用缓存 %t，tick %d，RGBA SHA256 %s", zip != "", tick, sha(img.Pix))
}

func TestBundlePrepareOfflineAndFallback(t *testing.T) {
	h, dir := resourcesFixture(t)
	a := h.a
	bundle := filepath.Join(dir, "bundle")
	draft := filepath.Join(dir, "project")
	calls := func() string { return string(mustRead(filepath.Join(dir, "calls"))) }
	path, opt, err := parseLaunch([]string{bundle, "--effect=ribbon", "--tick", "9"})
	if err != nil || a.OpenWith(path, opt) != nil {
		t.Fatal(err)
	}
	v := h.deliveryFrame(9)
	if len(v.target.effects) != 2 || !v.target.partial || v.usesResources || !h.w.HasText("画面来源 交付预览") || h.w.HasText("编辑") {
		t.Fatal("空缓存来源/只读界面")
	}
	before := v.frame.Img
	compareWithCLI(t, dir, "", before, 9)
	v.OrbitBy(17, 4)
	v.SetTick(22)
	h.deliveryFrame(22)
	orbit := v.orbit
	h.resourceDialog()
	if calls() != "" {
		t.Fatal("未确认即联网")
	}
	h.click("我有使用权，查询大小")
	h.pump(func() bool { return a.confirm != nil && strings.Contains(a.confirm.Body, "本次需要下载") }, "清单")
	if strings.Count(calls(), "\n") != 2 || strings.Contains(calls(), "client.jar") {
		t.Fatal(calls())
	}
	q := QA{a: a, t0: time.Now()}
	q.exec(map[string]any{"cmd": "confirm", "label": "确认下载并准备"})
	if a.preparing || a.confirm == nil {
		t.Fatal("QA 代替用户确认")
	}
	h.click("确认下载并准备")
	h.pump(func() bool { return !a.preparing && v.usesResources && v.frame.Rev == v.accepted && v.accepted != 0 }, "准备后原位更新")
	if v.orbit != orbit || v.tick != 22 || v.camMode != 0 || v.target.partial || v.frame.Parts == 0 {
		t.Fatalf("视角/时间/粒子异常 %+v", v.frame.Cam)
	}
	v.UseSceneCamera()
	h.deliveryFrame(22)
	zip := a.env.visuals.resolve()
	compareWithCLI(t, dir, zip, v.frame.Img, 22)
	v.SetTick(9)
	h.deliveryFrame(9)
	compareWithCLI(t, dir, zip, v.frame.Img, 9)
	changed, teal := 0, 0
	for i := 0; i < len(before.Pix); i += 4 {
		b, p := before.Pix[i:i+4], v.frame.Img.Pix[i:i+4]
		if !bytes.Equal(b, p) {
			changed++
			if p[0] < 40 && p[1] > 100 && p[2] > 100 {
				teal++
			}
		}
	}
	t.Logf("无粒子帧改变 %d 像素，其中合成蓝绿条纹 %d 像素", changed, teal)
	if changed < 1000 || teal < 1000 {
		t.Fatal("指定纹理未生效")
	}
	snap := v.frame
	v.SetTick(22)
	if v.frame.Tick != 22 || v.target.hits == 0 {
		t.Fatal("未复用上一帧")
	}
	v.onFrame(snap)
	if v.frame.Tick != 22 || v.staleFrames == 0 {
		t.Fatal("迟到帧覆盖了缓存命中")
	}
	for i := 0; i < 90; i++ {
		v.SetTick(float64(i % 50))
	}
	h.deliveryFrame(39)
	if strings.Count(calls(), "\n") != 3 {
		t.Fatal("非预期传输", calls())
	}
	if err := os.Rename(filepath.Join(dir, "mock.zip"), filepath.Join(dir, "offline")); err != nil {
		t.Fatal(err)
	}
	a.closeViewer()
	a.env.visuals.zip = ""
	a.env.visuals.retryAfter = time.Time{}
	a.OpenWith(filepath.Join(bundle, "manifest.json"), opt)
	v = h.deliveryFrame(9)
	if !bytes.Equal(v.frame.Img.Pix, snap.Img.Pix) {
		t.Fatal("断网重新打开画面不符")
	}
	data, _ := json.Marshal(v.stateJSON())
	if bytes.Contains(data, []byte(filepath.Join(dir, "private"))) || bytes.Contains(data, []byte(".tickstage-view-")) {
		t.Fatal("QA 泄露私有路径")
	}
	a.Open(draft)
	h.pump(func() bool { return h.settled() && a.usesResources }, "草稿补齐")
	if !h.w.HasText("画面来源 离线预览") {
		t.Fatal("草稿错误标为交付")
	}
	a.SetEdit("/seed", 2, "种子")
	a.OrbitBy(19, 7)
	a.SetTick(17)
	h.pump(func() bool { return len(a.pending) == 0 && a.frame.Tick == 17 }, "草稿更新")
	saved := a.orbit
	a.OpenWith(bundle, OpenOpts{Effect: "second", HasTick: true, Tick: 20})
	v = h.deliveryFrame(20)
	if v.target.effect != "second" {
		t.Fatal("选片失败")
	}
	h.click("返回")
	if a.viewer != nil || len(a.edits) != 1 || a.tick != 17 || saved != a.orbit {
		t.Fatal("返回丢稿或视角变化")
	}
	if err := os.WriteFile(zip, []byte("damaged"), 0600); err != nil {
		t.Fatal(err)
	}
	a.OpenWith(bundle, opt)
	v = h.deliveryFrame(9)
	if v.usesResources || !bytes.Equal(before.Pix, v.frame.Img.Pix) || strings.Count(calls(), "\n") != 3 {
		t.Fatal("损坏后未离线回退")
	}
	if len(a.env.Settings.Recent) != 1 || a.env.Settings.Recent[0].Path != filepath.Join(draft, "scene.json") {
		t.Fatal("交付预览进入作品库")
	}
	filepath.WalkDir(dir, func(path string, d os.DirEntry, err error) error {
		if err != nil || strings.HasPrefix(d.Name(), ".tickstage-view-") {
			t.Fatal("残留临时资源", err)
		}
		return nil
	})
}

func TestDeliveryRejectsBrokenBundle(t *testing.T) {
	h, dir := resourcesFixture(t)
	a := h.a
	path := filepath.Join(dir, "bundle")
	os.WriteFile(filepath.Join(path, "resourcepack.zip"), []byte("invalid"), 0600)
	a.Open(path)
	h.pump(func() bool { return a.viewer.target.problem != "" }, "拒绝损坏的包")
	if a.viewer.hasFrame || !strings.Contains(a.viewer.target.problem, "核验失败") {
		t.Fatal(a.viewer.target.problem)
	}
}

func TestResourceLookupMemo(t *testing.T) {
	h, dir := resourcesFixture(t)
	v := &h.a.env.visuals
	if r := v.run("prepare", "--online", "--authorized"); !r.OK {
		t.Fatal(r.Code)
	}
	count := 0
	original := v.run
	v.run = func(args ...string) resourceReply { count++; return original(args...) }
	for range 30 {
		if v.resolve() == "" {
			t.Fatal("未解析缓存")
		}
	}
	if count != 1 {
		t.Fatal("重复校验", count)
	}
	if _, err := privateScratch(v.zip, dir); err == nil {
		t.Fatal("允许在工程内部写入缓存")
	}
}

func TestDeliveryComponentRepair(t *testing.T) {
	h := newHarness(t)
	h.a.env.ViewdBin = filepath.Join(t.TempDir(), "absent")
	dir := t.TempDir()
	t.Setenv("HOME", dir)
	if err := os.WriteFile(filepath.Join(dir, "manifest.json"), []byte("{}"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := h.a.Open(dir); err != nil {
		t.Fatal(err)
	}
	h.pump(func() bool { return h.a.viewer.target.problem != "" }, "缺失组件提示")
	if !h.w.HasText("desktop/run.sh") || !h.w.HasText("重试") || h.a.confirm != nil {
		t.Fatal(h.w.Texts())
	}
}

func TestDeliveryScrubAndLateResults(t *testing.T) {
	h, dir := resourcesFixture(t)
	a := h.a
	bundle := filepath.Join(dir, "bundle")
	a.OpenWith(bundle, OpenOpts{Effect: "ribbon"})
	v := h.deliveryFrame(30)
	rev := v.accepted
	first := v.frame
	bar, ok := h.w.Find("播放进度")
	if !ok {
		t.Fatal("缺少进度条")
	}
	mid, y := bar.X+bar.W/2, bar.Y+bar.H/2
	h.w.Press(mid, y)
	h.w.Move(mid+bar.W/4, y)
	h.w.Release(mid+bar.W/4, y)
	h.w.Frame()
	if v.tick < 75 || v.tick > 85 {
		t.Fatal("拖动未定位到粒子尾段", v.tick)
	}
	h.deliveryFrame(v.tick)
	h.click("播放（空格）")
	h.w.Advance(200 * time.Millisecond)
	h.w.Frame()
	v.onFrame(first)
	if v.frame.Tick == first.Tick {
		t.Fatal("播放时旧帧回写")
	}
	h.click("暂停（空格）")
	a.OpenWith(bundle, OpenOpts{Effect: "second", Tick: 34.5, HasTick: true})
	h.deliveryFrame(34.5)
	v.bundleLoaded(LoadResult{Token: rev, OK: true, SceneID: "ribbon"})
	v.onFrame(first)
	if v.target.effect != "second" || v.frame.Tick != 34.5 || v.accepted == rev {
		t.Fatal("异步切换后又变回前一部作品")
	}
}

func TestDraftUsesCacheWithoutChangingAuthorFiles(t *testing.T) {
	h, dir := resourcesFixture(t)
	a := h.a
	draft := filepath.Join(dir, "project")
	authored := filepath.Join(dir, "authored")
	open := func(path string) *image.RGBA {
		h.t.Helper()
		if err := a.OpenWith(path, OpenOpts{Tick: 9, HasTick: true}); err != nil {
			t.Fatal(err)
		}
		h.pump(func() bool { return h.settled() && a.frame.Tick == 9 && a.frame.Img.Bounds().Dx() > 960 }, "草稿")
		return a.frame.Img
	}
	own := open(authored)
	before := open(draft)
	a.SetEdit("/seed", 2, "种子")
	h.pump(func() bool { return len(a.pending) == 0 && h.settled() }, "编辑草稿")
	a.SetTick(11)
	a.OrbitBy(11, 2)
	orbit := a.orbit
	h.resourceDialog()
	h.click("我有使用权，查询大小")
	h.pump(func() bool { return a.confirm != nil && strings.Contains(a.confirm.Body, "本次需要下载") }, "计划")
	h.click("确认下载并准备")
	h.pump(func() bool { return a.usesResources && h.settled() && a.frame.Tick == 11 }, "补齐草稿")
	if len(a.edits) != 1 || a.orbit != orbit || a.tick != 11 || len(a.editUndo) != 1 {
		t.Fatal("准备后丢失本地修改或视角")
	}
	for _, d := range a.currentWatch() {
		if strings.Contains(d, ".tickstage-view-") || strings.Contains(d, filepath.Join(dir, "private")) {
			t.Fatal("私有缓存被纳入项目依赖")
		}
	}
	if b := a.stateJSON(); strings.Contains(jsonText(b), filepath.Join(dir, "private")) {
		t.Fatal("私有路径泄露")
	}
	a.DiscardEdits()
	h.pump(func() bool { return len(a.pending) == 0 && h.settled() }, "撤回")
	if after := open(authored); a.usesResources || !bytes.Equal(after.Pix, own.Pix) {
		t.Fatal("覆盖了作者自带资源")
	}
	if after := open(draft); !a.usesResources || bytes.Equal(after.Pix, before.Pix) {
		t.Fatal("缺失贴图未补齐")
	}
	if fileExists(filepath.Join(draft, "pack/assets/minecraft")) {
		t.Fatal("游戏资源写回草稿")
	}
}

func TestBundleAuthorOverrides(t *testing.T) {
	h, dir := resourcesFixture(t)
	a := h.a
	bundle := filepath.Join(dir, "owned-bundle")
	a.OpenWith(bundle, OpenOpts{Effect: "ribbon", HasTick: true, Tick: 22})
	v := h.deliveryFrame(22)
	before := v.frame.Img
	if v.frame.Parts == 0 || v.target.partial || v.usesResources {
		t.Fatal("作者自带的粒子或模型未正确显示")
	}
	if r := a.env.visuals.run("prepare", "--online", "--authorized"); !r.OK {
		t.Fatal(r.Code)
	}
	a.env.visuals.retryAfter = time.Time{}
	v.loadBundle(true)
	h.deliveryFrame(22)
	if v.usesResources || v.target.partial || !bytes.Equal(before.Pix, v.frame.Img.Pix) {
		t.Fatal("本机缓存覆盖了作者自带的模型贴图或粒子")
	}
}
