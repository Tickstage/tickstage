package main

import (
	"context"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
)

// Env：仓库位置、外部工具、缓存目录与用户设置（最近项目、受信脚本目录）。
type Env struct {
	visuals       localVisuals
	stopResources context.CancelFunc
	Root          string
	Node          string
	ViewdBin      string
	Cache         string
	Config        string

	mu       sync.Mutex
	Settings Settings
}

type RecentItem struct {
	Path  string `json:"path"`
	Title string `json:"title"`
	Kind  string `json:"kind"`
}

type Settings struct {
	Recent       []RecentItem `json:"recent"`
	TrustedRoots []string     `json:"trustedRoots"`
}

func findRoot() string {
	if r := os.Getenv("TICKSTAGE_ROOT"); r != "" {
		return r
	}
	exe, _ := os.Executable()
	for _, start := range []string{filepath.Dir(exe), mustWd()} {
		d := start
		for i := 0; i < 8; i++ {
			if fileExists(filepath.Join(d, "crates/cli/Cargo.toml")) && fileExists(filepath.Join(d, "tickstage")) {
				return d
			}
			nd := filepath.Dir(d)
			if nd == d {
				break
			}
			d = nd
		}
	}
	return mustWd()
}

func mustWd() string {
	d, _ := os.Getwd()
	return d
}

func fileExists(p string) bool {
	_, err := os.Stat(p)
	return err == nil
}

func NewEnv() (*Env, error) {
	root := findRoot()
	node := os.Getenv("TICKSTAGE_NODE")
	if node == "" {
		if p, err := exec.LookPath("node"); err == nil {
			node = p
		} else {
			node = "node"
		}
	}
	bin := os.Getenv("TICKSTAGE_VIEWD")
	if bin == "" {
		target := os.Getenv("CARGO_TARGET_DIR")
		if target == "" {
			target = filepath.Join(root, "target")
		}
		bin = filepath.Join(target, "release/tickstage-viewd")
	}
	cache, err := os.MkdirTemp("", "tickstage-desktop-")
	if err != nil {
		return nil, err
	}
	cfgDir := os.Getenv("TICKSTAGE_CONFIG_DIR")
	if cfgDir == "" {
		base, _ := os.UserConfigDir()
		cfgDir = filepath.Join(base, "tickstage-desktop")
	}
	e := &Env{Root: root, Node: node, ViewdBin: bin, Cache: cache, Config: filepath.Join(cfgDir, "settings.json")}
	ctx, cancel := context.WithCancel(context.Background())
	e.stopResources = cancel
	e.visuals.run = func(args ...string) resourceReply { return resourceCommand(ctx, root, args...) }
	if b, err := os.ReadFile(e.Config); err == nil {
		_ = json.Unmarshal(b, &e.Settings)
	}
	return e, nil
}

func (e *Env) save() {
	b, _ := json.MarshalIndent(e.Settings, "", "  ")
	_ = os.MkdirAll(filepath.Dir(e.Config), 0o755)
	_ = writeAtomic(e.Config, b)
}

func (e *Env) Trusted(path string) bool {
	if e.Root != "" && strings.HasPrefix(path, e.Root+string(filepath.Separator)) {
		return true
	}
	e.mu.Lock()
	defer e.mu.Unlock()
	for _, r := range e.Settings.TrustedRoots {
		if path == r || strings.HasPrefix(path, r+string(filepath.Separator)) {
			return true
		}
	}
	return false
}

func (e *Env) Trust(dir string) {
	e.mu.Lock()
	e.Settings.TrustedRoots = append(e.Settings.TrustedRoots, dir)
	e.mu.Unlock()
	e.save()
}

func (e *Env) AddRecent(it RecentItem) {
	e.mu.Lock()
	out := []RecentItem{it}
	for _, r := range e.Settings.Recent {
		if r.Path != it.Path {
			out = append(out, r)
		}
	}
	if len(out) > 12 {
		out = out[:12]
	}
	e.Settings.Recent = out
	e.mu.Unlock()
	e.save()
}

func (e *Env) Cleanup() {
	if e.stopResources != nil {
		e.stopResources()
	}
	_ = os.RemoveAll(e.Cache)
}
