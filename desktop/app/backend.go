package main

// 外部后端（打包器 studio-fx、导演 studio-director）的发现：环境变量 → 仓库内约定的构建目录 → PATH。
// 找不到时返回可直接执行的构建命令，界面原样显示。

import (
	"os"
	"os/exec"
	"path/filepath"
)

type Backend struct {
	Name  string
	Path  string
	Hint  string // 找不到时的具体提示
	Found bool
}

func (e *Env) findBackend(name, envVar string, rel []string, build string) Backend {
	b := Backend{Name: name}
	cands := []string{}
	if v := os.Getenv(envVar); v != "" {
		cands = append(cands, v)
	}
	if e.Root != "" {
		for _, r := range rel {
			cands = append(cands, filepath.Join(e.Root, r))
		}
	}
	for _, c := range cands {
		if st, err := os.Stat(c); err == nil && !st.IsDir() {
			b.Path, b.Found = c, true
			return b
		}
	}
	if p, err := exec.LookPath(name); err == nil {
		b.Path, b.Found = p, true
		return b
	}
	b.Hint = "未找到 " + name + "：设置环境变量 " + envVar + " 指向可执行文件，或在仓库根目录运行 " + build
	return b
}

func (e *Env) StudioFx() Backend {
	return e.findBackend("studio-fx", "STUDIO_FX_BIN", []string{
		"delivery/packer/target/release/studio-fx", "target/release/studio-fx",
	}, "cargo build --release --offline --manifest-path delivery/packer/Cargo.toml")
}

func (e *Env) Director() Backend {
	return e.findBackend("studio-director", "STUDIO_DIRECTOR_BIN", []string{
		"combat/director/target/release/studio-director", "target/release/studio-director",
	}, "cargo build --release --offline --manifest-path combat/director/Cargo.toml")
}
