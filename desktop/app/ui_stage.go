package main

import (
	"fmt"
	"math"
	"slices"
	"strings"

	"github.com/egoist/mygo/ui"
)

func (s *stageSession) view(c *ui.Context) {
	p := s.current
	if p != nil {
		p.advancePlay(c.Now())
		if p.playing {
			c.AnimationFrame()
		}
		p.shortcuts(c)
	}
	ui.Column(c).Fill().Background(cBg).Children(func() {
		ui.Row(c).Height(44).Padding(0, 12).Gap(8).Background(cBar).Children(func() {
			back := ui.ButtonBase(c).Size(30, 30).Center().Radius(4).Label("返回").Tooltip("返回原作品")
			if back.Hovered() {
				back.Background(cHover)
			}
			back.Children(func() { icon(c, icBack, 16, cText) })
			if back.Clicked() {
				s.host.closeViewer()
				return
			}
			ui.Text(c, s.title()).FontSize(14).Bold().TextColor(cBright).SingleLine().Ellipsis("…").Shrink(1).MinWidth(0)
			ui.Spacer(c)
			if len(s.list) > 0 {
				label := "选择预览内容"
				if p != nil {
					label = clip(p.data.Subject.label(), 34)
				}
				quietBtn(c, label+"  ▾").Label("选择预览内容").Menu(func(m *ui.Menu) {
					for _, item := range s.list {
						if m.Item(item.label()).Checked(p != nil && item == p.data.Subject).Chosen() {
							s.load(s.selectedID(), item, false)
						}
					}
				})
			}
			if p != nil {
				if p.camTouched && p.director == nil && quietBtn(c, "作品机位").Clicked() {
					p.UseSceneCamera()
				}
				if s.predecessor() != "" {
					title := "对比上一版"
					if s.compare {
						title = "结束对比"
					}
					if flatBtn(c.Key("stage-compare"), title, s.compare).Label(title).Clicked() && s.pending == nil {
						s.toggleCompare()
					}
				}
			}
			quietBtn(c, "版本  ▾").Label("版本记录").Menu(s.history)
		})
		if s.host.stage != s {
			return
		}
		s.status(c)
		if p == nil {
			ui.Spacer(c)
			return
		}
		ui.Row(c).Grow(1).MinHeight(0).Gap(2).AlignItems(ui.Stretch).Children(func() {
			if s.compare && s.previous != nil {
				s.previous.drawPane(c, true)
			}
			p.drawPane(c, false)
		})
		p.watchTransport(c)
	})
}

func (s *stageSession) history(m *ui.Menu) {
	if m.Item("跟随 latest").Checked(s.pin == "").Chosen() {
		s.pin = ""
		s.load(s.latest, s.want, false)
	}
	if s.current != nil && m.Item("固定当前版本").Checked(s.pin == s.current.id).Chosen() {
		s.pin, s.want, s.list = s.current.id, s.current.data.Subject, s.current.data.List
		s.problem = ""
		s.abort()
	}
	if m.Item("重新校验").Chosen() {
		s.load(s.selectedID(), s.want, false)
	}
	m.Separator()
	seen := map[string]bool{}
	for _, r := range s.runs {
		if !r.OK {
			m.Item(r.At.Format("01-02 15:04") + "  失败 · " + r.Revision[:10] + " · " + clip(r.Code+" "+r.Message, 55) + " · " + r.Name).Disabled(true)
		} else if r.Activated && !seen[r.Revision] {
			seen[r.Revision] = true
			if m.Item(r.At.Format("01-02 15:04") + "  " + r.Revision[:12]).Checked(s.pin == r.Revision).Chosen() {
				s.pin = r.Revision
				s.load(s.pin, s.want, false)
			}
		}
	}
}

func (s *stageSession) status(c *ui.Context) {
	ui.Row(c).Height(30).Padding(0, 14).Gap(12).Background(cPanel).Children(func() {
		ui.Text(c, "Stage  /  只读").FontSize(12).TextColor(cMuted).Tooltip("只读取已生成的数据，不运行作品脚本")
		state, color := "跟随最新", cGreenTxt
		if s.pin != "" {
			state, color = "固定版本", cAmberTxt
		}
		ui.Text(c, state).FontSize(12).TextColor(color)
		if s.latest != "" {
			monoTxt(c, "latest  "+s.latest[:10], cMuted)
		}
		if p := s.current; p != nil {
			if p.director != nil {
				monoTxt(c, fmt.Sprintf("seed %d", p.data.Seed), cMuted)
			}
			if p.sel != "" {
				text := p.sel
				if n := p.model.ByKey[p.sel]; n != nil {
					text = n.Label
				}
				ui.Text(c, "选中 · "+clip(text, 20)).FontSize(12).TextColor(cText).SingleLine().Ellipsis("…").Shrink(1).MinWidth(0)
			}
			if p.data.Note != "" {
				ui.Text(c, p.data.Note).FontSize(12).TextColor(cAmberTxt)
			}
			if s.compare && s.previous != nil {
				if p.director != nil && p.data.Seed != s.previous.data.Seed {
					ui.Text(c, "种子不同").FontSize(12).TextColor(cAmberTxt)
				}
				files := s.changedFiles()
				ui.Text(c, fmt.Sprintf("%d 个文件变化", len(files))).FontSize(12).TextColor(cText).Tooltip(strings.Join(files, "\n"))
			}
		}
		ui.Spacer(c)
		if s.pending != nil {
			monoTxt(c, "正在载入 "+s.pending.id[:10], cAmberTxt)
		}
	})
	msg := s.problem
	if msg == "" && len(s.runs) > 0 && !s.runs[0].OK {
		r := s.runs[0]
		msg = "最近运行失败 · " + r.Revision[:10] + " · " + r.Code + " " + r.Message + " · " + r.Name
	}
	if msg != "" {
		ui.Row(c).Padding(6, 14).Gap(8).Background(ui.Hex("#432b30")).Children(func() {
			ui.Text(c, clip(msg, 136)).FontSize(12).TextColor(cRedTxt).Wrap().Shrink(1).MinWidth(0).Tooltip(msg)
			ui.Spacer(c)
			if s.problem != "" && flatBtn(c, "重试", false).Clicked() {
				s.load(s.selectedID(), s.want, false)
			}
		})
	}
}

func (s *stageSession) changedFiles() []string {
	a, b := s.previous.data.Outputs, s.current.data.Outputs
	var out []string
	for k, v := range a {
		if b[k] != v {
			out = append(out, k)
		}
	}
	for k := range b {
		if _, ok := a[k]; !ok {
			out = append(out, k)
		}
	}
	slices.Sort(out)
	return out
}

func (p *stagePane) drawPane(c *ui.Context, reference bool) {
	title := "当前"
	if reference {
		title = "上一版"
	}
	ui.Column(c.Key(title)).Grow(1).Basis(0).MinWidth(0).Background(cViewBg).Children(func() {
		vp := ui.Box(c).Grow(1).MinHeight(0).Clip()
		if reference || p.director != nil {
			vp.Draw(func(painter *ui.Painter, r ui.Rect) {
				if !reference {
					p.vpW, p.vpH = r.W, r.H
				}
				if p.bitmap != nil {
					painter.Image(p.bitmap, r, ui.Contain)
				}
			})
		}
		vp.Children(func() {
			if !reference && p.director == nil {
				p.viewportCanvas(c)
			}
			ui.Row(c).Absolute().Top(12).Left(12).Gap(8).Padding(4, 8).Radius(4).Background(ui.RGBA(15, 16, 18, .76)).Children(func() {
				ui.Text(c, title).FontSize(12).TextColor(cBright)
				monoTxt(c, p.id[:10], cText)
				if p.session.compare {
					monoTxt(c, fmt.Sprintf("T%.1f", p.frame.Tick), cMuted)
					if reference && math.Abs(p.frame.Tick-p.session.current.frame.Tick) > .05 {
						ui.Text(c, "时刻不同").FontSize(12).TextColor(cAmberTxt)
					}
				}
			})
		})
	})
}
