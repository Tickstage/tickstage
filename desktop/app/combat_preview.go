package main

// 一个回放、绑定、舞台和镜头共用一个导演进程。只有 loop 读写管道，
// UI 收到回执才发下一次请求，因此最多一帧在途，不积压播放或拖动历史。

import (
	"context"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"image"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"
)

const (
	combatWidth    = 960
	combatHeight   = 540
	previewIdle    = 10 * time.Second
	previewTimeout = 15 * time.Second
	directorExit   = 500 * time.Millisecond
)

type combatRequest struct {
	tick  int
	seek  uint64
	reuse *image.RGBA
}

type combatResult struct {
	combatRequest
	img    *image.RGBA
	err    error
	ms     float64
	legacy bool
}

type combatPreview struct {
	ctx              context.Context
	cancel           context.CancelFunc
	request          chan combatRequest
	bin, shot, cache string
	src              combatSrc

	// 以下两个字段仅由 loop 访问。
	pipe    *directorPipe
	oldShot string
}

func newCombatPreview(bin string, src combatSrc, shot, cache string) *combatPreview {
	ctx, cancel := context.WithCancel(context.Background())
	return &combatPreview{ctx: ctx, cancel: cancel, request: make(chan combatRequest, 1),
		bin: bin, src: src, shot: shot, cache: cache}
}

func (p *combatPreview) args(mode, shot string) []string {
	return []string{mode, "--replay", p.src.Replay, "--visuals", p.src.Visuals, "--stage", p.src.Stage, "--shot", shot}
}

// 不让长时间运行的子进程把诊断累计在内存里。只在 Wait 后读取。
type directorLog struct{ strings.Builder }

func (l *directorLog) Write(b []byte) (int, error) {
	if n := 4096 - l.Len(); n > 0 {
		l.Builder.Write(b[:min(n, len(b))])
	}
	return len(b), nil
}

type directorPipe struct {
	cmd  *exec.Cmd
	in   io.WriteCloser
	out  io.ReadCloser
	log  directorLog
	done chan struct{}
}

func (p *combatPreview) start() (*directorPipe, error) {
	d := &directorPipe{cmd: exec.CommandContext(p.ctx, p.bin, p.args("preview", p.shot)...), done: make(chan struct{})}
	d.cmd.Stderr = &d.log
	// stdout 由调用方持有，Wait 可以立即回收崩溃的子进程，不会提前关闭仍有缓冲数据的读端。
	out, writer, err := os.Pipe()
	if err != nil {
		return nil, err
	}
	defer writer.Close()
	d.out, d.cmd.Stdout = out, writer
	d.cmd.WaitDelay = directorExit
	d.cmd.Cancel = func() error {
		// 即使外部包装程序还持有写端，也立即解除读取阻塞。
		_ = out.Close()
		return d.cmd.Process.Kill()
	}
	if d.in, err = d.cmd.StdinPipe(); err != nil {
		out.Close()
		return nil, err
	}
	if err = d.cmd.Start(); err != nil {
		out.Close()
		return nil, err
	}
	go func() {
		_ = d.cmd.Wait()
		close(d.done)
	}()
	return d, nil
}

func (d *directorPipe) stop() {
	if d == nil {
		return
	}
	d.in.Close() // 正常情况让导演从 EOF 退出
	d.out.Close()
	select {
	case <-d.done:
	case <-time.After(directorExit):
		_ = d.cmd.Process.Kill()
		<-d.done
	}
}

var errNoPreview = errors.New("导演不支持 preview")

// TSP1 与 studio-director preview 一致。固定尺寸，校验回显后才接收像素，
// 短读、超时和错帧均丢弃整条管道，不能在半帧处继续读。
func (d *directorPipe) frame(req combatRequest, first bool) (*image.RGBA, error) {
	tick := req.tick
	if tick < 0 || uint64(tick) > 1<<32-1 {
		return nil, fmt.Errorf("preview tick 越界：%d", tick)
	}
	timer := time.AfterFunc(previewTimeout, func() { _ = d.cmd.Cancel() })
	defer timer.Stop()
	var header [4]byte
	if first {
		if _, err := io.ReadFull(d.out, header[:]); err != nil {
			if err == io.EOF {
				return nil, errNoPreview
			}
			return nil, err
		}
		if string(header[:]) != "TSP1" {
			return nil, fmt.Errorf("preview 协议版本无效")
		}
	}
	binary.LittleEndian.PutUint32(header[:], uint32(tick))
	if _, err := d.in.Write(header[:]); err != nil {
		return nil, err
	}
	if _, err := io.ReadFull(d.out, header[:]); err != nil {
		return nil, err
	}
	if int(binary.LittleEndian.Uint32(header[:])) != tick {
		return nil, fmt.Errorf("preview 回传 tick 不匹配")
	}
	img := req.reuse
	if img == nil {
		img = image.NewRGBA(image.Rect(0, 0, combatWidth, combatHeight))
	}
	if _, err := io.ReadFull(d.out, img.Pix); err != nil {
		return nil, err
	}
	return img, nil
}

func (p *combatPreview) render(req combatRequest) (*image.RGBA, error) {
	if p.oldShot != "" {
		return p.still(p.oldShot, req.tick)
	}
	if p.pipe != nil {
		img, err := p.pipe.frame(req, false)
		if err == nil {
			return img, nil
		}
		// 已经出过图的会话断开时，重连一次。新会话失败则报错，避免反复拉起。
		p.pipe.stop()
		p.pipe = nil
		if p.ctx.Err() != nil {
			return nil, p.ctx.Err()
		}
	}
	d, err := p.start()
	if err != nil {
		return nil, err
	}
	img, err := d.frame(req, true)
	if err == nil {
		p.pipe = d
		return img, nil
	}
	d.stop()
	if p.ctx.Err() != nil {
		return nil, p.ctx.Err()
	}
	if errors.Is(err, errNoPreview) {
		p.oldShot, err = previewShot(p.cache, p.shot)
		if err != nil {
			return nil, err
		}
		return p.still(p.oldShot, req.tick)
	}
	if msg := strings.TrimSpace(d.log.String()); msg != "" {
		return nil, fmt.Errorf("%w：%s", err, clip(msg, 300))
	}
	return nil, err
}

func (p *combatPreview) loop(idle time.Duration, deliver func(combatResult)) {
	defer func() {
		p.pipe.stop()
		if p.oldShot != "" {
			_ = os.Remove(p.oldShot)
		}
	}()
	var expires <-chan time.Time
	for {
		select {
		case <-p.ctx.Done():
			return
		case <-expires:
			p.pipe.stop()
			p.pipe, expires = nil, nil
		case req := <-p.request:
			start := time.Now()
			img, err := p.render(req)
			if p.ctx.Err() != nil {
				return
			}
			if p.pipe != nil {
				expires = time.After(idle)
			}
			deliver(combatResult{combatRequest: req, img: img, err: err, legacy: p.oldShot != "",
				ms: float64(time.Since(start).Microseconds()) / 1000})
		}
	}
}

// 仅旧版导演需要临时镜头和 PNG。每个会话有独立文件，切回同名镜头也不会互相覆盖。
func (p *combatPreview) still(shot string, tick int) (*image.RGBA, error) {
	out := shot + ".png"
	defer os.Remove(out)
	ctx, cancel := context.WithTimeout(p.ctx, previewTimeout)
	defer cancel()
	args := append(p.args("still", shot), "--tick", fmt.Sprint(tick), "--out", out)
	cmd := exec.CommandContext(ctx, p.bin, args...)
	cmd.WaitDelay = directorExit
	var log directorLog
	cmd.Stderr = &log
	if err := cmd.Run(); err != nil {
		return nil, fmt.Errorf("still：%w %s", err, clip(log.String(), 300))
	}
	return readPNG(out)
}

func previewShot(cache, path string) (string, error) {
	b, err := os.ReadFile(path)
	if err != nil {
		return "", err
	}
	var m map[string]any
	if err := json.Unmarshal(b, &m); err != nil || m == nil {
		return "", fmt.Errorf("镜头 %s 无效", filepath.Base(path))
	}
	o, _ := m["output"].(map[string]any)
	if o == nil {
		o = map[string]any{}
	}
	o["width"], o["height"] = combatWidth, combatHeight
	m["output"] = o
	f, err := os.CreateTemp(cache, "shot-preview-*.json")
	if err != nil {
		return "", err
	}
	err = json.NewEncoder(f).Encode(m)
	if closeErr := f.Close(); err == nil {
		err = closeErr
	}
	if err != nil {
		_ = os.Remove(f.Name())
		return "", err
	}
	return f.Name(), nil
}
