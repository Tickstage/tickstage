package main

// 保序 JSON：解析时记录每个值在原文中的字节区间，按 JSON Pointer 定位并只替换该区间，
// 保存时不重排键、不改动其他格式。

import (
	"encoding/json"
	"fmt"
	"strconv"
	"strings"
	"unicode/utf8"
)

type JKind int

const (
	JNull JKind = iota
	JBool
	JNum
	JStr
	JArr
	JObj
)

type JMember struct {
	Key string
	Val *JNode
}

type JNode struct {
	Kind       JKind
	Bool       bool
	Num        float64
	Str        string
	Arr        []*JNode
	Obj        []JMember
	Start, End int // 原文字节区间 [Start, End)
}

type JSONError struct {
	Offset    int
	Line, Col int
	Msg       string
}

func (e *JSONError) Error() string {
	return fmt.Sprintf("第 %d 行第 %d 列：%s", e.Line, e.Col, e.Msg)
}

type jparser struct {
	s   []byte
	pos int
}

func ParseJSON(b []byte) (*JNode, error) {
	p := &jparser{s: b}
	p.ws()
	n, err := p.value()
	if err != nil {
		return nil, err
	}
	p.ws()
	if p.pos != len(p.s) {
		return nil, p.err("值之后还有多余内容")
	}
	return n, nil
}

func (p *jparser) err(msg string) error {
	line, col := 1, 1
	for i := 0; i < p.pos && i < len(p.s); i++ {
		if p.s[i] == '\n' {
			line++
			col = 1
		} else {
			col++
		}
	}
	return &JSONError{Offset: p.pos, Line: line, Col: col, Msg: msg}
}

func (p *jparser) ws() {
	for p.pos < len(p.s) {
		switch p.s[p.pos] {
		case ' ', '\t', '\n', '\r':
			p.pos++
		default:
			return
		}
	}
}

func (p *jparser) value() (*JNode, error) {
	if p.pos >= len(p.s) {
		return nil, p.err("内容意外结束（文件可能只写了一半）")
	}
	start := p.pos
	switch c := p.s[p.pos]; {
	case c == '{':
		p.pos++
		n := &JNode{Kind: JObj, Start: start}
		p.ws()
		if p.pos < len(p.s) && p.s[p.pos] == '}' {
			p.pos++
			n.End = p.pos
			return n, nil
		}
		for {
			p.ws()
			if p.pos >= len(p.s) || p.s[p.pos] != '"' {
				return nil, p.err("对象里应为字符串键")
			}
			k, err := p.str()
			if err != nil {
				return nil, err
			}
			p.ws()
			if p.pos >= len(p.s) || p.s[p.pos] != ':' {
				return nil, p.err("键后应为冒号")
			}
			p.pos++
			p.ws()
			v, err := p.value()
			if err != nil {
				return nil, err
			}
			n.Obj = append(n.Obj, JMember{k, v})
			p.ws()
			if p.pos >= len(p.s) {
				return nil, p.err("对象没有闭合（文件可能只写了一半）")
			}
			if p.s[p.pos] == ',' {
				p.pos++
				continue
			}
			if p.s[p.pos] == '}' {
				p.pos++
				n.End = p.pos
				return n, nil
			}
			return nil, p.err("对象成员之间应为逗号")
		}
	case c == '[':
		p.pos++
		n := &JNode{Kind: JArr, Start: start}
		p.ws()
		if p.pos < len(p.s) && p.s[p.pos] == ']' {
			p.pos++
			n.End = p.pos
			return n, nil
		}
		for {
			p.ws()
			v, err := p.value()
			if err != nil {
				return nil, err
			}
			n.Arr = append(n.Arr, v)
			p.ws()
			if p.pos >= len(p.s) {
				return nil, p.err("数组没有闭合（文件可能只写了一半）")
			}
			if p.s[p.pos] == ',' {
				p.pos++
				continue
			}
			if p.s[p.pos] == ']' {
				p.pos++
				n.End = p.pos
				return n, nil
			}
			return nil, p.err("数组元素之间应为逗号")
		}
	case c == '"':
		s, err := p.str()
		if err != nil {
			return nil, err
		}
		return &JNode{Kind: JStr, Str: s, Start: start, End: p.pos}, nil
	case c == 't' || c == 'f' || c == 'n':
		for _, lit := range []string{"true", "false", "null"} {
			if strings.HasPrefix(string(p.s[p.pos:min(p.pos+5, len(p.s))]), lit) {
				p.pos += len(lit)
				n := &JNode{Start: start, End: p.pos}
				switch lit {
				case "true":
					n.Kind, n.Bool = JBool, true
				case "false":
					n.Kind = JBool
				}
				return n, nil
			}
		}
		return nil, p.err("无法识别的字面量")
	case c == '-' || (c >= '0' && c <= '9'):
		for p.pos < len(p.s) && strings.IndexByte("+-0123456789.eE", p.s[p.pos]) >= 0 {
			p.pos++
		}
		f, err := strconv.ParseFloat(string(p.s[start:p.pos]), 64)
		if err != nil {
			p.pos = start
			return nil, p.err("数字格式错误")
		}
		return &JNode{Kind: JNum, Num: f, Start: start, End: p.pos}, nil
	default:
		return nil, p.err(fmt.Sprintf("意外的字符 %q", c))
	}
}

func (p *jparser) str() (string, error) {
	start := p.pos
	p.pos++
	esc := false
	for p.pos < len(p.s) {
		c := p.s[p.pos]
		if esc {
			esc = false
		} else if c == '\\' {
			esc = true
		} else if c == '"' {
			p.pos++
			var s string
			if err := json.Unmarshal(p.s[start:p.pos], &s); err != nil {
				p.pos = start
				return "", p.err("字符串转义错误")
			}
			return s, nil
		} else if c < 0x20 {
			return "", p.err("字符串中有控制字符")
		}
		p.pos++
	}
	p.pos = start
	return "", p.err("字符串没有闭合（文件可能只写了一半）")
}

// ---- 访问 ----

func (n *JNode) Get(key string) *JNode {
	if n == nil || n.Kind != JObj {
		return nil
	}
	for _, m := range n.Obj {
		if m.Key == key {
			return m.Val
		}
	}
	return nil
}

func (n *JNode) Idx(i int) *JNode {
	if n == nil || n.Kind != JArr || i < 0 || i >= len(n.Arr) {
		return nil
	}
	return n.Arr[i]
}

func (n *JNode) Len() int {
	if n == nil {
		return 0
	}
	if n.Kind == JArr {
		return len(n.Arr)
	}
	return len(n.Obj)
}

func (n *JNode) S() string {
	if n == nil || n.Kind != JStr {
		return ""
	}
	return n.Str
}

func (n *JNode) F() (float64, bool) {
	if n == nil || n.Kind != JNum {
		return 0, false
	}
	return n.Num, true
}

func (n *JNode) Vec() ([]float64, bool) {
	if n == nil || n.Kind != JArr {
		return nil, false
	}
	out := make([]float64, len(n.Arr))
	for i, e := range n.Arr {
		if e.Kind != JNum {
			return nil, false
		}
		out[i] = e.Num
	}
	return out, true
}

// Text 返回节点在原文中的文本（压成一行）。
func (n *JNode) Text(src []byte) string {
	if n == nil {
		return ""
	}
	return compactJSON(src[n.Start:n.End])
}

func compactJSON(b []byte) string {
	var sb strings.Builder
	in := false
	esc := false
	for len(b) > 0 {
		r, size := utf8.DecodeRune(b)
		b = b[size:]
		if in {
			sb.WriteRune(r)
			if esc {
				esc = false
			} else if r == '\\' {
				esc = true
			} else if r == '"' {
				in = false
			}
			continue
		}
		switch r {
		case ' ', '\n', '\r', '\t':
			continue
		case '"':
			in = true
		}
		sb.WriteRune(r)
	}
	return sb.String()
}

// Equal 比较两个节点的值（不看格式）。
func (n *JNode) Equal(o *JNode) bool {
	if n == nil || o == nil {
		return n == o
	}
	if n.Kind != o.Kind {
		return false
	}
	switch n.Kind {
	case JNull:
		return true
	case JBool:
		return n.Bool == o.Bool
	case JNum:
		return n.Num == o.Num
	case JStr:
		return n.Str == o.Str
	case JArr:
		if len(n.Arr) != len(o.Arr) {
			return false
		}
		for i := range n.Arr {
			if !n.Arr[i].Equal(o.Arr[i]) {
				return false
			}
		}
		return true
	default:
		if len(n.Obj) != len(o.Obj) {
			return false
		}
		for _, m := range n.Obj {
			if !m.Val.Equal(o.Get(m.Key)) {
				return false
			}
		}
		return true
	}
}

// ---- JSON Pointer（段 @id 按数组元素的 id 匹配，与 agent 工具一致） ----

func splitPointer(ptr string) []string {
	if ptr == "" {
		return nil
	}
	parts := strings.Split(strings.TrimPrefix(ptr, "/"), "/")
	for i, s := range parts {
		parts[i] = strings.ReplaceAll(strings.ReplaceAll(s, "~1", "/"), "~0", "~")
	}
	return parts
}

func escapeSeg(s string) string {
	return strings.ReplaceAll(strings.ReplaceAll(s, "~", "~0"), "/", "~1")
}

func (n *JNode) At(ptr string) *JNode {
	cur := n
	for _, seg := range splitPointer(ptr) {
		if cur == nil {
			return nil
		}
		switch cur.Kind {
		case JObj:
			cur = cur.Get(seg)
		case JArr:
			if strings.HasPrefix(seg, "@") {
				id := seg[1:]
				var hit *JNode
				for _, e := range cur.Arr {
					if e.Get("id").S() == id {
						hit = e
						break
					}
				}
				cur = hit
			} else {
				i, err := strconv.Atoi(seg)
				if err != nil {
					return nil
				}
				cur = cur.Idx(i)
			}
		default:
			return nil
		}
	}
	return cur
}

// ReplaceAt 把 ptr 处的值替换为 val 的 JSON 文本，返回新的原文。ptr 必须已存在。
func ReplaceAt(src []byte, root *JNode, ptr string, val any) ([]byte, error) {
	n := root.At(ptr)
	if n == nil {
		return nil, fmt.Errorf("找不到 %s", ptr)
	}
	enc, err := json.Marshal(val)
	if err != nil {
		return nil, err
	}
	out := make([]byte, 0, len(src)+len(enc))
	out = append(out, src[:n.Start]...)
	out = append(out, enc...)
	out = append(out, src[n.End:]...)
	return out, nil
}

// ToAny 把节点转成 Go 值（对象用 map，丢失键序；只用于小片段比较与编码）。
func (n *JNode) ToAny() any {
	if n == nil {
		return nil
	}
	switch n.Kind {
	case JBool:
		return n.Bool
	case JNum:
		return n.Num
	case JStr:
		return n.Str
	case JArr:
		out := make([]any, len(n.Arr))
		for i, e := range n.Arr {
			out[i] = e.ToAny()
		}
		return out
	case JObj:
		out := map[string]any{}
		for _, m := range n.Obj {
			out[m.Key] = m.Val.ToAny()
		}
		return out
	}
	return nil
}

// Items / Fields：对 nil 或类型不符的节点返回空切片，方便直接 range。
func (n *JNode) Items() []*JNode {
	if n == nil || n.Kind != JArr {
		return nil
	}
	return n.Arr
}

func (n *JNode) Fields() []JMember {
	if n == nil || n.Kind != JObj {
		return nil
	}
	return n.Obj
}
