package main

// 文档模型：三层状态。
//   base  —— 最近一次被渲染进程接受的磁盘快照（外部保存的结果）；
//   edits —— 用户未保存的本地修改（按 JSON Pointer，元素优先用 @id 定位）；
//   view  —— 相机、选中、播放头，属于 App，重载从不改动。
// 外部写入只替换 base；读到半写文件或校验失败时保留 base 与上一帧画面，并记录 problem。

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"time"
)

type SourceKind int

const (
	SrcScene SourceKind = iota
	SrcProject
	SrcScript
)

func (k SourceKind) String() string {
	switch k {
	case SrcProject:
		return "数据项目"
	case SrcScript:
		return "TS 脚本"
	}
	return "场景 JSON"
}

type SourceRef struct {
	Scene   string `json:"scene"`
	File    string `json:"file"`
	Pointer string `json:"pointer"`
	Via     string `json:"via"`
}

type Doc struct {
	Kind     SourceKind
	Path     string // 场景文件 / 项目目录 / 脚本文件（绝对路径）
	Title    string
	Variant  string
	Shot     string
	Variants []string
	Shots    []string
}

func (d *Doc) Dir() string {
	if d.Kind == SrcProject {
		return d.Path
	}
	return filepath.Dir(d.Path)
}

type fileSig struct {
	Size  int64
	MTime time.Time
	Hash  string
}

func sigOf(path string) (fileSig, bool) {
	st, err := os.Stat(path)
	if err != nil {
		return fileSig{}, false
	}
	return fileSig{Size: st.Size(), MTime: st.ModTime()}, true
}

func sha(b []byte) string {
	s := sha256.Sum256(b)
	return hex.EncodeToString(s[:])
}

type Snapshot struct {
	Rev      uint64
	Raw      []byte // 合成后的场景（不含本地修改）
	Root     *JNode
	Files    map[string]fileSig // 读取时各源文件的签名
	Map      []SourceRef        // 项目：合成 pointer → 源文件
	BaseDir  string             // x-layers 相对路径的解析基准
	Title    string
	Warnings []Issue
	Deps     []string
	At       time.Time
}

type Edit struct {
	Ptr   string
	Value any
	Orig  string // 修改时 base 中的原值（紧凑 JSON）
	Label string
}

type Conflict struct {
	Ptr      string
	Label    string
	Local    string
	External string
}

type Problem struct {
	File    string
	Line    int
	Col     int
	Message string
	Hint    string
	Since   time.Time
	Stage   string // read / parse / compose / validate / local
}

// ---- 读取与合成 ----

type composeOut struct {
	OK       bool        `json:"ok"`
	Title    string      `json:"title"`
	Kind     string      `json:"kind"`
	Variants []string    `json:"variants"`
	Shots    []string    `json:"shots"`
	Variant  string      `json:"variant"`
	Shot     string      `json:"shot"`
	SceneDir string      `json:"sceneDir"`
	Files    []string    `json:"files"`
	Map      []SourceRef `json:"map"`
	Scene    string      `json:"scene"`
	Errors   []struct {
		Code    string `json:"code"`
		Message string `json:"message"`
		Hint    string `json:"hint"`
		File    string `json:"file"`
		Line    int    `json:"line"`
		Column  int    `json:"column"`
	} `json:"errors"`
}

type readResult struct {
	snap    *Snapshot
	problem *Problem
	doc     Doc // 项目的变体/机位清单可能随外部修改变化
	watch   []string
}

// readSnapshot 从磁盘读取并合成一份快照（在后台 goroutine 调用，不触碰 UI 状态）。
func readSnapshot(d Doc, env *Env) readResult {
	now := time.Now()
	switch d.Kind {
	case SrcScene:
		b, err := os.ReadFile(d.Path)
		sig, _ := sigOf(d.Path)
		if err != nil {
			return readResult{problem: &Problem{File: d.Path, Message: "读取失败：" + err.Error(), Stage: "read", Since: now}, doc: d, watch: []string{d.Path}}
		}
		sig.Hash = sha(b)
		root, perr := ParseJSON(b)
		if perr != nil {
			p := &Problem{File: d.Path, Message: perr.Error(), Stage: "parse", Since: now}
			if je, ok := perr.(*JSONError); ok {
				p.Line, p.Col, p.Message = je.Line, je.Col, je.Msg
			}
			return readResult{problem: p, doc: d, watch: []string{d.Path}}
		}
		title := root.At("/meta/title").S()
		if title == "" {
			title = root.Get("id").S()
		}
		return readResult{snap: &Snapshot{Raw: b, Root: root, Files: map[string]fileSig{d.Path: sig}, BaseDir: filepath.Dir(d.Path), Title: title, At: now}, doc: d, watch: []string{d.Path}}

	case SrcProject:
		args := []string{filepath.Join(env.Root, "desktop/compose.ts"), d.Path}
		if d.Variant != "" {
			args = append(args, d.Variant)
			if d.Shot != "" {
				args = append(args, d.Shot)
			}
		}
		cmd := exec.Command(env.Node, args...)
		cmd.Dir = env.Root
		var stderr bytes.Buffer
		cmd.Stderr = &stderr
		out, err := cmd.Output()
		watch := []string{filepath.Join(d.Path, "tickstage.project.json")}
		if err != nil {
			return readResult{problem: &Problem{File: d.Path, Message: "合成失败：" + strings.TrimSpace(stderr.String()+" "+err.Error()), Stage: "compose", Since: now}, doc: d, watch: watch}
		}
		var co composeOut
		if err := json.Unmarshal(out, &co); err != nil {
			return readResult{problem: &Problem{File: d.Path, Message: "合成输出无法解析：" + err.Error(), Stage: "compose", Since: now}, doc: d, watch: watch}
		}
		if len(co.Files) > 0 {
			watch = watch[:0]
			for _, f := range co.Files {
				watch = append(watch, filepath.Join(d.Path, f))
			}
		}
		if co.Title != "" {
			d.Title = co.Title
		}
		if len(co.Variants) > 0 {
			d.Variants, d.Shots, d.Variant, d.Shot = co.Variants, co.Shots, co.Variant, co.Shot
		}
		if !co.OK {
			p := &Problem{File: d.Path, Message: "项目合成失败", Stage: "compose", Since: now}
			if len(co.Errors) > 0 {
				e := co.Errors[0]
				p.Message, p.Hint, p.Line, p.Col = e.Message, e.Hint, e.Line, e.Column
				if e.File != "" {
					p.File = filepath.Join(d.Path, e.File)
				}
				if e.Code == "script_project" {
					p.Stage = "untrusted"
				}
			}
			return readResult{problem: p, doc: d, watch: watch}
		}
		files := map[string]fileSig{}
		for _, f := range watch {
			if s, ok := sigOf(f); ok {
				files[f] = s
			}
		}
		raw := []byte(co.Scene)
		root, perr := ParseJSON(raw)
		if perr != nil {
			return readResult{problem: &Problem{File: d.Path, Message: "合成结果无法解析：" + perr.Error(), Stage: "compose", Since: now}, doc: d, watch: watch}
		}
		return readResult{snap: &Snapshot{Raw: raw, Root: root, Files: files, Map: co.Map, BaseDir: co.SceneDir, Title: co.Title, At: now}, doc: d, watch: watch}

	case SrcScript:
		watch := []string{d.Path}
		if !env.Trusted(d.Path) {
			return readResult{problem: &Problem{File: d.Path, Message: "这是 TS 脚本，未经信任不会自动运行", Hint: "确认脚本来源可信后点击「信任并构建」", Stage: "untrusted", Since: now}, doc: d, watch: watch}
		}
		sig, _ := sigOf(d.Path)
		outPath := filepath.Join(env.Cache, fmt.Sprintf("script-%d.json", now.UnixNano()))
		cmd := exec.Command(env.Node, filepath.Join(env.Root, "sdk/src/cli.ts"), "build", d.Path, "--out", outPath)
		cmd.Dir = env.Root
		var stderr bytes.Buffer
		cmd.Stderr = &stderr
		if err := cmd.Run(); err != nil {
			msg := strings.TrimSpace(stderr.String())
			if len(msg) > 600 {
				msg = msg[len(msg)-600:]
			}
			return readResult{problem: &Problem{File: d.Path, Message: "脚本构建失败：" + msg, Stage: "compose", Since: now}, doc: d, watch: watch}
		}
		b, err := os.ReadFile(outPath)
		_ = os.Remove(outPath)
		if err != nil {
			return readResult{problem: &Problem{File: d.Path, Message: err.Error(), Stage: "compose", Since: now}, doc: d, watch: watch}
		}
		root, perr := ParseJSON(b)
		if perr != nil {
			return readResult{problem: &Problem{File: d.Path, Message: perr.Error(), Stage: "compose", Since: now}, doc: d, watch: watch}
		}
		return readResult{snap: &Snapshot{Raw: b, Root: root, Files: map[string]fileSig{d.Path: sig}, BaseDir: filepath.Dir(d.Path), Title: root.At("/meta/title").S(), At: now}, doc: d, watch: watch}
	}
	return readResult{doc: d}
}

// ---- 本地修改 ----

// applyEdits 在 raw 上依次应用修改，返回新原文；找不到 pointer 的修改被跳过并返回其下标。
func applyEdits(raw []byte, edits []Edit) ([]byte, []int) {
	cur := raw
	var missing []int
	for i, e := range edits {
		root, err := ParseJSON(cur)
		if err != nil {
			return raw, nil
		}
		next, err := ReplaceAt(cur, root, e.Ptr, e.Value)
		if err != nil {
			missing = append(missing, i)
			continue
		}
		cur = next
	}
	return cur, missing
}

// resolveIndexPtr 把含 @id 的 pointer 换成下标形式（用于映射到项目源文件）。
func resolveIndexPtr(root *JNode, ptr string) (string, bool) {
	cur := root
	var out []string
	for _, seg := range splitPointer(ptr) {
		if cur == nil {
			return "", false
		}
		if cur.Kind == JArr && strings.HasPrefix(seg, "@") {
			found := -1
			for i, e := range cur.Items() {
				if e.Get("id").S() == seg[1:] {
					found = i
					break
				}
			}
			if found < 0 {
				return "", false
			}
			out = append(out, strconv.Itoa(found))
			cur = cur.Arr[found]
			continue
		}
		out = append(out, escapeSeg(seg))
		if cur.Kind == JArr {
			i, err := strconv.Atoi(seg)
			if err != nil {
				return "", false
			}
			cur = cur.Idx(i)
		} else {
			cur = cur.Get(seg)
		}
	}
	return "/" + strings.Join(out, "/"), true
}

func mapToSource(m []SourceRef, scenePtr string) (SourceRef, bool) {
	var best SourceRef
	found := false
	for _, e := range m {
		if scenePtr == e.Scene || strings.HasPrefix(scenePtr, e.Scene+"/") || e.Scene == "" {
			if !found || len(e.Scene) >= len(best.Scene) {
				best, found = e, true
			}
		}
	}
	if !found {
		return SourceRef{}, false
	}
	best.Pointer += scenePtr[len(best.Scene):]
	return best, true
}

func writeAtomic(path string, b []byte) error {
	dir := filepath.Dir(path)
	f, err := os.CreateTemp(dir, ".tickstage-save-*")
	if err != nil {
		return err
	}
	tmp := f.Name()
	if _, err := f.Write(b); err != nil {
		f.Close()
		os.Remove(tmp)
		return err
	}
	if err := f.Close(); err != nil {
		os.Remove(tmp)
		return err
	}
	if st, err := os.Stat(path); err == nil {
		_ = os.Chmod(tmp, st.Mode().Perm())
	}
	return os.Rename(tmp, path)
}

// saveEdits 把本地修改写回磁盘。磁盘已被外部改动（与 base 读取时签名不同）时拒绝。
func saveEdits(d Doc, base *Snapshot, edits []Edit) ([]string, error) {
	for f, s := range base.Files {
		now, ok := sigOf(f)
		if !ok || now.Size != s.Size || !now.MTime.Equal(s.MTime) {
			return nil, fmt.Errorf("%s 在载入后又被外部修改，请先等待外部版本载入，再决定保留哪一份", filepath.Base(f))
		}
	}
	switch d.Kind {
	case SrcScene:
		b, err := os.ReadFile(d.Path)
		if err != nil {
			return nil, err
		}
		if !bytes.Equal(b, base.Raw) {
			return nil, fmt.Errorf("磁盘内容与已载入版本不一致，未保存")
		}
		out, missing := applyEdits(b, edits)
		if len(missing) > 0 {
			return nil, fmt.Errorf("有 %d 项修改的目标已不存在", len(missing))
		}
		if _, err := ParseJSON(out); err != nil {
			return nil, err
		}
		return []string{d.Path}, writeAtomic(d.Path, out)
	case SrcProject:
		byFile := map[string][]Edit{}
		for _, e := range edits {
			ip, ok := resolveIndexPtr(base.Root, e.Ptr)
			if !ok {
				return nil, fmt.Errorf("找不到 %s", e.Ptr)
			}
			ref, ok := mapToSource(base.Map, ip)
			if !ok {
				return nil, fmt.Errorf("%s 无法对应到项目源文件", e.Ptr)
			}
			e.Ptr = ref.Pointer
			byFile[ref.File] = append(byFile[ref.File], e)
		}
		var written []string
		for rel, es := range byFile {
			abs := filepath.Join(d.Path, rel)
			b, err := os.ReadFile(abs)
			if err != nil {
				return written, err
			}
			out, missing := applyEdits(b, es)
			if len(missing) > 0 {
				return written, fmt.Errorf("%s 中有 %d 项修改无法定位", rel, len(missing))
			}
			if err := writeAtomic(abs, out); err != nil {
				return written, err
			}
			written = append(written, abs)
		}
		sort.Strings(written)
		return written, nil
	}
	return nil, fmt.Errorf("脚本生成的场景只读，请修改脚本源码")
}

// ---- 差异 ----

type ObjChange struct {
	Added, Removed bool
	Fields         map[string]string // 字段 → 旧值（紧凑 JSON）
	Ticks          []float64         // 变化的关键帧 tick
}

type ChangeSet struct {
	At      time.Time
	Objs    map[string]*ObjChange
	Order   []string
	Params  map[string]string // meta.params 键 → 旧值
	Summary string
}

func (cs *ChangeSet) obj(key string) *ObjChange {
	if cs.Objs[key] == nil {
		cs.Objs[key] = &ObjChange{Fields: map[string]string{}}
		cs.Order = append(cs.Order, key)
	}
	return cs.Objs[key]
}

func arrayByKey(arr *JNode, prefix string) (map[string]*JNode, []string) {
	m := map[string]*JNode{}
	var order []string
	if arr == nil {
		return m, nil
	}
	for i, e := range arr.Items() {
		k := prefix + "#" + strconv.Itoa(i)
		if id := e.Get("id").S(); id != "" {
			k = prefix + ":" + id
		}
		m[k] = e
		order = append(order, k)
	}
	return m, order
}

func keyframeTicks(kf *JNode) map[float64]*JNode {
	out := map[float64]*JNode{}
	if kf == nil {
		return out
	}
	for _, k := range kf.Items() {
		if t, ok := k.Get("tick").F(); ok {
			out[t] = k
		}
	}
	return out
}

func diffKeyframes(oldKF, newKF *JNode) []float64 {
	a, b := keyframeTicks(oldKF), keyframeTicks(newKF)
	var ticks []float64
	for t, n := range b {
		if o, ok := a[t]; !ok || !o.Equal(n) {
			ticks = append(ticks, t)
		}
	}
	for t := range a {
		if _, ok := b[t]; !ok {
			ticks = append(ticks, t)
		}
	}
	sort.Float64s(ticks)
	return ticks
}

func diffSnapshots(oldRoot, newRoot *JNode, oldRaw []byte) *ChangeSet {
	cs := &ChangeSet{At: time.Now(), Objs: map[string]*ObjChange{}, Params: map[string]string{}}
	if oldRoot == nil || newRoot == nil {
		return cs
	}
	for _, kind := range []struct{ field, prefix string }{{"displays", "d"}, {"emitters", "e"}, {"blocks", "b"}, {"x-layers", "l"}} {
		om, _ := arrayByKey(oldRoot.Get(kind.field), kind.prefix)
		nm, norder := arrayByKey(newRoot.Get(kind.field), kind.prefix)
		for _, k := range norder {
			n := nm[k]
			o, ok := om[k]
			if !ok {
				cs.obj(k).Added = true
				continue
			}
			if o.Equal(n) {
				continue
			}
			ch := cs.obj(k)
			for _, mbr := range n.Fields() {
				ov := o.Get(mbr.Key)
				if mbr.Val.Equal(ov) {
					continue
				}
				if mbr.Key == "keyframes" || mbr.Key == "motion" {
					ch.Ticks = append(ch.Ticks, diffKeyframes(ov, mbr.Val)...)
				}
				ch.Fields[mbr.Key] = ov.Text(oldRaw)
			}
			for _, mbr := range o.Fields() {
				if n.Get(mbr.Key) == nil {
					ch.Fields[mbr.Key] = mbr.Val.Text(oldRaw)
				}
			}
		}
		for k := range om {
			if _, ok := nm[k]; !ok {
				cs.obj(k).Removed = true
			}
		}
	}
	if o, n := oldRoot.Get("environment"), newRoot.Get("environment"); !o.Equal(n) && n != nil {
		ch := cs.obj("env")
		for _, m := range n.Fields() {
			if ov := o.Get(m.Key); !m.Val.Equal(ov) {
				ch.Fields[m.Key] = ov.Text(oldRaw)
			}
		}
	}
	if o, n := oldRoot.Get("camera"), newRoot.Get("camera"); !o.Equal(n) && n != nil {
		ch := cs.obj("camera")
		for _, m := range n.Fields() {
			if ov := o.Get(m.Key); !m.Val.Equal(ov) {
				ch.Fields[m.Key] = ov.Text(oldRaw)
				if m.Key == "keyframes" {
					ch.Ticks = diffKeyframes(ov, m.Val)
				}
			}
		}
	}
	for _, f := range []string{"durationTicks", "seed"} {
		if o, n := oldRoot.Get(f), newRoot.Get(f); !o.Equal(n) {
			cs.obj("scene").Fields[f] = o.Text(oldRaw)
		}
	}
	op, np := oldRoot.At("/meta/params"), newRoot.At("/meta/params")
	if np != nil {
		for _, m := range np.Fields() {
			if ov := op.Get(m.Key); !m.Val.Equal(ov) {
				if ov == nil {
					cs.Params[m.Key] = "—"
				} else {
					cs.Params[m.Key] = ov.Text(oldRaw)
				}
			}
		}
	}
	var parts []string
	added, removed, changed := 0, 0, 0
	for _, k := range cs.Order {
		c := cs.Objs[k]
		switch {
		case c.Added:
			added++
		case c.Removed:
			removed++
		default:
			changed++
		}
	}
	if changed > 0 {
		parts = append(parts, fmt.Sprintf("%d 个对象有改动", changed))
	}
	if added > 0 {
		parts = append(parts, fmt.Sprintf("新增 %d", added))
	}
	if removed > 0 {
		parts = append(parts, fmt.Sprintf("删除 %d", removed))
	}
	if len(cs.Params) > 0 {
		parts = append(parts, fmt.Sprintf("参数 %d 项", len(cs.Params)))
	}
	cs.Summary = strings.Join(parts, " · ")
	return cs
}

func (cs *ChangeSet) Empty() bool {
	return cs == nil || (len(cs.Objs) == 0 && len(cs.Params) == 0)
}
