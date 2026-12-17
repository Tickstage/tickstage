//go:build !spike

package main

import (
	"fmt"
	"log"
	"math"
	"os"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/egoist/mygo"
	"github.com/egoist/mygo/ui"
)

func main() {
	// Do not pass local sound bindings to the SDK, renderer or export tools.
	_ = os.Unsetenv("STUDIO_AUDIO_ASSETS_ROOT")
	_ = os.Unsetenv("STUDIO_AUDIO_ASSET_INDEX")
	env, err := NewEnv()
	if err != nil {
		log.Fatal(err)
	}
	a := NewApp(env)
	var once sync.Once
	cleanup := func() {
		once.Do(func() {
			a.env.stopResources()
			a.Close()
			env.Cleanup()
		})
	}
	// Cocoa 退出时 Run 未必返回，清理放在 OnQuit 里。
	mygo.App.OnQuit(cleanup)
	defer cleanup()
	mygo.App.WhenReady(func() {
		w, h := windowSize()
		a.win = mygo.NewWindow(mygo.WindowOptions{
			Title:     "Tickstage",
			Width:     w,
			Height:    h,
			MinWidth:  720,
			MinHeight: 460,
			Content:   ui.View(a.root),
		})
		// 把作品、项目文件夹或回放拖进窗口即可打开。
		a.win.OnFileDrop(func(e *mygo.FileDropEvent) {
			if len(e.Paths) > 0 {
				p := e.Paths[0]
				a.post(func() { a.Open(p) })
			}
		})
		a.qa = startQA(a)
		if path, o, err := parseLaunch(os.Args[1:]); err != nil {
			a.notify(err.Error(), true)
		} else if path != "" {
			a.OpenWith(path, o)
		}
	})
	if err := mygo.App.Run(); err != nil {
		log.Fatal(err)
	}
}

func (a *App) root(c *ui.Context) {
	t := *c.Theme()
	c.SetTheme(&t)
	a.syncWindow()
	// 首页、观看、其它工作区及交付预览都不再使用战斗画面。
	if a.cb.preview != nil && (a.ws != WsCombat || a.page != 1 || a.viewer != nil || a.stage != nil || a.doc != nil && !a.detail) {
		a.clearCombatPreview()
		a.cb.lastNow, a.cb.scrub = time.Time{}, false
	}
	rootBox := ui.Box(c).Fill()
	if b := rootBox.Bounds(); b.W > 0 {
		a.winW = b.W // 上一帧的窗口宽度：窄窗口时收窄编辑侧栏
	}
	rootBox.Children(func() {
		switch {
		case a.stage != nil:
			a.stage.view(c)
		case a.viewer != nil:
			a.viewer.watchView(c)
		case a.page == 1 && a.doc != nil && !a.detail:
			a.watchView(c)
		case a.page == 1 && (a.doc != nil || !a.ws.needsDoc()):
			a.editorView(c)
		default:
			a.startView(c)
		}
		if a.preparing {
			ui.Row(c).Absolute().Right(14).Top(52).Radius(14).Background(cPanel).Padding(6, 12).PassThrough().Children(func() {
				ui.Text(c, "正在准备游戏资源…").FontSize(12).TextColor(cText)
			})
		}
		a.toastView(c)
		a.confirmView(c)
	})
}

func (a *App) toastView(c *ui.Context) {
	t := a.toast
	if t == nil {
		return
	}
	life := 4 * time.Second
	if t.Error {
		life = 7 * time.Second
	}
	left := life - time.Since(t.At)
	if left <= 0 {
		a.toast = nil
		return
	}
	c.After(left)
	border := ui.Hex("#3a3c42")
	col := cText
	if t.Error {
		border, col = cRed, cRedTxt
	}
	ui.Row(c).Absolute().Top(52).Right(16).MaxWidth(440).Padding(8, 12).Gap(8).Radius(4).Background(ui.Hex("#26272b")).Border(1, border).Children(func() {
		ui.Text(c, t.Text).FontSize(12).TextColor(col).Wrap()
		b := ui.ButtonBase(c).Size(16, 16).Center().Label("关闭")
		if b.Clicked() {
			a.toast = nil
		}
		b.Children(func() { ui.Text(c, "×").FontSize(13).TextColor(cMuted) })
	})
}

// parseLaunch：tickstage-desktop <作品> [--variant 名] [--shot 名] [--effect 特效] [--tick N]
// 作品可以是场景 .json、数据项目目录、.ts 脚本、studio.replay 回放或交付包目录。
func parseLaunch(args []string) (string, OpenOpts, error) {
	var o OpenOpts
	path := ""
	for i := 0; i < len(args); i++ {
		arg := args[i]
		key, val, inline := strings.Cut(arg, "=")
		if !strings.HasPrefix(key, "--") {
			if path == "" {
				path = arg
			}
			continue
		}
		if !inline {
			if i+1 >= len(args) {
				return "", o, fmt.Errorf("启动参数 %s 缺少取值", key)
			}
			i++
			val = args[i]
		}
		switch key {
		case "--revision":
			o.Revision = val
		case "--fx", "--model", "--encounter":
			if o.Subject.Kind != "" || val == "" {
				return "", o, fmt.Errorf("请选择一个预览对象")
			}
			o.Subject.Kind, o.Subject.ID = key[2:], val
		case "--clip":
			o.Subject.Take = val
		case "--effect":
			o.Effect = val
		case "--variant":
			o.Variant = val
		case "--shot":
			o.Shot = val
		case "--tick":
			t, err := strconv.ParseFloat(val, 64)
			if err != nil || math.IsNaN(t) || math.IsInf(t, 0) {
				return "", o, fmt.Errorf("--tick 需要数字：%s", val)
			}
			o.Tick, o.HasTick = t, true
		default:
			return "", o, fmt.Errorf("不认识的启动参数 %s", key)
		}
	}
	if o.Subject.Take != "" && o.Subject.Kind != "model" {
		return "", o, fmt.Errorf("--clip 需要 --model")
	}
	return path, o, nil
}

// windowSize：TICKSTAGE_WINDOW=宽x高 可指定初始窗口（验收小窗口用）。
func windowSize() (int, int) {
	if v := os.Getenv("TICKSTAGE_WINDOW"); v != "" {
		ws, hs, ok := strings.Cut(v, "x")
		w, e1 := strconv.Atoi(ws)
		h, e2 := strconv.Atoi(hs)
		if ok && e1 == nil && e2 == nil && w >= 480 && h >= 360 {
			return w, h
		}
	}
	return 1440, 900
}

// syncWindow：窗口标题用作品名；有未保存修改时标出（macOS 关闭按钮上的圆点）。
func (a *App) syncWindow() {
	if a.win == nil {
		return
	}
	title := "Tickstage"
	if a.page == 1 && a.doc != nil {
		title = a.displayTitle() + " — Tickstage"
	}
	if a.viewer != nil {
		title = a.viewer.displayTitle() + " — Tickstage"
	}
	if a.stage != nil {
		title = a.stage.title() + " — Tickstage"
	}
	edited := len(a.edits) > 0
	if title != a.winTitle {
		a.winTitle = title
		a.win.SetTitle(title)
	}
	if edited != a.winEdited {
		a.winEdited = edited
		a.win.SetDocumentEdited(edited)
	}
}
