package main

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"time"
)

var stageID = regexp.MustCompile("^[a-f0-9]{64}$")

// Route the workspace, latest, and paths inside frozen projects before the
// legacy editor can mistake a generated JSON file for an editable scene.
func stageLocation(path string) (root, pin string) {
	abs, err := filepath.Abs(path)
	if err != nil {
		return
	}
	// Check lexical ancestry too, so a damaged snapshot containing a symlink
	// cannot route through the legacy script loader.
	if r, id := stageOwner(abs); r != "" {
		if real, err := filepath.EvalSymlinks(r); err == nil {
			r = real
		}
		return r, id
	}
	if real, err := filepath.EvalSymlinks(abs); err == nil && real != abs {
		return stageOwner(real)
	}
	return "", ""
}

func stageWorkspace(dir string) bool {
	return fileExists(filepath.Join(dir, "out/revisions")) ||
		fileExists(filepath.Join(dir, "kit/index.ts")) && fileExists(filepath.Join(dir, "package.json"))
}

func stageOwner(abs string) (root, pin string) {
	ext := strings.ToLower(filepath.Ext(abs))
	for d := abs; d != filepath.Dir(d); d = filepath.Dir(d) {
		if filepath.Base(d) == "revisions" && filepath.Base(filepath.Dir(d)) == "out" {
			r := filepath.Dir(filepath.Dir(d))
			sub, _ := filepath.Rel(d, abs)
			id, _, _ := strings.Cut(sub, string(filepath.Separator))
			if stageID.MatchString(id) {
				return r, id
			}
			// This includes latest and unfinished .make-* directories.
			return r, ""
		}
		if (ext == ".ts" || ext == ".mts") && (filepath.Base(d) == "src" || filepath.Base(d) == "kit") && stageWorkspace(filepath.Dir(d)) {
			return filepath.Dir(d), ""
		}
	}
	if stageWorkspace(abs) {
		return abs, ""
	}
	return "", ""
}

func stageLatest(root string) (string, error) {
	dir := filepath.Join(root, "out/revisions")
	for _, d := range []string{filepath.Dir(dir), dir} {
		if st, err := os.Lstat(d); err != nil || !st.IsDir() {
			return "", fmt.Errorf("找不到版本目录，请先运行 ./stage make")
		}
	}
	file := filepath.Join(dir, "latest")
	st, err := os.Lstat(file)
	if err != nil || !st.Mode().IsRegular() || st.Size() > 128 {
		return "", fmt.Errorf("缺少有效的 latest，请先运行 ./stage make")
	}
	b, err := os.ReadFile(file)
	id := strings.TrimSpace(string(b))
	if err != nil || !stageID.MatchString(id) {
		return "", fmt.Errorf("latest 版本号无效")
	}
	return id, nil
}

type stageRun struct {
	Name          string
	At            time.Time
	Revision      string
	OK, Activated bool
	Message, Code string
	Preview       struct{ Encounter string }
}

// Run reports are diagnostic evidence only. An unactivated candidate is never
// a predecessor, including when failed make left a complete revision directory.
func stageRuns(root string, cache map[string]stageRun) []stageRun {
	dir := filepath.Join(root, "out/runs")
	if real, err := filepath.EvalSymlinks(dir); err != nil || real != dir {
		return nil
	}
	entries, _ := os.ReadDir(dir)
	var runs []stageRun
	for _, entry := range entries {
		if !entry.IsDir() || !strings.HasPrefix(entry.Name(), "run-") {
			continue
		}
		file := filepath.Join(dir, entry.Name(), "result.json")
		st, err := os.Lstat(file)
		if err != nil || !st.Mode().IsRegular() || st.Size() > 16<<20 {
			continue
		}
		r := cache[entry.Name()]
		if r.At != st.ModTime() {
			b, err := os.ReadFile(file)
			r = stageRun{Name: entry.Name(), At: st.ModTime()}
			if err != nil || json.Unmarshal(b, &r) != nil || !stageID.MatchString(r.Revision) {
				continue
			}
			r.Name, r.At = entry.Name(), st.ModTime()
			cache[r.Name] = r
		}
		runs = append(runs, r)
	}
	slices.SortFunc(runs, func(a, b stageRun) int { return b.At.Compare(a.At) })
	return runs
}

func (s *stageSession) observe(ctx context.Context) {
	cache := map[string]stageRun{}
	ticker := time.NewTicker(500 * time.Millisecond)
	defer ticker.Stop()
	var signature string
	var previousPointer time.Time
	for {
		id, err := stageLatest(s.root)
		runs := stageRuns(s.root, cache)
		var stamp time.Time
		if st, e := os.Lstat(filepath.Join(s.root, "out/revisions/latest")); e == nil {
			stamp = st.ModTime()
		}
		republished := stamp != previousPointer
		previousPointer = stamp
		sig := fmt.Sprint(id, err, len(runs), stamp)
		if len(runs) > 0 {
			sig += fmt.Sprint(runs[0])
		}
		if sig != signature {
			signature = sig
			s.host.post(func() {
				if s.host.stage != s {
					return
				}
				s.runs = runs
				changed := s.latest != id || republished && s.pending == nil && (s.current == nil || s.current.id != id || s.problem != "")
				s.latest = id
				if s.pin == "" && err != nil {
					s.abort()
					s.problem = err.Error()
				} else if !s.started || s.pin == "" && changed {
					s.started = true
					s.load(s.selectedID(), s.want, false)
				}
			})
		}
		select {
		case <-ticker.C:
		case <-ctx.Done():
			return
		}
	}
}

type stageSubject struct {
	Kind string `json:"kind"`
	ID   string `json:"id"`
	Take string `json:"take,omitempty"`
}

func (s stageSubject) label() string {
	title := map[string]string{"model": "模型", "fx": "特效", "encounter": "遭遇"}[s.Kind] + " · " + s.ID
	if s.Take != "" {
		title += " / " + s.Take
	}
	return title
}

type stageData struct {
	Title, Error, Note                     string
	Subject                                stageSubject
	List                                   []stageSubject
	Outputs                                map[string]string
	Scene                                  json.RawMessage
	Sample, Duration                       float64
	Replay, Stage, Visuals, Shot, Evidence string
	Seed                                   int64
}

func prepareStage(ctx context.Context, e *Env, root, id, scratch string, want stageSubject, evidence map[string]string) (data stageData) {
	cmd := exec.CommandContext(ctx, e.Node, filepath.Join(e.Root, "desktop/stage.ts"), root, id, scratch, jsonText(want), jsonText(evidence))
	cmd.Dir = e.Root
	cmd.Env = append(os.Environ(), "NODE_OPTIONS=", "NODE_PATH=", "NODE_COMPILE_CACHE=", "STUDIO_ROOT="+e.Root)
	cmd.WaitDelay = time.Second
	var stderr directorLog
	cmd.Stderr = &stderr
	b, err := cmd.Output()
	if err != nil {
		data.Error = fmt.Sprintf("版本读取失败 · %v %s", err, clip(stderr.String(), 200))
	} else if err = json.Unmarshal(b, &data); err != nil {
		data.Error = "版本读取失败 · " + err.Error()
	}
	return
}
