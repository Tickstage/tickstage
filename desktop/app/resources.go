package main

// The only network-capable calls in the desktop client are made from the
// two window-only confirmation buttons below. Viewd only gets resolve().
import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sync"
	"time"

	"github.com/egoist/mygo/ui"
)

type resourceReply struct {
	OK             bool
	Code, State    string
	VisualReady    bool
	RemainingBytes *int64
	Metadata       struct {
		Client struct {
			Size int64
			SHA1 string
		}
	}
	Bindings struct{ AssetsZip string }
}

// Keep private bindings out of App state, recent projects, LoadRequest, argv
// and QA logs. Rehash only on change, not while scrubbing or editing a value.
type localVisuals struct {
	run        func(...string) resourceReply
	mu         sync.Mutex
	zip        string
	files      map[string]fileSig
	retryAfter time.Time
}

func resourceCommand(ctx context.Context, root string, args ...string) resourceReply {
	ctx, cancel := context.WithTimeout(ctx, 3*time.Minute)
	defer cancel()
	// Isolate imports from the opened directory, user site and PYTHONPATH.
	const script = "import os,sys;sys.path.insert(0,os.getcwd());from local.resources.__main__ import main;sys.exit(main())"
	cmd := exec.CommandContext(ctx, "python3", append([]string{"-I", "-S", "-B", "-c", script}, args...)...)
	cmd.Dir = root
	out, err := cmd.Output()
	var result resourceReply
	if json.Unmarshal(out, &result) != nil || (err != nil && result.OK) {
		return resourceReply{Code: "tool"}
	}
	return result
}

func (v *localVisuals) resolve() string {
	v.mu.Lock()
	defer v.mu.Unlock()
	if v.zip != "" {
		unchanged := true
		for path, stamp := range v.files {
			if now, ok := sigOf(path); !ok || !now.MTime.Equal(stamp.MTime) || now.Size != stamp.Size {
				unchanged = false
				break
			}
		}
		if unchanged {
			return v.zip
		}
	} else if time.Now().Before(v.retryAfter) {
		return ""
	}
	return v.lookup().Bindings.AssetsZip
}

func (v *localVisuals) lookup() resourceReply {
	r := v.run("resolve")
	v.zip = ""
	v.files = nil
	v.retryAfter = time.Now().Add(time.Second)
	z := r.Bindings.AssetsZip
	r.Bindings.AssetsZip = ""
	if !r.OK || !r.VisualReady || !filepath.IsAbs(z) {
		r.VisualReady = false
		return r
	}
	active := filepath.Join(filepath.Dir(filepath.Dir(z)), "versions", "1.21.11", "active.json")
	v.files = map[string]fileSig{}
	for _, path := range []string{active, z, z + ".json.sha256"} {
		s, ok := sigOf(path)
		if !ok {
			r.VisualReady = false
			return r
		}
		v.files[path] = s
	}
	v.zip, r.Bindings.AssetsZip = z, z
	return r
}

// Only ephemeral load requests use a private directory. When assets are
// available, allocate alongside the zip in the already vetted cache. Never
// accept a destination from an opened file, a CLI flag or the QA channel.
func privateScratch(zip, work string) (string, error) {
	base, err := os.UserCacheDir()
	if zip != "" {
		base, err = filepath.Dir(zip), nil
	}
	if err != nil {
		return "", err
	}
	if zip == "" {
		if err := os.MkdirAll(base, 0700); err != nil {
			return "", err
		}
	}
	base, err = filepath.EvalSymlinks(base)
	if err != nil {
		return "", err
	}
	if work != "" {
		real, err := filepath.EvalSymlinks(work)
		if err != nil {
			return "", err
		}
		if rel, err := filepath.Rel(real, base); err == nil && (rel == "." || filepath.IsLocal(rel)) {
			return "", fmt.Errorf("缓存与作品目录重叠")
		}
	}
	return os.MkdirTemp(base, ".tickstage-view-")
}

const resourceNotice = "来源为 Mojang 官方版本清单和下载站（Java 版 1.21.11）。\n仅供本人在这台设备上离线预览。请确认你有权获取和使用这些内容，不得随作品分发。\n只保留视觉资源，不安装或启动游戏，不代签协议。"

func (a *App) resourceMenu(m *ui.Menu) {
	label := "准备游戏资源"
	if a.preparing {
		label = "正在准备游戏资源…"
	}
	if m.Item(label).Disabled(a.preparing).Chosen() {
		a.resourceInfo()
	}
}

func (a *App) resourceInfo() {
	if a.preparing || a.confirm != nil {
		return
	}
	a.resourceQuery(false)
}

func (a *App) resourceQuery(online bool) {
	cf := &Confirm{Title: "准备游戏资源", Body: "正在检查本机缓存…", WindowOnly: true}
	cancel := ConfirmButton{Label: "取消", Do: func() {}}
	cf.Buttons = []ConfirmButton{cancel}
	if online {
		cf.Body = "正在读取官方下载大小…"
	}
	a.confirm = cf
	v := &a.env.visuals
	go func() {
		var r resourceReply
		if online {
			r = v.run("plan", "--online")
		} else {
			v.mu.Lock()
			r = v.lookup()
			v.mu.Unlock()
		}
		// Never capture the bindings in UI callbacks.
		r.Bindings.AssetsZip = ""
		a.post(func() {
			if a.confirm != cf {
				return
			}
			cf.Body = resourceNotice
			switch {
			case !r.OK:
				cf.Body += "\n" + resourceFailure(r.Code)
				cf.Buttons = []ConfirmButton{cancel, {Label: "重试", Primary: true, Do: a.resourceInfo}}
			case r.VisualReady:
				cf.Body += "\n视觉资源已就绪，无需下载。"
				cf.Buttons = []ConfirmButton{{Label: "完成", Primary: true, Do: func() { a.refreshVisuals() }}}
			case !online:
				cf.Body += "\n清单最多 12 MiB，客户端文件最多 64 MiB。先联网查询大小，确认后才下载客户端文件。"
				if r.State == "damaged" {
					cf.Body += "\n本机资源损坏，当前使用基础预览。"
				}
				cf.Buttons = []ConfirmButton{cancel, {Label: "我有使用权，查询大小", Primary: true, Do: func() { a.resourceQuery(true) }}}
			case r.RemainingBytes != nil && r.Metadata.Client.Size > 0 && len(r.Metadata.Client.SHA1) == 40:
				n := *r.RemainingBytes
				size := fmt.Sprintf("%.1f MiB（%d 字节）", float64(n)/(1<<20), n)
				if n < 1<<20 {
					size = fmt.Sprintf("%d 字节", n)
				}
				cf.Body += "\n本次需要下载 " + size + "。准备期间可以继续观看。"
				cf.Buttons = []ConfirmButton{cancel, {Label: "确认下载并准备", Primary: true, Do: func() { a.downloadVisuals(r.Metadata.Client.SHA1, n) }}}
			default:
				cf.Body += "\n无法确认下载大小，请稍后重试。"
			}
		})
	}()
}

func resourceFailure(code string) string {
	switch code {
	case "tool":
		return "请安装 Python 3.10 或更高版本，再重新打开 Tickstage。"
	case "busy":
		return "另一项准备任务还在进行，请稍后重试。"
	case "authorization_required":
		return "官方来源要求授权，请通过官方渠道处理。"
	case "integrity", "archive", "changed":
		return "资源校验未通过，请重新确认后重试。"
	default:
		return "游戏资源暂未准备好，请检查网络或可用空间后重试。"
	}
}

func (a *App) downloadVisuals(hash string, bytes int64) {
	if a.preparing {
		return
	}
	a.preparing = true
	go func() {
		r := a.env.visuals.run("prepare", "--online", "--authorized", "--expect-visual", fmt.Sprintf("%s:%d", hash, bytes))
		if r.OK && r.VisualReady {
			v := &a.env.visuals
			v.mu.Lock()
			v.zip, v.retryAfter = "", time.Time{}
			v.mu.Unlock()
		}
		a.post(func() {
			a.preparing = false
			if !r.OK || !r.VisualReady {
				a.notify(resourceFailure(r.Code)+" 可从「更多」重新准备。", true)
				return
			}
			a.notify("游戏资源已就绪，可离线预览", false)
			a.refreshVisuals()
		})
	}()
}

func (a *App) refreshVisuals() {
	if a.viewer != nil {
		a.viewer.loadBundle(a.viewer.hasFrame)
	}
	if a.base != nil && hasItemTracks(a.eff) {
		a.applyLocal(nil)
	}
}

func hasItemTracks(raw []byte) bool {
	var scene struct {
		Layers []struct{ Kind string } `json:"x-layers"`
	}
	if json.Unmarshal(raw, &scene) == nil {
		for _, layer := range scene.Layers {
			if layer.Kind == "item-fx" {
				return true
			}
		}
	}
	return false
}
