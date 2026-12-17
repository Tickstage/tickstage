package main

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func stageWrite(t *testing.T, file, content string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(file), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(file, []byte(content), 0644); err != nil {
		t.Fatal(err)
	}
}

func stageFixture(t *testing.T, root, manifest string) string {
	t.Helper()
	return stageProjectFixture(t, root, map[string]string{"tickstage.project.json": manifest})
}

func stageProjectFixture(t *testing.T, root string, files map[string]string) string {
	t.Helper()
	outputs := make(map[string]string)
	for name, content := range files {
		outputs[name] = sha([]byte(content))
	}
	meta := jsonText(map[string]any{"entry": "src/main.ts", "inputs": map[string]string{}, "outputs": outputs})
	id := sha([]byte(meta))
	dir := filepath.Join(root, "out/revisions", id)
	stageWrite(t, filepath.Join(dir, "revision.json"), meta)
	for name, content := range files {
		stageWrite(t, filepath.Join(dir, "project", name), content)
	}
	if err := os.MkdirAll(filepath.Join(dir, "support"), 0755); err != nil {
		t.Fatal(err)
	}
	return id
}

func TestStagePathsAndLaunch(t *testing.T) {
	root, _ := filepath.EvalSymlinks(t.TempDir())
	id := stageFixture(t, root, "{}")
	latest := filepath.Join(root, "out/revisions/latest")
	entry := filepath.Join(root, "src/main.ts")
	stageWrite(t, entry, "throw Error()")
	stageWrite(t, filepath.Join(root, "package.json"), "{}")
	stageWrite(t, latest, id+"\n")
	dir := filepath.Join(filepath.Dir(latest), id)
	for path, pin := range map[string]string{
		root: "", latest: "", entry: "", filepath.Join(root, "src/helper.mts"): "",
		filepath.Join(root, "kit/index.ts"): "", dir: id, filepath.Join(dir, "project"): id,
		filepath.Join(dir, "project/tickstage.project.json"): id,
	} {
		if got, rev := stageLocation(path); got != root || rev != pin {
			t.Fatalf("route %s -> %s %s", path, got, rev)
		}
		if _, err := detectDoc(path); err == nil {
			t.Fatal("Stage opened as legacy document", path)
		}
	}
	if got, err := stageLatest(root); err != nil || got != id {
		t.Fatal(got, err)
	}
	stageWrite(t, latest, "../../outside")
	if _, err := stageLatest(root); err == nil {
		t.Fatal("unsafe pointer accepted")
	}
	if err := os.Remove(latest); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(entry, latest); err != nil {
		t.Fatal(err)
	}
	if _, err := stageLatest(root); err == nil {
		t.Fatal("symlink accepted")
	}
	_, o, err := parseLaunch([]string{root, "--model", "dial", "--clip", "turn", "--revision", id, "--tick", "4.5"})
	if err != nil || o.Subject != (stageSubject{"model", "dial", "turn"}) || o.Tick != 4.5 || o.Revision != id {
		t.Fatal(o, err)
	}
	for _, args := range [][]string{{root, "--fx", "x", "--model", "dial"}, {root, "--fx", "x", "--clip", "turn"}} {
		if _, _, err := parseLaunch(args); err == nil {
			t.Fatal(args)
		}
	}
}

func TestStageBridgeRejectsScriptsAndDirtyTrees(t *testing.T) {
	engine, _ := filepath.Abs("../..")
	env := &Env{Root: engine, Node: "node"}
	root, _ := filepath.EvalSymlinks(t.TempDir())
	id := stageFixture(t, root, `{"format":"tickstage.project","version":1,"fx":{"evil":{"kind":"script","script":"src/main.ts"}}}`)
	marker := filepath.Join(root, "ran")
	stageWrite(t, filepath.Join(root, "src/main.ts"), "import {writeFileSync} from 'node:fs'; writeFileSync("+jsonText(marker)+",'ran')")
	check := func(want string) {
		t.Helper()
		d := prepareStage(context.Background(), env, root, id, t.TempDir(), stageSubject{}, nil)
		if !strings.Contains(d.Error, want) || fileExists(marker) {
			t.Fatalf("want %s, got %+v", want, d)
		}
	}
	check("脚本")
	dir := filepath.Join(root, "out/revisions", id)
	file := filepath.Join(dir, "project/tickstage.project.json")
	stageWrite(t, file, "{}")
	check("快照文件不匹配")
	if err := os.Remove(file); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(root, "src/main.ts"), file); err != nil {
		t.Fatal(err)
	}
	check("regular file")
	stageWrite(t, filepath.Join(dir, "revision.json"), "{}")
	check("清单已被修改")
}

func TestStagePreservesEditorOnLoadError(t *testing.T) {
	h := newHarness(t)
	a := h.a
	if err := a.Open(h.lotus()); err != nil {
		t.Fatal(err)
	}
	h.pump(h.settled, "编辑器首帧")
	a.SetEdit("/seed", float64(177), "seed")
	h.pump(h.settled, "保留修改")
	a.Select("d:lotus.stone0")
	a.SetTick(14)
	a.OrbitBy(8, 9)
	base, cam, doc := a.base, a.orbit, a.doc
	root := t.TempDir()
	id := stageFixture(t, root, "{}")
	stageWrite(t, filepath.Join(root, "out/revisions/latest"), id)
	if err := a.Open(root); err != nil {
		t.Fatal(err)
	}
	h.pump(func() bool { return a.stage != nil && strings.Contains(a.stage.problem, "只接受纯数据") }, "拒绝错误版本")
	h.click("返回")
	if a.stage != nil || a.doc != doc || a.base != base || len(a.edits) != 1 || a.sel != "d:lotus.stone0" || a.orbit != cam || a.tick != 14 {
		t.Fatal("编辑器状态被更改")
	}
}

func TestStageModelRefreshAndCompare(t *testing.T) {
	h := newHarness(t)
	root := t.TempDir()
	model, err := os.ReadFile(filepath.Join(h.root, "examples/models/prism_ward.bbmodel"))
	if err != nil {
		t.Fatal(err)
	}
	version := func(name string) string {
		return stageProjectFixture(t, root, map[string]string{
			"tickstage.project.json": jsonText(map[string]any{
				"format": "tickstage.project", "version": 1, "title": name,
				"models": map[string]any{"ward": map[string]string{"bbmodel": "ward.bbmodel"}},
			}),
			"ward.bbmodel": string(model),
		})
	}
	first, second := version("first"), version("second")
	latest := filepath.Join(root, "out/revisions/latest")
	publish := func(id string) {
		if err := writeAtomic(latest, []byte(id)); err != nil {
			t.Fatal(err)
		}
	}
	publish(first)
	subject := stageSubject{"model", "ward", "deploy"}
	if err := h.a.OpenWith(root, OpenOpts{Subject: subject}); err != nil {
		t.Fatal(err)
	}
	s := h.a.stage
	h.pump(func() bool { return s.current != nil || s.problem != "" }, "首版模型")
	if s.problem != "" {
		t.Fatal(s.problem)
	}
	old := s.current
	old.OrbitBy(12, 5)
	old.SetTick(8.5)
	old.Select("l:ward")
	publish(stageFixture(t, root, "{}"))
	h.pump(func() bool { return s.problem != "" }, "坏版本保留原画面")
	if s.current != old || !old.hasFrame || old.closed {
		t.Fatal("failed load replaced the last good frame")
	}
	publish(second)
	h.pump(func() bool { return s.current.id == second }, "新模型首帧")
	p := s.current
	if p.data.Subject != subject || p.sel != "l:ward" || p.tick != 8.5 || p.orbit != old.orbit || !p.camTouched || s.previous != old {
		t.Fatal("lost model, animation, selection, time or camera")
	}
	h.click("对比上一版")
	p.OrbitBy(17, 8)
	p.SetTick(13)
	h.pump(func() bool {
		return p.frame.Key == p.reqKey && old.frame.Key == old.reqKey &&
			p.frame.Tick == 13 && old.frame.Tick == 13 && old.frame.Cam == p.frame.Cam &&
			old.frame.Img.Bounds() == p.frame.Img.Bounds()
	}, "同刻同相机同画幅")
	broken := filepath.Join(root, "out/revisions", first, "project/ward.bbmodel")
	stageWrite(t, broken, "{}")
	s.previous.release()
	s.compare, s.previous = false, nil
	s.load(first, subject, true)
	h.pump(func() bool { return s.problem != "" && s.pending == nil }, "上一版损坏")
	stageWrite(t, broken, string(model))
	h.click("重试")
	h.pump(func() bool { return s.compare && s.previous != nil }, "恢复上一版对照")
	if s.previous.id != first || s.current != p || s.problem != "" {
		t.Fatal("retry must retain the current pane and reload the failed reference")
	}
	h.click("返回")
	if !old.closed || !p.closed || fileExists(old.dir) || fileExists(p.dir) || fileExists(h.a.env.Config) {
		t.Fatal("preview left scratch files or changed user settings")
	}
}

func TestStageReferenceUsesActiveDirectorShot(t *testing.T) {
	// accepted=0 keeps this unit test from spawning a rendering process.
	active := &stagePane{App: &App{hasFrame: true}, data: stageData{Shot: "new/portrait.json"}}
	old := newCombatPreview("unused", combatSrc{}, "old/portrait.json", t.TempDir())
	ref := &stagePane{App: &App{}, director: old, data: stageData{Replay: "old/replay.json", Shot: old.shot}}
	s := &stageSession{current: active, previous: ref, compare: true}
	s.syncReference()
	defer ref.director.cancel()
	if old.ctx.Err() == nil || ref.director.shot != active.data.Shot || ref.director.src.Replay != ref.data.Replay {
		t.Fatal("expected the old replay with the new camera")
	}
}

func TestStageHistoryExcludesFailedAndUnpublishedRuns(t *testing.T) {
	s := &stageSession{current: &stagePane{id: "C"}, runs: []stageRun{
		{Revision: "C", OK: true, Activated: true},
		{Revision: "B", Activated: true},
		{Revision: "A", OK: true},
		{Revision: "C", OK: true, Activated: true},
		{Revision: "old", OK: true, Activated: true},
	}}
	if got := s.predecessor(); got != "old" {
		t.Fatal(got)
	}
}
