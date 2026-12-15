package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"
)

// 直接从仓库里的配方构建。每个测试可独立改写自己的场景。
func buildLotus(t *testing.T, root string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "lotus.json")
	node := "node"
	if bin := os.Getenv("TICKSTAGE_NODE"); bin != "" {
		node = bin
	}
	cmd := exec.Command(node, "sdk/src/cli.ts", "build", "astral-lotus", "--out", path)
	cmd.Dir = root
	if output, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("构建星莲测试场景失败: %v\n%s", err, output)
	}
	return path
}
