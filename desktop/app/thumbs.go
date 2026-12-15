package main

// 项目页缩略图。调度只在主线程：一次只做一张，做完在结果回调里直接排下一张，
// 不依赖界面重绘推进（窗口在后台时也不会停在第一张）。
// 渲染用一个独立的 viewd，队列空闲几秒后关闭；正在观看/编辑作品时不排新任务。
// 结果按“源文件 + 依赖 + 渲染器”的大小与修改时间缓存在配置目录旁，签名一变即重画。

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"image"
	"image/png"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"sync/atomic"
	"time"

	"github.com/egoist/mygo/ui"
)

const (
	thumbW, thumbH    = 480, 270
	thumbCacheVer     = 1
	thumbCacheMax     = 64
	thumbIdleClose    = 5 * time.Second
	thumbRecheckEvery = 1500 * time.Millisecond
	thumbBuildTimeout = 20 * time.Second
)

var thumbRenderTimeout = 8 * time.Second

// 卡片上的简短状态。
const (
	thumbMissing   = "找不到文件"
	thumbUntrusted = "未受信"
	thumbFailed    = "无法预览"
)

type thumbDep struct {
	P string `json:"p"`
	N int64  `json:"n"`
	T int64  `json:"t"`
}

type thumbMeta struct {
	V    int        `json:"v"`
	Path string     `json:"path"`
	Deps []thumbDep `json:"deps"`
	Err  string     `json:"err,omitempty"`
}

// thumbRig：缩略图专用的 viewd 及其回调通道。只在主线程创建与关闭。
type thumbRig struct {
	vd    *Viewd
	load  chan LoadResult
	frame chan FrameResult
	fail  chan error
}

type thumbAux struct {
	last    []card
	deps    map[string][]thumbDep // 已出结果（图或错误）的依赖签名
	checked time.Time
	rig     *thumbRig
	idleGen int
	idleArm bool
}

var (
	thumbAuxes = map[*App]*thumbAux{} // 只在主线程读写
	thumbSeq   atomic.Uint64
)

func (a *App) thumbAux() *thumbAux {
	x := thumbAuxes[a]
	if x == nil {
		x = &thumbAux{deps: map[string][]thumbDep{}}
		thumbAuxes[a] = x
	}
	return x
}

func isMissing(err error) bool { return errors.Is(err, fs.ErrNotExist) }

func (a *App) thumbCacheDir() string { return filepath.Join(filepath.Dir(a.env.Config), "thumbs") }

// pumpThumbs 由项目页每次构建调用，也由上一张的结果回调调用。
func (a *App) pumpThumbs(cards []card) {
	if a.thumbsOff {
		return
	}
	x := a.thumbAux()
	x.last = cards
	if time.Since(x.checked) > thumbRecheckEvery {
		x.checked = time.Now()
		for p, deps := range x.deps {
			if !depsValid(deps) {
				delete(x.deps, p)
				delete(a.thumbs, p)
				delete(a.thumbErr, p)
			}
		}
		for p, e := range a.thumbErr {
			if e == thumbUntrusted && a.env.Trusted(p) {
				delete(a.thumbErr, p)
			}
		}
	}
	if a.thumbBusy {
		return
	}
	// 纯 JSON 场景先做（最快），需要 node 合成/构建的随后。
	for pass := 0; pass < 2; pass++ {
		for _, cd := range cards {
			p := cd.Path
			if a.thumbs[p] != nil || a.thumbErr[p] != "" {
				continue
			}
			d, err := detectDoc(p)
			if err != nil {
				a.thumbErr[p] = thumbMissing
				if !errors.Is(err, fs.ErrNotExist) {
					a.thumbErr[p] = thumbFailed
				}
				x.deps[p] = []thumbDep{sigDep(p)}
				continue
			}
			if d.Kind == SrcScript && !a.env.Trusted(d.Path) {
				a.thumbErr[p] = thumbUntrusted
				continue
			}
			if (pass == 0) != (d.Kind == SrcScene) {
				continue
			}
			a.startThumb(p, *d)
			return
		}
	}
	a.scheduleThumbIdle()
}

func (a *App) startThumb(path string, d Doc) {
	x := a.thumbAux()
	a.thumbBusy = true
	x.idleGen++
	x.idleArm = false
	if x.rig == nil && fileExists(a.env.ViewdBin) {
		x.rig = newThumbRig(a.env.ViewdBin)
		a.thumbVD = x.rig.vd // 关窗时 main.go 负责关闭
	}
	rig, env, dir := x.rig, a.env, a.thumbCacheDir()
	go func() {
		img, meta, transient := buildThumb(env, dir, rig, path, d)
		var bm *ui.Bitmap
		if img != nil {
			bm = ui.NewBitmap(img)
		}
		a.post(func() { a.finishThumb(path, rig, bm, meta, transient) })
	}()
}

func (a *App) finishThumb(path string, rig *thumbRig, bm *ui.Bitmap, meta thumbMeta, transient bool) {
	x := a.thumbAux()
	a.thumbBusy = false
	if transient && rig != nil && x.rig == rig {
		// 超时或渲染进程异常：换一个新的，避免迟到的结果串到下一张。
		a.closeThumbRig()
	}
	if bm != nil {
		a.thumbs[path] = bm
		delete(a.thumbErr, path)
	} else {
		a.thumbErr[path] = thumbFailed
	}
	if len(meta.Deps) == 0 {
		meta.Deps = collectDeps([]string{path}) // 暂时性失败：源文件一改就重试
	}
	x.deps[path] = meta.Deps
	a.logf("thumb %s ok=%v %s", filepath.Base(path), bm != nil, meta.Err)
	if a.page != 1 {
		a.pumpThumbs(x.last)
	} else {
		a.scheduleThumbIdle() // 正在看作品：不排新任务，渲染进程稍后关闭
	}
}

func (a *App) scheduleThumbIdle() {
	x := a.thumbAux()
	if x.rig == nil || x.idleArm {
		return
	}
	x.idleGen++
	x.idleArm = true
	gen := x.idleGen
	time.AfterFunc(thumbIdleClose, func() {
		a.post(func() {
			if x.idleGen == gen && !a.thumbBusy {
				x.idleArm = false
				a.closeThumbRig()
			}
		})
	})
}

func (a *App) closeThumbRig() {
	x := a.thumbAux()
	if x.rig == nil {
		return
	}
	vd := x.rig.vd
	vd.Close()
	if a.thumbVD == vd {
		a.thumbVD = nil
	}
	x.rig = nil
}

func viewdCmd(v *Viewd, wait time.Duration) *exec.Cmd {
	for end := time.Now().Add(wait); ; time.Sleep(50 * time.Millisecond) {
		v.mu.Lock()
		cmd := v.cmd
		v.mu.Unlock()
		if cmd != nil && cmd.Process != nil {
			return cmd
		}
		if time.Now().After(end) {
			return nil
		}
	}
}

func newThumbRig(bin string) *thumbRig {
	r := &thumbRig{vd: NewViewd(bin), load: make(chan LoadResult, 4), frame: make(chan FrameResult, 4), fail: make(chan error, 4)}
	r.vd.OnLoad = func(v LoadResult) { trySend(r.load, v) }
	r.vd.OnFrame = func(v FrameResult) { trySend(r.frame, v) }
	r.vd.OnFailure = func(_ uint64, err error) { trySend(r.fail, err) }
	return r
}

func trySend[T any](ch chan T, v T) {
	select {
	case ch <- v:
	default:
	}
}

// buildThumb 在后台运行：先查缓存，未命中再合成并渲染。transient 表示失败可能是暂时的（不缓存、需换渲染进程）。
func buildThumb(env *Env, dir string, rig *thumbRig, path string, d Doc) (img image.Image, meta thumbMeta, transient bool) {
	key := thumbKey(path)
	if m, ok := readThumbMeta(dir, key, path); ok {
		if m.Err != "" {
			return nil, m, false
		}
		if im, err := readPNG(filepath.Join(dir, key+".png")); err == nil {
			return im, m, false
		}
	}
	meta = thumbMeta{V: thumbCacheVer, Path: path}
	if rig == nil {
		meta.Err = "缺少渲染器"
		return nil, meta, true
	}
	r, ok := readSnapshotTimeout(d, env)
	extra := []string{path, env.ViewdBin}
	if d.Kind == SrcScript {
		extra = append(extra, scriptSiblings(env, d.Path)...)
	}
	if !ok {
		meta.Err = "构建超时"
		return nil, meta, true
	}
	if r.problem != nil || r.snap == nil {
		meta.Err = "预览失败"
		if r.problem != nil {
			meta.Err = r.problem.Message
		}
		meta.Deps = collectDeps(append(extra, r.watch...))
		writeThumbCache(dir, key, meta, nil)
		return nil, meta, false
	}
	files := append(extra, r.watch...)
	for f := range r.snap.Files {
		files = append(files, f)
	}
	f := filepath.Join(env.Cache, fmt.Sprintf("thumb-%d.json", time.Now().UnixNano()))
	if err := os.WriteFile(f, r.snap.Raw, 0o644); err != nil {
		meta.Err = err.Error()
		return nil, meta, true
	}
	defer os.Remove(f)
	rgba, deps, transient, err := renderThumbOnce(rig, f, r.snap.BaseDir)
	meta.Deps = collectDeps(append(files, deps...))
	if err != nil {
		meta.Err = err.Error()
		if !transient {
			writeThumbCache(dir, key, meta, nil)
		}
		return nil, meta, transient
	}
	writeThumbCache(dir, key, meta, rgba)
	return rgba, meta, false
}

func readSnapshotTimeout(d Doc, env *Env) (readResult, bool) {
	ch := make(chan readResult, 1)
	go func() { ch <- readSnapshot(d, env) }()
	select {
	case r := <-ch:
		return r, true
	case <-time.After(thumbBuildTimeout):
		return readResult{}, false
	}
}

func renderThumbOnce(rig *thumbRig, file, baseDir string) (*image.RGBA, []string, bool, error) {
	drain(rig.load)
	drain(rig.frame)
	drain(rig.fail)
	token := 1<<40 + thumbSeq.Add(1)
	src := LoadRequest{Token: token, Path: file, BaseDir: baseDir}
	rig.vd.Load(src)
	deadline := time.After(thumbRenderTimeout)
	var lr LoadResult
	for lr.Token != token {
		select {
		case lr = <-rig.load:
		case err := <-rig.fail:
			return nil, nil, true, err
		case <-deadline:
			return nil, nil, true, errors.New("渲染超时")
		}
	}
	if !lr.OK {
		msg := "渲染失败"
		if len(lr.Errors) > 0 {
			msg = lr.Errors[0].Message
		}
		return nil, lr.Deps, false, errors.New(msg)
	}
	seq := rig.vd.RequestFrame(FrameRequest{Source: &src, Tick: float64(lr.Duration) * 0.6, W: thumbW, H: thumbH})
	for {
		select {
		case fr := <-rig.frame:
			if fr.Seq != seq || fr.Rev != token {
				continue
			}
			if !fr.OK || fr.Img == nil {
				return nil, lr.Deps, true, errors.New("渲染失败")
			}
			return fr.Img, lr.Deps, false, nil
		case err := <-rig.fail:
			return nil, nil, true, err
		case <-deadline:
			return nil, nil, true, errors.New("渲染超时")
		}
	}
}

func drain[T any](ch chan T) {
	for {
		select {
		case <-ch:
		default:
			return
		}
	}
}

// ---- 磁盘缓存 ----

func thumbKey(path string) string {
	s := sha256.Sum256([]byte(path))
	return hex.EncodeToString(s[:10])
}

func sigDep(p string) thumbDep {
	st, err := os.Stat(p)
	if err != nil {
		return thumbDep{P: p, N: -1}
	}
	return thumbDep{P: p, N: st.Size(), T: st.ModTime().UnixNano()}
}

func collectDeps(paths []string) []thumbDep {
	seen := map[string]bool{}
	var out []thumbDep
	for _, p := range paths {
		if p == "" || seen[p] {
			continue
		}
		seen[p] = true
		out = append(out, sigDep(p))
	}
	sort.Slice(out, func(i, j int) bool { return out[i].P < out[j].P })
	return out
}

func depsValid(deps []thumbDep) bool {
	for _, d := range deps {
		if sigDep(d.P) != d {
			return false
		}
	}
	return true
}

// scriptSiblings：TS 脚本的导入看不到，用同目录脚本与 sdk 源码的签名近似它的依赖。
func scriptSiblings(env *Env, script string) []string {
	var out []string
	for _, dir := range []string{filepath.Dir(script), filepath.Join(env.Root, "sdk/src")} {
		ents, _ := os.ReadDir(dir)
		for _, e := range ents {
			n := e.Name()
			if !e.IsDir() && (strings.HasSuffix(n, ".ts") || strings.HasSuffix(n, ".mts")) {
				out = append(out, filepath.Join(dir, n))
			}
		}
	}
	return out
}

func readThumbMeta(dir, key, path string) (thumbMeta, bool) {
	var m thumbMeta
	b, err := os.ReadFile(filepath.Join(dir, key+".json"))
	if err != nil || json.Unmarshal(b, &m) != nil {
		return m, false
	}
	if m.V != thumbCacheVer || m.Path != path || len(m.Deps) == 0 || !depsValid(m.Deps) {
		return m, false
	}
	return m, true
}

func writeThumbCache(dir, key string, m thumbMeta, img image.Image) {
	if len(m.Deps) == 0 || os.MkdirAll(dir, 0o755) != nil {
		return
	}
	if img != nil {
		var buf bytes.Buffer
		enc := png.Encoder{CompressionLevel: png.BestSpeed}
		if enc.Encode(&buf, img) != nil || writeAtomic(filepath.Join(dir, key+".png"), buf.Bytes()) != nil {
			return
		}
	} else {
		os.Remove(filepath.Join(dir, key+".png"))
	}
	b, _ := json.Marshal(m)
	if writeAtomic(filepath.Join(dir, key+".json"), b) == nil {
		pruneThumbCache(dir)
	}
}

// pruneThumbCache：只保留最近写入的若干条。
func pruneThumbCache(dir string) {
	ents, err := os.ReadDir(dir)
	if err != nil {
		return
	}
	type ent struct {
		key string
		t   time.Time
	}
	var metas []ent
	for _, e := range ents {
		if !strings.HasSuffix(e.Name(), ".json") {
			continue
		}
		if info, err := e.Info(); err == nil {
			metas = append(metas, ent{strings.TrimSuffix(e.Name(), ".json"), info.ModTime()})
		}
	}
	if len(metas) <= thumbCacheMax {
		return
	}
	sort.Slice(metas, func(i, j int) bool { return metas[i].t.After(metas[j].t) })
	for _, m := range metas[thumbCacheMax:] {
		os.Remove(filepath.Join(dir, m.key+".json"))
		os.Remove(filepath.Join(dir, m.key+".png"))
	}
}
