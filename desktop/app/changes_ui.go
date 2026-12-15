package main

// 外部修改的呈现：强调随时间淡出；多处改动按组聚合；字段与关键帧明细可查。

import (
	"fmt"
	"github.com/egoist/mygo/ui"
	"sort"
	"strings"
	"time"
)

const (
	emphasisHold = 600 * time.Millisecond
	emphasisFade = 2 * time.Second
)

// changeEmphasis：载入后先保持 0.6 s，再在 2 s 内淡出到 0。
func changeEmphasis(at, now time.Time) float32 {
	age := now.Sub(at)
	if age < emphasisHold {
		return 1
	}
	k := 1 - float32((age-emphasisHold).Seconds()/emphasisFade.Seconds())
	if k < 0 {
		return 0
	}
	return k
}

// chgFresh：外部修改标记只在载入后的强调期内出现，之后淡去；明细在「文件与修改」里按需查看。
func (a *App) chgFresh(c *ui.Context) bool {
	if !a.showChg || a.changes == nil {
		return false
	}
	if changeEmphasis(a.changes.At, c.Now()) <= 0 {
		return false
	}
	c.After(time.Second / 30)
	return true
}

type changeGroup struct {
	Key    string // 大纲节点键（组或单个对象）
	Label  string
	First  string // 组里第一个变化对象的名字（只变了一个时直接说它）
	Count  int
	Added  int
	Fields map[string]int
	Ticks  []float64
}

// changeGroups 把逐对象差异按大纲中的编号组合并：「stone ×8 · color」而不是 8 条。
func changeGroups(cs *ChangeSet, m *Model) []changeGroup {
	if cs == nil || m == nil {
		return nil
	}
	idx := map[string]int{}
	var out []changeGroup
	for _, k := range cs.Order {
		ch := cs.Objs[k]
		gk, label := k, k
		if n := m.ByKey[k]; n != nil {
			label = n.Label
			if n.Parent != nil && n.Parent.Kind == KGroup {
				gk, label = n.Parent.Key, n.Parent.Label
			}
		} else if ch.Removed {
			label = strings.TrimPrefix(strings.TrimPrefix(k, "d:"), "e:") + "（已删除）"
		}
		i, ok := idx[gk]
		if !ok {
			i = len(out)
			idx[gk] = i
			first := ""
			if n := m.ByKey[k]; n != nil {
				first = n.Label
			}
			out = append(out, changeGroup{Key: gk, Label: label, First: first, Fields: map[string]int{}})
		}
		g := &out[i]
		g.Count++
		if ch.Added {
			g.Added++
		}
		for f := range ch.Fields {
			g.Fields[f]++
		}
		g.Ticks = append(g.Ticks, ch.Ticks...)
	}
	for i := range out {
		out[i].Ticks = uniqTicks(out[i].Ticks)
	}
	return out
}

func (g changeGroup) fieldText() string {
	if g.Added == g.Count {
		return "新增"
	}
	var ks []string
	for k := range g.Fields {
		ks = append(ks, k)
	}
	sort.Strings(ks)
	parts := make([]string, 0, len(ks))
	for _, k := range ks {
		if (k == "keyframes" || k == "motion") && len(g.Ticks) > 0 {
			parts = append(parts, fmt.Sprintf("%s（%d 个 tick）", k, len(g.Ticks)))
		} else {
			parts = append(parts, k)
		}
	}
	return strings.Join(parts, " · ")
}
