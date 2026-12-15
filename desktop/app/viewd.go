package main

// 渲染侧车客户端：一个后台 goroutine 串行地与 tickstage-viewd 通信。
// 载入优先于出帧；出帧只保留最新的一次请求（拖动时旧请求直接丢弃）。

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"image"
	"io"
	"os"
	"os/exec"
	"sync"
	"time"
)

type CamPose struct {
	Eye    [3]float64 `json:"eye"`
	Target [3]float64 `json:"target"`
	Fov    float64    `json:"fov"`
}

type DisplayState struct {
	ID    string     `json:"id"`
	T     [3]float64 `json:"t"`
	R     [3]float64 `json:"r"`
	S     [3]float64 `json:"s"`
	Size  [3]float64 `json:"size"`
	Color [3]float64 `json:"color"`
}

type Issue struct {
	Code    string `json:"code"`
	Message string `json:"message"`
	Path    string `json:"path,omitempty"`
	Pointer string `json:"pointer,omitempty"`
	Hint    string `json:"hint,omitempty"`
}

type targetInfo struct {
	EffectTicks   int      `json:"effectTicks"`
	Effects       []string `json:"effects"`
	UsesResources bool     `json:"usesResources"`
	Partial       bool     `json:"partial"`
}
type viewdHead struct {
	targetInfo
	Op          string         `json:"op"`
	ID          uint64         `json:"id"`
	OK          bool           `json:"ok"`
	Rev         uint64         `json:"rev"`
	Bytes       int            `json:"bytes"`
	Width       int            `json:"width"`
	Height      int            `json:"height"`
	Tick        float64        `json:"tick"`
	Particles   int            `json:"particles"`
	Displays    []DisplayState `json:"displays"`
	SceneCamera CamPose        `json:"sceneCamera"`
	Camera      CamPose        `json:"camera"`
	Ms          float64        `json:"ms"`
	Errors      []Issue        `json:"errors"`
	Warnings    []Issue        `json:"warnings"`
	Deps        []string       `json:"deps"`
	Root        string         `json:"root"`
	SceneID     string         `json:"sceneId"`
	Duration    int            `json:"durationTicks"`
	Adapter     string         `json:"adapter"`
	Layers      []LayerReport  `json:"layers"`
	IDs         []string       `json:"ids"`
	Samples     []ScanSample   `json:"samples"`
}

// LayerReport：viewd 载入时各 x-layers 轨道的报告摘要。
type LayerReport struct {
	Index     int     `json:"index"`
	ID        string  `json:"id"`
	Kind      string  `json:"kind"`
	StartTick float64 `json:"startTick"`
	TimeScale float64 `json:"timeScale"`
	Stats     struct {
		DurationTicks float64 `json:"durationTicks"`
		Entities      int     `json:"entities"`
	} `json:"stats"`
	Fidelity []string `json:"fidelity"`
}

// ScanSample：某 tick 的求值结果（不渲染）。D 每项为 [x, y, z, 可见]。
type ScanSample struct {
	T   float64      `json:"t"`
	P   int          `json:"p"`
	PE  []int        `json:"pe"`
	D   [][4]float64 `json:"d"`
	Cam [3]any       `json:"cam"`
}

func (s ScanSample) Camera() CamPose {
	var c CamPose
	if v, ok := s.Cam[0].([]any); ok && len(v) == 3 {
		for i := range v {
			c.Eye[i], _ = v[i].(float64)
		}
	}
	if v, ok := s.Cam[1].([]any); ok && len(v) == 3 {
		for i := range v {
			c.Target[i], _ = v[i].(float64)
		}
	}
	c.Fov, _ = s.Cam[2].(float64)
	return c
}

type ScanResult struct {
	Rev     uint64
	OK      bool
	Errors  []Issue
	IDs     []string
	Samples []ScanSample
	Ms      float64
}

type LoadRequest struct {
	// 内存快照不可变，和编辑器共享。仅在真正载入时落盘，重连也用同一份内容。
	Scene    []byte
	CacheDir string
	Bundle   bool
	Effect   string
	Visuals  *localVisuals
	Token    uint64 // 由文档分配的修订号，作为 viewd 的 load id
	Path     string
	BaseDir  string
}

type LoadResult struct {
	targetInfo
	SceneID     string
	SceneCamera CamPose
	Token       uint64
	OK          bool
	Errors      []Issue
	Warnings    []Issue
	Deps        []string
	Root        string
	Duration    int
	Ms          float64
	Adapter     string
	Layers      []LayerReport
}

type FrameRequest struct {
	Source *LoadRequest // 界面已接受的版本；可能不同于侧车最近一次成功载入的版本
	Key    string
	Tick   float64
	Cam    *CamPose
	W, H   int
}

type FrameResult struct {
	Key      string
	Seq      uint64
	Rev      uint64
	OK       bool
	Errors   []Issue
	Img      *image.RGBA
	Tick     float64
	Disp     []DisplayState
	SceneCam CamPose
	Cam      CamPose
	Parts    int
	Ms       float64 // 侧车内求值 + 渲染
	RoundMs  float64 // 请求到收到完整帧
}

type Viewd struct {
	ctx    context.Context
	cancel context.CancelFunc
	done   chan struct{}
	bin    string

	mu        sync.Mutex
	cond      *sync.Cond
	load      *LoadRequest
	resident  uint64 // 只在 loop 中访问
	frame     *FrameRequest
	scan      *scanReq
	frameSeq  uint64
	closed    bool
	OnLoad    func(LoadResult)
	OnFrame   func(FrameResult)
	OnFailure func(token uint64, err error)
	OnScan    func(ScanResult)

	cmd    *exec.Cmd
	stdin  io.WriteCloser
	stdout *bufio.Reader
}

func NewViewd(bin string) *Viewd {
	ctx, cancel := context.WithCancel(context.Background())
	v := &Viewd{bin: bin, ctx: ctx, cancel: cancel, done: make(chan struct{})}
	v.cond = sync.NewCond(&v.mu)
	go v.loop()
	return v
}

// Load 排入一次载入；未发出的旧载入被替换。
func (v *Viewd) Load(r LoadRequest) {
	v.mu.Lock()
	defer v.mu.Unlock()
	if v.closed {
		return
	}
	v.load = &r
	v.frame = nil
	v.cond.Signal()
}

type scanReq struct {
	load LoadRequest
	step int
}

// Scan 载入场景后逐 tick 求值；未发出的旧扫描被替换。
func (v *Viewd) Scan(r LoadRequest, step int) {
	v.mu.Lock()
	defer v.mu.Unlock()
	if v.closed {
		return
	}
	v.scan = &scanReq{r, step}
	v.cond.Signal()
}

// RequestFrame 排入一次出帧，返回其序号；未发出的旧请求被丢弃。
func (v *Viewd) RequestFrame(r FrameRequest) uint64 {
	v.mu.Lock()
	defer v.mu.Unlock()
	if v.closed {
		return 0
	}
	v.frameSeq++
	v.frame = &r
	v.cond.Signal()
	return v.frameSeq
}

func (v *Viewd) Close() {
	v.mu.Lock()
	v.closed = true
	v.load, v.frame, v.scan = nil, nil, nil
	v.cond.Signal()
	v.mu.Unlock()
	v.cancel()
	<-v.done
}

func (v *Viewd) start() error {
	// Private resource details must never reach application logs.
	cmd := exec.CommandContext(v.ctx, v.bin)
	in, err := cmd.StdinPipe()
	if err != nil {
		return err
	}
	out, err := cmd.StdoutPipe()
	if err != nil {
		return err
	}
	if err := cmd.Start(); err != nil {
		return fmt.Errorf("启动渲染进程 %s 失败：%w", v.bin, err)
	}
	v.mu.Lock()
	v.cmd, v.stdin, v.stdout = cmd, in, bufio.NewReaderSize(out, 1<<20)
	v.mu.Unlock()
	return nil
}

func (v *Viewd) roundtrip(req map[string]any) (viewdHead, []byte, error) {
	b, _ := json.Marshal(req)
	if _, err := v.stdin.Write(append(b, '\n')); err != nil {
		return viewdHead{}, nil, err
	}
	line, err := v.stdout.ReadBytes('\n')
	if err != nil {
		return viewdHead{}, nil, err
	}
	var h viewdHead
	if err := json.Unmarshal(line, &h); err != nil {
		return h, nil, fmt.Errorf("渲染进程回了无法解析的头：%w", err)
	}
	var body []byte
	if h.Bytes > 0 {
		body = make([]byte, h.Bytes)
		if _, err := io.ReadFull(v.stdout, body); err != nil {
			return h, nil, err
		}
	}
	return h, body, nil
}

// 合并、取消或启动失败都不建文件。即使 UI 关闭、回执未消费或侧车崩溃，
// 正在传送的文件也由创建它的 goroutine 在本次调用结束时回收。
func (v *Viewd) loadScene(load *LoadRequest) (viewdHead, error) {
	path := load.Path
	if load.Scene != nil {
		f, err := os.CreateTemp(load.CacheDir, "rev-*.json")
		if err == nil {
			path = f.Name()
			defer os.Remove(path)
			_, err = f.Write(load.Scene)
			if closeErr := f.Close(); err == nil {
				err = closeErr
			}
		}
		if err != nil {
			return viewdHead{Errors: []Issue{{Code: "cache", Message: "写入预览缓存失败：" + err.Error()}}}, nil
		}
	}
	zip := ""
	if load.Visuals != nil {
		zip = load.Visuals.resolve()
	}
	return v.loadFile(load, path, zip)
}

// Resolve once at load time. Never put ZIP paths into load requests, frame
// keys, diagnostics, project files or environment variables.
func (v *Viewd) loadFile(load *LoadRequest, path, zip string) (viewdHead, error) {
	req := map[string]any{"op": "load", "id": load.Token, "path": path}
	if load.BaseDir != "" {
		req["baseDir"] = load.BaseDir
	}
	if load.Bundle {
		req["bundle"], req["effect"] = true, load.Effect
		scratch, err := privateScratch(zip, load.Path)
		if err != nil {
			return viewdHead{Errors: []Issue{{Code: "scratch"}}}, nil
		}
		defer os.RemoveAll(scratch)
		req["scratch"] = scratch
	}
	if zip != "" {
		req["assetsZip"] = zip
	}
	head, _, err := v.roundtrip(req)
	if err == nil && !head.OK && zip != "" && len(head.Errors) > 0 && head.Errors[0].Code == "assets" {
		// A file can disappear or become unreadable between resolve and load.
		return v.loadFile(load, path, "")
	}
	return head, err
}

func (v *Viewd) loop() {
	defer close(v.done)
	defer func() {
		if v.cmd != nil {
			_ = v.stdin.Close()
			_ = v.cmd.Wait()
		}
	}()
	var nextID uint64 = 1 << 32
	for {
		v.mu.Lock()
		for !v.closed && v.load == nil && v.frame == nil && v.scan == nil {
			v.cond.Wait()
		}
		if v.closed {
			v.mu.Unlock()
			return
		}
		load, frame, seq, scan := v.load, v.frame, v.frameSeq, v.scan
		v.scan = nil
		if scan != nil {
			if load == nil {
				load = &scan.load
			} else {
				v.scan = scan
				scan = nil
			}
		}
		if load != nil {
			v.load = nil
			frame = nil
		} else {
			v.frame = nil
		}
		v.mu.Unlock()

		nextID++
		var token uint64
		if load != nil {
			token = load.Token
		} else if frame.Source != nil {
			token = frame.Source.Token
		}
		// 只对断开的管道重连一次。启动失败和场景校验失败都直接交还请求。
		var err error
		for attempt := 0; attempt < 2; attempt++ {
			if v.cmd == nil {
				if err = v.start(); err != nil {
					break
				}
			}
			err = v.exchange(load, scan, frame, seq, nextID)
			if err == nil || v.ctx.Err() != nil {
				break
			}
			_ = v.cmd.Process.Kill()
			_ = v.cmd.Wait()
			v.mu.Lock()
			v.cmd, v.resident = nil, 0
			v.mu.Unlock()
		}
		if err != nil && v.ctx.Err() == nil && v.OnFailure != nil {
			v.OnFailure(token, err)
		}
	}
}

func (v *Viewd) exchange(load *LoadRequest, scan *scanReq, frame *FrameRequest, seq, id uint64) error {
	if load != nil {
		h, err := v.loadScene(load)
		if err != nil {
			return err
		}
		if h.OK {
			v.resident = load.Token
		}
		if scan != nil {
			if h.OK {
				h, _, err = v.roundtrip(map[string]any{"op": "scan", "id": load.Token, "step": scan.step})
				if err != nil {
					return err
				}
			}
			if v.OnScan != nil {
				v.OnScan(ScanResult{Rev: load.Token, OK: h.OK, Errors: h.Errors, IDs: h.IDs, Samples: h.Samples, Ms: h.Ms})
			}
		} else if v.OnLoad != nil {
			v.OnLoad(LoadResult{targetInfo: h.targetInfo, SceneID: h.SceneID, SceneCamera: h.SceneCamera, Token: load.Token, OK: h.OK, Errors: h.Errors, Warnings: h.Warnings, Deps: h.Deps, Root: h.Root, Duration: h.Duration, Ms: h.Ms, Adapter: h.Adapter, Layers: h.Layers})
		}
		return nil
	}

	// 崩溃重启或较新的候选校验失败时，恢复 UI 正在看的版本。不能重读
	// 作者文件，它可能已经被下一次保存替换，或只写了一半。
	if src := frame.Source; src != nil && v.resident != src.Token {
		h, err := v.loadScene(src)
		if err != nil {
			return err
		}
		if !h.OK {
			if v.OnFrame != nil {
				v.OnFrame(FrameResult{Key: frame.Key, Seq: seq, Rev: src.Token, Errors: h.Errors})
			}
			return nil
		}
		v.resident = src.Token
	}
	req := map[string]any{"op": "frame", "id": id, "tick": frame.Tick, "width": frame.W, "height": frame.H}
	if frame.Cam != nil {
		req["camera"] = frame.Cam
	}
	t0 := time.Now()
	h, body, err := v.roundtrip(req)
	if err != nil {
		return err
	}
	if !h.OK && h.Rev == 0 {
		h.Rev = v.resident
	}
	res := FrameResult{Key: frame.Key, Seq: seq, Rev: h.Rev, OK: h.OK, Errors: h.Errors, Tick: h.Tick, Disp: h.Displays, SceneCam: h.SceneCamera, Cam: h.Camera, Parts: h.Particles, Ms: h.Ms, RoundMs: float64(time.Since(t0).Microseconds()) / 1000}
	if h.OK && len(body) == h.Width*h.Height*4 {
		res.Img = &image.RGBA{Pix: body, Stride: h.Width * 4, Rect: image.Rect(0, 0, h.Width, h.Height)}
	} else if h.OK {
		res.OK = false
		res.Errors = []Issue{{Code: "bad_frame", Message: "帧数据长度不符"}}
	}
	if v.OnFrame != nil {
		v.OnFrame(res)
	}
	return nil
}
