package main


import (
	"fmt"
	"strings"

	"github.com/egoist/mygo/ui"
)

type Workspace int

const (
	WsLayout Workspace = iota
	WsAnim
	WsFx
	WsCombat
	WsCompare
	WsDeliver
)

var wsNames = []string{"布局", "动画", "特效", "战斗模拟", "候选评审", "交付"}

func (w Workspace) String() string { return wsNames[w] }

func (w Workspace) needsDoc() bool { return w != WsCombat && w != WsCompare }

func (a *App) SwitchWorkspace(w Workspace) {
	if w == a.ws {
		return
	}
	n := a.settleDrafts()
	a.ws = w
	a.page = 1
	a.ed.dragging, a.ed.scrubbing = false, false
	if n > 0 {
		a.notify(fmt.Sprintf("切换前已把 %d 个正在输入的值记为本地修改（未保存）", n), false)
	}
	a.logf("workspace %s", w)
	switch w {
	case WsFx:
		a.ensureScan()
	case WsDeliver:
		a.ensureScan()
	case WsCombat:
		a.combatEnter()
	case WsCompare:
		a.compareEnter()
	}
}

func (a *App) settleDrafts() int {
	n := 0
	for k, fn := range a.ed.pending {
		if fn != nil {
			fn()
			n++
		}
		delete(a.ed.pending, k)
	}
	for k := range a.ed.wasFocused {
		delete(a.ed.wasFocused, k)
		delete(a.drafts, k)
	}
	return n
}

func (a *App) workspaceTabs(c *ui.Context) {
	ui.Row(c).Border(1, cEdge).Radius(4).Clip().Background(ui.Hex("#202125")).Children(func() {
		for i, name := range wsNames {
			w := Workspace(i)
			seg := ui.ButtonBase(c.Key("ws:"+name)).Padding(4, 14).Label("工作区 " + name).FocusRing(false)
			on := a.ws == w
			if on {
				seg.Background(cHover)
			} else if seg.Hovered() {
				seg.Background(ui.Hex("#2a2b30"))
			}
			if !on && w.needsDoc() && a.doc == nil {
				seg.Tooltip("需要先打开一个作品")
			}
			if seg.Clicked() {
				if w.needsDoc() && a.doc == nil {
					a.notify("「"+name+"」围绕当前作品工作：请先在项目页打开场景、数据项目或脚本", true)
				} else {
					a.SwitchWorkspace(w)
				}
			}
			seg.Children(func() {
				col := ui.Hex("#9a9ea7")
				if on {
					col = cBright
				}
				ui.Text(c, name).FontSize(12).TextColor(col)
			})
		}
	})
}

func (a *App) editorBody(c *ui.Context) {
	switch a.ws {
	case WsAnim:
		a.animView(c)
	case WsFx:
		a.fxView(c)
	case WsCombat:
		a.combatView(c)
	case WsCompare:
		a.compareView(c)
	case WsDeliver:
		a.deliverView(c)
	default:
		ui.Row(c).Grow(1).Gap(1).Background(cEdge).AlignItems(ui.Stretch).MinHeight(0).Children(func() {
			a.outline(c)
			ui.Column(c).Grow(1).Gap(1).MinWidth(0).Background(cEdge).Children(func() {
				a.viewportSection(c)
				a.dopesheet(c)
			})
			a.properties(c)
		})
	}
}

func (a *App) guardUnsaved(what string) bool {
	if a.doc != nil && len(a.edits) > 0 {
		a.confirm = &Confirm{
			Title: fmt.Sprintf("当前作品有 %d 项未保存的本地修改", len(a.edits)),
			Body:  what + "会替换当前作品。请先保存或放弃本地修改；本地修改只存在于客户端，不会自动丢弃。",
			Buttons: []ConfirmButton{
				{Label: "保存修改", Primary: true, Do: func() { a.Save() }},
				{Label: "取消", Do: func() {}},
			},
		}
		return false
	}
	return true
}

type Confirm struct {
	WindowOnly bool
	Title      string
	Body       string
	Buttons    []ConfirmButton
}

type ConfirmButton struct {
	Label   string
	Primary bool
	Do      func()
}

func (a *App) confirmView(c *ui.Context) {
	cf := a.confirm
	if cf == nil {
		return
	}
	ui.Box(c).Absolute().Left(0).Top(0).Right(0).Bottom(0).Background(ui.RGBA(0, 0, 0, 0.45)).Center().Children(func() {
		ui.Column(c).Width(460).Padding(16).Gap(10).Radius(6).Background(ui.Hex("#26272b")).Border(1, ui.Hex("#3a3c42")).Label("确认").Children(func() {
			ui.Text(c, cf.Title).FontSize(14).Bold().TextColor(cBright).Wrap()
			for _, line := range strings.Split(cf.Body, "\n") {
				ui.Text(c, line).FontSize(12).TextColor(cText).Wrap()
			}
			ui.Row(c).Gap(8).Justify(ui.End).Children(func() {
				for _, b := range cf.Buttons {
					b := b
					if flatBtn(c.Key("cf:"+b.Label), b.Label, b.Primary).Clicked() {
						a.confirm = nil
						b.Do()
					}
				}
			})
		})
	})
}
