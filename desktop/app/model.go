package main

// 从（含本地修改的）场景 JSON 构建大纲、轨道等派生数据。对象用稳定的键标识：
//   d:<id> 展示实体，g:<ns>.<stem> 同名编号的一组展示实体，n:<ns> 命名空间，
//   e:<id> / e#<i> 发射器，b:<id> / b#<i> 方块，l:<id> / l#<i> 分层轨道，camera，env，scene。

import (
	"fmt"
	"regexp"
	"sort"
	"strconv"
	"strings"
)

type ObjKind int

const (
	KScene ObjKind = iota
	KNamespace
	KGroup
	KDisplay
	KEmitter
	KBlock
	KLayer
	KCamera
	KEnv
	KFolder
)

type Node struct {
	Key      string
	Label    string
	Kind     ObjKind
	Ptr      string // 场景中的 pointer（展示实体等）
	Children []*Node
	Members  []string // 组：成员展示实体 id
	Ticks    []float64
	Span     [2]float64 // 发射器活动区间
	HasSpan  bool
	Depth    int
	Parent   *Node
}

type Model struct {
	Root     *Node
	ByKey    map[string]*Node
	Displays map[string]*JNode // id → 展示实体节点
	Duration float64
	Phases   []Phase
	AllTicks []float64
}

type Phase struct {
	Name       string
	Start, End float64
}

var stemRe = regexp.MustCompile(`^(.*?[a-zA-Z_])(\d+)(.*)$`)

func uniqTicks(ts []float64) []float64 {
	sort.Float64s(ts)
	out := ts[:0]
	for i, t := range ts {
		if i == 0 || t != ts[i-1] {
			out = append(out, t)
		}
	}
	return out
}

func objKeyFor(prefix string, arr *JNode, i int) (string, string) {
	e := arr.Idx(i)
	if id := e.Get("id").S(); id != "" {
		return prefix + ":" + id, "/" + map[string]string{"e": "emitters", "b": "blocks", "l": "x-layers"}[prefix] + "/@" + id
	}
	return prefix + "#" + strconv.Itoa(i), "/" + map[string]string{"e": "emitters", "b": "blocks", "l": "x-layers"}[prefix] + "/" + strconv.Itoa(i)
}

func BuildModel(root *JNode) *Model {
	m := &Model{ByKey: map[string]*Node{}, Displays: map[string]*JNode{}}
	if root == nil {
		return m
	}
	m.Duration, _ = root.Get("durationTicks").F()
	title := root.At("/meta/title").S()
	if title == "" {
		title = root.Get("id").S()
	}
	sc := &Node{Key: "scene", Label: "场景 · " + title, Kind: KScene}
	m.Root = sc
	add := func(parent, n *Node) *Node {
		n.Parent = parent
		n.Depth = parent.Depth + 1
		parent.Children = append(parent.Children, n)
		m.ByKey[n.Key] = n
		return n
	}
	m.ByKey["scene"] = sc

	// 展示实体：按 id 的命名空间（第一个点之前）和编号前缀分组。
	displays := root.Get("displays")
	nsNodes := map[string]*Node{}
	var nsOrder []string
	type item struct {
		id, ns, local, stem string
	}
	var items []item
	stemCount := map[string]int{}
	for _, d := range displays.Items() {
		id := d.Get("id").S()
		m.Displays[id] = d
		ns, local := "", id
		if i := strings.Index(id, "."); i > 0 {
			ns, local = id[:i], id[i+1:]
		}
		stem := ""
		if mm := stemRe.FindStringSubmatch(local); mm != nil {
			stem = mm[1]
		}
		items = append(items, item{id, ns, local, stem})
		if stem != "" {
			stemCount[ns+"."+stem]++
		}
		if _, ok := nsNodes[ns]; !ok {
			nsNodes[ns] = nil
			nsOrder = append(nsOrder, ns)
		}
	}
	for _, ns := range nsOrder {
		label := ns
		if ns == "" {
			label = "展示实体"
		}
		nsNodes[ns] = add(sc, &Node{Key: "n:" + ns, Label: label, Kind: KNamespace})
	}
	groups := map[string]*Node{}
	for _, it := range items {
		parent := nsNodes[it.ns]
		gk := it.ns + "." + it.stem
		if it.stem != "" && stemCount[gk] >= 2 {
			g := groups[gk]
			if g == nil {
				g = add(parent, &Node{Key: "g:" + gk, Label: it.stem, Kind: KGroup})
				groups[gk] = g
			}
			g.Members = append(g.Members, it.id)
			parent = g
		}
		d := m.Displays[it.id]
		var ts []float64
		for _, k := range d.Get("keyframes").Items() {
			if t, ok := k.Get("tick").F(); ok {
				ts = append(ts, t)
			}
		}
		add(parent, &Node{Key: "d:" + it.id, Label: it.local, Kind: KDisplay, Ptr: "/displays/@" + it.id, Members: []string{it.id}, Ticks: uniqTicks(ts)})
	}
	for _, g := range groups {
		g.Label = fmt.Sprintf("%s ×%d", g.Label, len(g.Members))
	}

	for _, spec := range []struct {
		field, prefix, label string
		kind                 ObjKind
	}{{"emitters", "e", "粒子发射器", KEmitter}, {"blocks", "b", "方块", KBlock}, {"x-layers", "l", "分层轨道", KLayer}} {
		arr := root.Get(spec.field)
		if arr.Len() == 0 {
			continue
		}
		folder := add(sc, &Node{Key: "f:" + spec.field, Label: spec.label, Kind: KFolder})
		for i, e := range arr.Items() {
			key, ptr := objKeyFor(spec.prefix, arr, i)
			label := e.Get("id").S()
			if label == "" {
				label = fmt.Sprintf("%s %d", spec.label, i+1)
			}
			if k := e.Get("kind").S(); k != "" {
				label += " · " + k
			}
			n := add(folder, &Node{Key: key, Label: label, Kind: spec.kind, Ptr: ptr})
			if spec.kind == KEmitter {
				s, _ := e.Get("start").F()
				en, ok := e.Get("end").F()
				if !ok {
					en = m.Duration
				}
				n.Span, n.HasSpan = [2]float64{s, en}, true
				var ts []float64
				for _, k := range e.Get("motion").Items() {
					if t, ok := k.Get("tick").F(); ok {
						ts = append(ts, t)
					}
				}
				n.Ticks = uniqTicks(append(ts, s, en))
			}
			if spec.kind == KLayer {
				if s, ok := e.Get("start").F(); ok {
					n.Ticks = []float64{s}
				}
			}
		}
	}

	cam := add(sc, &Node{Key: "camera", Label: "作品机位", Kind: KCamera, Ptr: "/camera"})
	var cts []float64
	for _, k := range root.At("/camera/keyframes").Items() {
		if t, ok := k.Get("tick").F(); ok {
			cts = append(cts, t)
		}
	}
	cam.Ticks = uniqTicks(cts)
	add(sc, &Node{Key: "env", Label: "环境", Kind: KEnv, Ptr: "/environment"})

	// 组、命名空间的关键帧取成员并集。
	var fold func(n *Node) []float64
	fold = func(n *Node) []float64 {
		if len(n.Children) == 0 {
			return n.Ticks
		}
		var ts []float64
		for _, c := range n.Children {
			ts = append(ts, fold(c)...)
			if n.Kind == KNamespace || n.Kind == KScene {
				n.Members = append(n.Members, c.Members...)
			}
		}
		n.Ticks = uniqTicks(append(ts, n.Ticks...))
		return n.Ticks
	}
	fold(sc)
	m.AllTicks = sc.Ticks

	for _, p := range root.At("/meta/phases").Items() {
		s, _ := p.Get("start").F()
		e, _ := p.Get("end").F()
		m.Phases = append(m.Phases, Phase{Name: p.Get("name").S(), Start: s, End: e})
	}
	return m
}

// changeFor 返回节点（含子孙）在变更集中的状态：0 无，1 修改，2 新增。
func changeFor(cs *ChangeSet, n *Node) int {
	if cs == nil || n == nil {
		return 0
	}
	best := 0
	if c := cs.Objs[n.Key]; c != nil {
		if c.Added {
			return 2
		}
		best = 1
	}
	for _, id := range n.Members {
		if c := cs.Objs["d:"+id]; c != nil {
			if c.Added && (n.Kind == KDisplay) {
				return 2
			}
			if c.Added && best < 2 && allAdded(cs, n) {
				best = 2
			} else if best == 0 {
				best = 1
			}
		}
	}
	if n.Kind == KScene && (len(cs.Params) > 0 || cs.Objs["scene"] != nil) && best == 0 {
		best = 1
	}
	return best
}

func allAdded(cs *ChangeSet, n *Node) bool {
	for _, id := range n.Members {
		if c := cs.Objs["d:"+id]; c == nil || !c.Added {
			return false
		}
	}
	return len(n.Members) > 0
}

// changedTicks 返回节点在变更集中变化的关键帧（新增对象取其全部关键帧）。
func changedTicks(cs *ChangeSet, m *Model, n *Node) []float64 {
	if cs == nil || n == nil {
		return nil
	}
	var ts []float64
	if c := cs.Objs[n.Key]; c != nil {
		ts = append(ts, c.Ticks...)
		if c.Added {
			ts = append(ts, n.Ticks...)
		}
	}
	for _, id := range n.Members {
		c := cs.Objs["d:"+id]
		if c == nil {
			continue
		}
		ts = append(ts, c.Ticks...)
		if c.Added {
			if d := m.ByKey["d:"+id]; d != nil {
				ts = append(ts, d.Ticks...)
			}
		}
	}
	return uniqTicks(ts)
}
