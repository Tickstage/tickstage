package main

import (
	"encoding/json"
	"path/filepath"
	"regexp"
	"strings"

	"github.com/egoist/mygo"
	"github.com/egoist/mygo/ui"
)

type card struct {
	Path  string
	Title string
	Kind  SourceKind
	Note  string
	Rec   bool
}

func (a *App) sampleCards() []card {
	r := a.env.Root
	var out []card
	add := func(rel, title, note string) {
		p := filepath.Join(r, rel)
		if !fileExists(p) {
			return
		}
		d, err := detectDoc(p)
		if err != nil {
			return
		}
		out = append(out, card{Path: d.Path, Title: title, Kind: d.Kind, Note: note})
	}
	add("examples/effects/astral-lotus.ts", "星莲机关", "examples/effects")
	add("examples/projects/lantern-orbit", "灯笼环绕", "examples/projects")
	add("fixtures/core/showcase.json", "showcase", "fixtures/core")
	add("examples/layers/crystal-ripple.json", "水晶涟漪", "examples/layers")
	add("examples/layers/prism-ward.json", "棱晶结界", "examples/layers")
	add("examples/layers/star-rite.json", "星仪", "examples/layers")
	add("examples/layers/ensemble.json", "群像", "examples/layers")
	add("examples/effects/frost-bloom.ts", "霜华", "examples/effects")
	add("examples/effects/copper-bell.ts", "铜钟", "examples/effects")
	add("fixtures/core/minimal.json", "minimal", "fixtures/core")
	return out
}

func (a *App) cards() []card {
	var out []card
	seen := map[string]bool{}
	for _, it := range a.env.Settings.Recent {
		d, err := detectDoc(it.Path)
		if err != nil {
			// 文件被移走或删除：保留卡片，缩略图处显示“找不到文件”。
			if isMissing(err) && !seen[it.Path] {
				seen[it.Path] = true
				out = append(out, card{Path: it.Path, Title: it.Title, Note: it.Path, Rec: true})
			}
			continue
		}
		seen[d.Path] = true
		rel, err := filepath.Rel(a.env.Root, d.Path)
		note := d.Path
		if err == nil && !strings.HasPrefix(rel, "..") {
			note = rel
		}
		out = append(out, card{Path: d.Path, Title: it.Title, Kind: d.Kind, Note: note, Rec: true})
	}
	for _, c := range a.sampleCards() {
		if !seen[c.Path] {
			out = append(out, c)
		}
	}
	return out
}

// 项目页：继续当前作品、最近作品、少量示例。打开方式、新建、回放、评审、接入与设置都在右上角。
func (a *App) startView(c *ui.Context) {
	ui.Column(c).Fill().Background(cBg).Children(func() {
		ui.Row(c).Height(48).Padding(0, 12, 0, 18).Gap(8).Background(cBar).BorderWidth(0, 0, 1, 0).BorderColor(cEdge).Children(func() {
			if a.startFilter >= 10 {
				back := ui.ButtonBase(c).Size(32, 32).Radius(4).Center().Label("返回项目").FocusRing(false)
				if back.Hovered() {
					back.Background(ui.RGBA(255, 255, 255, 0.07))
				}
				if back.Clicked() {
					a.startFilter = 0
				}
				back.Children(func() { icon(c, icBack, 16, cText) })
			} else {
				icon(c, icLogo, 20, cBright)
			}
			ui.Text(c, "Tickstage").FontSize(14).Bold().TextColor(cBright)
			ui.Spacer(c)
			if a.doc != nil {
				if flatBtn(c, "继续 "+clip(a.displayTitle(), 18), true).Label("回到 " + a.doc.Title).Clicked() {
					a.page = 1
				}
			}
			ob := quietBtn(c, "打开…").Label("打开")
			ob.Menu(func(m *ui.Menu) {
				if m.Item("打开文件…").Chosen() {
					a.openDialog(false)
				}
				if m.Item("打开 Stage 工作区…（只读）").Chosen() {
					a.openDialog(true)
				}
				if m.Item("打开文件夹…").Chosen() {
					a.openDialog(true)
				}
			})
			more := ui.ButtonBase(c).Size(32, 32).Radius(4).Center().Label("更多").Tooltip("更多").FocusRing(false)
			if more.Hovered() {
				more.Background(ui.RGBA(255, 255, 255, 0.07))
			}
			more.Children(func() { icon(c, icMore, 16, cText) })
			more.Menu(func(m *ui.Menu) {
				if m.Item("新建空场景…").Chosen() {
					a.createScene()
				}
				if m.Item("战斗回放").Chosen() {
					a.detail = true
					a.SwitchWorkspace(WsCombat)
					a.page = 1
				}
				if m.Item("候选评审").Chosen() {
					a.detail = true
					a.SwitchWorkspace(WsCompare)
					a.page = 1
				}
				m.Separator()
				a.resourceMenu(m)
				if m.Item("外部 AI 接入").Chosen() {
					a.startFilter = 10
				}
				if m.Item("设置").Chosen() {
					a.startFilter = 20
				}
			})
		})
		ui.Scroll(c).Grow(1).Children(func() {
			switch a.startFilter / 10 {
			case 1:
				a.startConnect(c)
			case 2:
				a.startSettings(c)
			default:
				a.startProjects(c)
			}
		})
		if !fileExists(a.env.ViewdBin) {
			ui.Row(c).Padding(8, 18).Gap(8).Background(ui.RGBA(229, 83, 75, 0.12)).Children(func() {
				ui.Text(c, "预览组件还没准备好，作品暂时显示不出来。用 desktop/run.sh 启动会自动准备。").FontSize(12).TextColor(cRedTxt).Wrap()
			})
		}
	})
}

const sampleShown = 6

func (a *App) startProjects(c *ui.Context) {
	cards := a.cards()
	var recent, samples []card
	for _, cd := range cards {
		if cd.Rec {
			recent = append(recent, cd)
		} else if len(samples) < sampleShown {
			samples = append(samples, cd)
		}
	}
	ui.Column(c).Padding(22, 24).Gap(14).Children(func() {
		if len(recent) > 0 {
			ui.Text(c, "最近").FontSize(13).Bold().TextColor(cBright)
			ui.Row(c).Wrap().Gap(14).Children(func() {
				for _, cd := range recent {
					a.projectCard(c, cd, 300, 168)
				}
			})
			ui.Box(c).Height(6)
		}
		if len(samples) > 0 {
			ui.Text(c, "示例").FontSize(13).Bold().TextColor(cMuted)
			ui.Row(c).Wrap().Gap(14).Children(func() {
				for _, cd := range samples {
					a.projectCard(c, cd, 220, 124)
				}
			})
		}
	})
	a.pumpThumbs(append(recent, samples...))
}

func (a *App) projectCard(c *ui.Context, cd card, w, h float32) {
	b := ui.ButtonBase(c.Key("card:" + cd.Path)).Width(w).Radius(6).Clip().Background(cPanel).FocusRing(false).Label("打开 " + cd.Title).Tooltip(cd.Note)
	b.Column()
	b.AlignItems(ui.Stretch)
	cur := a.doc != nil && a.doc.Path == cd.Path
	if b.Hovered() {
		b.Background(ui.Hex("#2a2b30"))
	}
	if b.Clicked() {
		a.Open(cd.Path)
	}
	b.Children(func() {
		th := ui.Box(c).Height(h).Background(cViewBg).Center()
		bm := a.thumbs[cd.Path]
		if bm != nil {
			th.Draw(func(p *ui.Painter, r ui.Rect) { p.Image(bm, r, ui.FillBox) })
		}
		th.Column().Gap(6)
		th.Children(func() {
			if msg := a.thumbErr[cd.Path]; bm == nil && msg != "" {
				icon(c, icCube, 22, ui.RGBA(255, 255, 255, 0.18))
				ui.Text(c, msg).FontSize(11).TextColor(cDim)
			}
		})
		ui.Row(c).Padding(8, 10).Gap(6).Children(func() {
			ui.Text(c, cd.Title).FontSize(13).TextColor(cBright).SingleLine().Ellipsis("…").Grow(1).MinWidth(0)
			if cur {
				ui.Box(c).Size(6, 6).Radius(3).Background(cBlue)
			}
		})
	})
}

func (a *App) mcpConfig() string {
	r := a.env.Root
	cfg := map[string]any{"command": filepath.Join(r, "local/agent.sh"), "args": []string{filepath.Join(r, "out/local"), "mcp", "--root", "<工作区绝对路径>"}}
	b, _ := json.MarshalIndent(map[string]any{"mcpServers": map[string]any{"tickstage": cfg}}, "", "  ")
	return string(b)
}

func (a *App) startConnect(c *ui.Context) {
	ui.Column(c).Padding(16, 20).Gap(10).MaxWidth(760).Children(func() {
		ui.Text(c, "外部 AI 接入").FontSize(16).Bold().TextColor(cBright)
		ui.Text(c, "客户端不内置 AI 对话。让外部 agent 直接编辑作品文件，或通过 Tickstage MCP 的 write_file / patch_json 修改项目；保存后这里的视口、大纲、属性和时间轴立即反映变化，你的相机、选中和播放头保持不变。").FontSize(12).TextColor(cText).Wrap()
		ui.Text(c, "MCP 服务器配置（来自仓库 README，路径已替换为本机仓库）：").FontSize(12).TextColor(cMuted)
		cfg := a.mcpConfig()
		ui.Box(c).Padding(10).Background(cField).Border(1, cEdge).Radius(3).Children(func() {
			ui.Text(c, cfg).Font(mono).FontSize(11).TextColor(cText).Wrap()
		})
		ui.Row(c).Gap(8).Children(func() {
			if flatBtn(c, "复制配置", true).Clicked() {
				c.WriteClipboard(cfg)
				a.notify("已复制 MCP 配置", false)
			}
		})
		ui.Text(c, "客户端判断「外部修改」的依据是文件内容变化：每次保存显示一次，不推测或模拟 AI 的中间过程。读到写了一半或无效的文件时保留上一版画面并指出位置，修好后自动恢复。").FontSize(11).TextColor(cDim).Wrap()
	})
}

func (a *App) startSettings(c *ui.Context) {
	ui.Column(c).Padding(16, 20).Gap(8).MaxWidth(760).Children(func() {
		ui.Text(c, "设置").FontSize(16).Bold().TextColor(cBright)
		roView(c, "仓库", a.env.Root)
		roView(c, "渲染器", a.env.ViewdBin)
		roView(c, "Node", a.env.Node)
		roView(c, "配置文件", a.env.Config)
		ui.Text(c, "受信目录（其中的 TS 脚本会被自动构建；仓库自身始终受信）").FontSize(12).TextColor(cMuted).Margin(8, 0, 0, 0)
		if len(a.env.Settings.TrustedRoots) == 0 {
			muted(c, "无")
		}
		for _, r := range a.env.Settings.TrustedRoots {
			monoTxt(c, r, cText)
		}
		if flatBtn(c, "清空最近项目", false).Clicked() {
			a.env.mu.Lock()
			a.env.Settings.Recent = nil
			a.env.mu.Unlock()
			a.env.save()
		}
	})
}

var nameRe = regexp.MustCompile(`^[a-zA-Z0-9][a-zA-Z0-9_.-]*$`)

func (a *App) createScene() {
	name := strings.TrimSpace(a.newName)
	if name == "" {
		name = "untitled-scene"
	}
	if !nameRe.MatchString(name) {
		a.notify("场景名只能用字母、数字、- _ .", true)
		return
	}
	go func() {
		paths, err := mygo.Dialog.Open(mygo.OpenDialogOptions{Parent: a.win, Title: "选择新场景的保存位置", Directory: true})
		if err != nil || len(paths) == 0 {
			return
		}
		p := filepath.Join(paths[0], name+".json")
		a.post(func() {
			if fileExists(p) {
				a.notify(p+" 已存在，没有覆盖", true)
				return
			}
			scene := map[string]any{
				"version": 1, "id": name, "seed": 1, "durationTicks": 100,
				"camera":      map[string]any{"eye": []float64{0, 4, 9}, "target": []float64{0, 1, 0}, "fov": 55},
				"environment": map[string]any{"sky": []float64{0.55, 0.7, 0.95}, "ground": []float64{0.3, 0.45, 0.25}},
				"blocks":      []any{map[string]any{"position": []float64{0, 0.5, 0}, "size": []float64{1, 1, 1}, "color": []float64{0.6, 0.6, 0.62}}},
				"emitters":    []any{},
				"displays":    []any{},
			}
			b, _ := json.MarshalIndent(scene, "", "  ")
			if err := writeAtomic(p, append(b, '\n')); err != nil {
				a.notify("创建失败："+err.Error(), true)
				return
			}
			a.logf("created %s", p)
			a.Open(p)
		})
	}()
}
