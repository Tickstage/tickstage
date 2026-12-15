package main

import (
	"fmt"
	"math"
	"strconv"
	"strings"

	"github.com/egoist/mygo/ui"
)

// 原型配色（Main.dc.html）。
var (
	cBg       = ui.Hex("#161719")
	cPanel    = ui.Hex("#232428")
	cBar      = ui.Hex("#1d1e21")
	cEdge     = ui.Hex("#0f1012")
	cLine     = ui.Hex("#111214")
	cRowLine  = ui.Hex("#1c1d20")
	cSec      = ui.Hex("#2b2c31")
	cHover    = ui.Hex("#3a3c42")
	cField    = ui.Hex("#18191c")
	cText     = ui.Hex("#d4d6db")
	cBright   = ui.Hex("#eceef1")
	cMuted    = ui.Hex("#a2a5ad")
	cDim      = ui.Hex("#8e929a")
	cSel      = ui.Hex("#2f4b74")
	cSelSoft  = ui.Hex("#2b3a52")
	cBlue     = ui.Hex("#4f8fe8")
	cAmber    = ui.Hex("#e0a040")
	cAmberTxt = ui.Hex("#e7bb6e")
	cGreen    = ui.Hex("#5cc79a")
	cGreenTxt = ui.Hex("#79d6ad")
	cRed      = ui.Hex("#e5534b")
	cRedTxt   = ui.Hex("#ffb3ae")
	cAxisX    = ui.Hex("#e5534b")
	cAxisY    = ui.Hex("#6cc04a")
	cAxisZ    = ui.Hex("#4f8fe8")
	cViewBg   = ui.Hex("#1b1f2e")
	cPrimary  = ui.Hex("#2f6fd0")
)

const mono = "Menlo"

func svg(body string) *ui.SVG {
	return ui.MustParseSVG([]byte(`<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">` + body + `</svg>`))
}

func svgFill(body string) *ui.SVG {
	return ui.MustParseSVG([]byte(`<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor">` + body + `</svg>`))
}

var (
	icLogo    = ui.MustParseSVG([]byte(`<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#e0a040" stroke-width="2.2"><path d="M4 7l8-4 8 4v10l-8 4-8-4z"/><path d="M4 7l8 4 8-4M12 11v10"/></svg>`))
	icSearch  = svg(`<circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/>`)
	icFolder  = svg(`<path d="M3 7h7l2 2h9v10H3z"/>`)
	icMesh    = svg(`<path d="M12 3l8 4.5v9L12 21l-8-4.5v-9z"/><path d="M12 12l8-4.5M12 12v9M12 12L4 7.5"/>`)
	icCube    = svg(`<path d="M12 3l8 4.5v9L12 21l-8-4.5v-9z"/>`)
	icSpark   = svgFill(`<circle cx="6" cy="7" r="2"/><circle cx="15" cy="5" r="1.5"/><circle cx="18" cy="14" r="2.5"/><circle cx="8" cy="17" r="1.5"/><circle cx="12" cy="11" r="1.5"/>`)
	icCam     = svg(`<rect x="3" y="7" width="13" height="10" rx="1"/><path d="M16 11l5-3v8l-5-3"/>`)
	icEnv     = svg(`<path d="M20 14A8 8 0 1 1 10 4a6 6 0 0 0 10 10z"/>`)
	icLayer   = svg(`<path d="M12 3l9 5-9 5-9-5z"/><path d="M3 13l9 5 9-5"/>`)
	icBlock   = svg(`<rect x="4" y="4" width="16" height="16" rx="1"/>`)
	icEye     = svg(`<path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="2.5"/>`)
	icDown    = svg(`<path d="M6 9l6 6 6-6"/>`)
	icRight   = svg(`<path d="M9 6l6 6-6 6"/>`)
	icZoom    = svg(`<circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4M8 11h6M11 8v6"/>`)
	icHand    = svg(`<path d="M7 11V6a1.5 1.5 0 0 1 3 0v4M10 10V4.5a1.5 1.5 0 0 1 3 0V10M13 10V5.5a1.5 1.5 0 0 1 3 0V11M16 11V8a1.5 1.5 0 0 1 3 0v6a7 7 0 0 1-7 7h-1a6 6 0 0 1-5-3l-2.5-4.5a1.5 1.5 0 0 1 2.5-1.5L7 14"/>`)
	icOrbit   = svg(`<path d="M21 12a9 9 0 1 1-3-6.7L21 8"/><path d="M21 3v5h-5"/>`)
	icFilter  = svg(`<path d="M3 5h18l-7 8v6l-4-2v-4z"/>`)
	icFirst   = svgFill(`<path d="M5 4h3v16H5zM20 4v16L9 12z"/>`)
	icPrevKey = svgFill(`<path d="M12 12l9-7v14zM3 12l9-7v14z"/>`)
	icPlay    = svgFill(`<path d="M7 4v16l13-8z"/>`)
	icPause   = svgFill(`<path d="M6 4h4v16H6zM14 4h4v16h-4z"/>`)
	icNextKey = svgFill(`<path d="M12 12L3 5v14zM21 12l-9-7v14z"/>`)
	icLast    = svgFill(`<path d="M16 4h3v16h-3zM4 4v16l11-8z"/>`)
	icScene   = svg(`<path d="M3 7h7l2 2h9v10H3z"/>`)
	icDiag    = svg(`<path d="M12 3l10 18H2z"/><path d="M12 10v5M12 18v.5"/>`)
	icFile    = svg(`<path d="M6 3h8l4 4v14H6z"/><path d="M14 3v4h4"/>`)
	icPlus    = svg(`<path d="M12 5v14M5 12h14"/>`)
	icOpen    = svg(`<path d="M3 7h7l2 2h9v10H3z"/><path d="M12 13h6M15 10l3 3-3 3"/>`)
	icPerson  = svg(`<rect x="8" y="3" width="8" height="7"/><path d="M7 21v-9h10v9"/>`)
	icLink    = svg(`<path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1"/><path d="M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"/>`)
	icGear    = svg(`<circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1L7 17M17 7l2.1-2.1"/>`)
	icBack    = svg(`<path d="M15 5l-7 7 7 7"/>`)
	icMore    = svgFill(`<circle cx="5" cy="12" r="1.8"/><circle cx="12" cy="12" r="1.8"/><circle cx="19" cy="12" r="1.8"/>`)
	icGrid    = svg(`<rect x="3" y="3" width="7" height="7"/><rect x="14" y="3" width="7" height="7"/><rect x="3" y="14" width="7" height="7"/><rect x="14" y="14" width="7" height="7"/>`)
)

func kindIcon(k ObjKind) (*ui.SVG, ui.Color) {
	switch k {
	case KScene, KNamespace, KFolder:
		return icFolder, cMuted
	case KGroup:
		return icMesh, ui.Hex("#8fa8f0")
	case KDisplay:
		return icCube, ui.Hex("#8e9bb8")
	case KEmitter:
		return icSpark, ui.Hex("#c79af0")
	case KBlock:
		return icBlock, ui.Hex("#9a9ea7")
	case KLayer:
		return icLayer, ui.Hex("#7fd6e8")
	case KCamera:
		return icCam, cMuted
	case KEnv:
		return icEnv, cMuted
	}
	return icCube, cMuted
}

func txt(c *ui.Context, s string) ui.Element {
	return ui.Text(c, s).FontSize(12).TextColor(cText).SingleLine()
}

func muted(c *ui.Context, s string) ui.Element {
	return ui.Text(c, s).FontSize(12).TextColor(cMuted).SingleLine()
}

func monoTxt(c *ui.Context, s string, col ui.Color) ui.Element {
	return ui.Text(c, s).Font(mono).FontSize(11).TextColor(col).SingleLine()
}

func icon(c *ui.Context, s *ui.SVG, size float32, col ui.Color) ui.Element {
	return ui.Icon(c, s).Size(size, size).TextColor(col)
}

// iconBtn：原型 .ib，24×22 的图标按钮。
func iconBtn(c *ui.Context, s *ui.SVG, label string, active bool) ui.Element {
	b := ui.ButtonBase(c).Size(24, 22).Radius(3).Center().Label(label).Tooltip(label)
	col := ui.Hex("#b9bcc3")
	if active {
		b.Background(cSel)
		col = ui.Hex("#ffffff")
	} else if b.Hovered() {
		b.Background(cHover)
	}
	b.Children(func() { icon(c, s, 12, col) })
	return b
}

// flatBtn：深色小按钮。
func flatBtn(c *ui.Context, label string, primary bool) ui.Element {
	b := ui.ButtonBase(c).Height(24).Padding(0, 10).Radius(3).Center().Border(1, cEdge)
	bg := ui.Hex("#33353b")
	if primary {
		bg = cPrimary
	}
	if b.Hovered() {
		bg = cHover
		if primary {
			bg = ui.Hex("#3a7be0")
		}
	}
	b.Background(bg)
	b.Children(func() {
		col := cText
		if primary {
			col = ui.Hex("#ffffff")
		}
		ui.Text(c, label).FontSize(12).TextColor(col).SingleLine()
	})
	return b
}

func tabLabel(c *ui.Context, label string, on bool) ui.Element {
	t := ui.Row(c).Height(26).Padding(0, 12).BorderEndWidth(1).BorderColor(cLine)
	if on {
		t.Background(cSec)
	}
	t.Children(func() {
		col := cMuted
		if on {
			col = cBright
		}
		ui.Text(c, label).FontSize(12).TextColor(col).SingleLine()
	})
	return t
}

// section：原型 .sec 的标题行，可点击折叠。
func section(c *ui.Context, title string, open *bool, right func()) {
	h := ui.ButtonBase(c).Height(24).Padding(0, 8).Gap(6).Background(cSec).BorderWidth(1, 0, 1, 0).BorderColor(cLine).FocusRing(false)
	if h.Clicked() {
		*open = !*open
	}
	h.Children(func() {
		ic := icRight
		if *open {
			ic = icDown
		}
		icon(c, ic, 9, cText)
		ui.Text(c, title).FontSize(12).Bold().TextColor(cBright).SingleLine()
		ui.Spacer(c)
		if right != nil {
			right()
		}
	})
}

func fmtNum(f float64) string {
	if math.Abs(f) >= 1000 || f == math.Trunc(f) {
		return strconv.FormatFloat(f, 'f', -1, 64)
	}
	s := strconv.FormatFloat(f, 'f', 3, 64)
	s = strings.TrimRight(strings.TrimRight(s, "0"), ".")
	if s == "-0" {
		s = "0"
	}
	return s
}

func fmtVec(v []float64) string {
	parts := make([]string, len(v))
	for i, x := range v {
		parts[i] = fmtNum(x)
	}
	return strings.Join(parts, ", ")
}

func toHex(rgb []float64) string {
	if len(rgb) < 3 {
		return "#000000"
	}
	cl := func(x float64) int { return int(math.Round(math.Max(0, math.Min(1, x)) * 255)) }
	return fmt.Sprintf("#%02x%02x%02x", cl(rgb[0]), cl(rgb[1]), cl(rgb[2]))
}

func rgbColor(rgb []float64) ui.Color {
	if len(rgb) < 3 {
		return cDim
	}
	return ui.Hex(toHex(rgb))
}

func parseHexColor(s string) ([]float64, bool) {
	s = strings.TrimPrefix(strings.TrimSpace(s), "#")
	if len(s) != 6 {
		return nil, false
	}
	v, err := strconv.ParseUint(s, 16, 32)
	if err != nil {
		return nil, false
	}
	r := func(x uint64) float64 { return math.Round(float64(x)/255*10000) / 10000 }
	return []float64{r(v >> 16 & 255), r(v >> 8 & 255), r(v & 255)}, true
}
