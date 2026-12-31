"""The scoreboard ("el contador") shared by v44 and v49, centred on x=960, y=470.
  from counter import counter, counter_css, COUNTER_JS      (sys.path: tools/)
  html += counter(scene_id, 3, "visitas")      css += counter_css(scene_id)      paste COUNTER_JS once, before using it:
    counterSet(id, "100")                             initial state (spaces are dark windows: " 82")
    counterSpin(tl, id, "100", " 82", at, dur, turns, "#ffb3c7")   reels roll and stop left to right; ends exactly at at+dur
Parts: <id>-counter (whole; animate this), -counter-win0..n (window), -counter-reel0..n (digits), -counter-off (black cover: opacity 0→.8
to switch the board off), -counter-lamp0..1 (lamps), -counter-label."""
WIN_W, WIN_H, GAP, PAD = 240, 360, 20, 44


def counter(s, digits=3, label="visitas"):
    width = digits * WIN_W + (digits - 1) * GAP + 2 * PAD
    height = WIN_H + 2 * PAD
    cells = "".join(f"<i>{c}</i>" for c in ["&nbsp;", *"0123456789" * 3])
    windows = "".join(f'<div class="{s}-counter-win" id="{s}-counter-win{i}" style="left:{PAD + i * (WIN_W + GAP)}px">'
                      f'<div class="{s}-counter-reel" id="{s}-counter-reel{i}">{cells}</div><b></b></div>' for i in range(digits))
    lamps = "".join(f'<div class="{s}-counter-lamp" id="{s}-counter-lamp{i}" style="{side}:14px"></div>' for i, side in enumerate(("left", "right")))
    return (f'<div id="{s}-counter" style="position:absolute;left:{960 - width // 2}px;top:{470 - height // 2}px;width:{width}px;height:{height}px">'
            f'<div class="{s}-counter-panel">{lamps}</div>{windows}<div class="{s}-counter-cover" id="{s}-counter-off"></div>'
            f'<div class="{s}-counter-label" id="{s}-counter-label">{label}</div></div>')


def counter_css(s):
    c = f".{s}-counter"
    return f"""
{c}-panel {{ position: absolute; inset: 0; box-sizing: border-box; background: linear-gradient(180deg, #24304f 0, #151d36 14px, #0d1326 100%); border: 3px solid #24304f; }}
{c}-lamp {{ position: absolute; top: 14px; width: 14px; height: 14px; background: #e8edf7; }}
{c}-win {{ position: absolute; top: {PAD}px; width: {WIN_W}px; height: {WIN_H}px; box-sizing: border-box; overflow: hidden; background: #070b18; border: 3px solid #24304f; }}
{c}-win b {{ position: absolute; inset: 0; background: linear-gradient(180deg, rgba(7,11,24,.85) 0, rgba(7,11,24,0) 15%, rgba(7,11,24,0) 85%, rgba(7,11,24,.85) 100%); }}
{c}-reel {{ position: absolute; left: 0; top: -3px; width: {WIN_W - 6}px; color: #e8edf7; }}
{c}-reel i {{ display: block; height: {WIN_H}px; line-height: {WIN_H}px; text-align: center; font-family: "Anton"; font-style: normal; font-size: 300px; }}
{c}-cover {{ position: absolute; inset: 0; background: #070b18; opacity: 0; }}
{c}-label {{ position: absolute; left: 0; right: 0; top: {WIN_H + 2 * PAD + 14}px; text-align: center; font-family: "Poppins", sans-serif; font-weight: 600; font-size: 40px; line-height: 52px; color: #8b97b5; }}
"""


COUNTER_JS = """
  // reel cells: blank, then 0-9 three times
  function counterY(ch, turn) { return ch === " " ? 0 : -%d * (1 + Number(ch) + 10 * turn); }
  function counterSet(id, text) {
    text.split("").forEach(function (ch, i) { gsap.set("#" + id + "-counter-reel" + i, { y: counterY(ch, 0) }); });
  }
  function counterSpin(tl, id, from, to, at, dur, turns, color) {
    var n = to.length;
    to.split("").forEach(function (ch, i) {
      var reel = "#" + id + "-counter-reel" + i, d = dur * (.6 + .4 * (i + 1) / n);
      if (ch === from[i] && !turns) return;
      // a digit rolls forward; a blank target rolls back to the empty cell
      tl.fromTo(reel, { y: counterY(from[i], 0) }, { y: counterY(ch, turns), duration: d, ease: "power3.inOut", immediateRender: false }, at);
      if (color) tl.to(reel, { color: color, duration: d * .4, ease: "none" }, at + d * .5);
    });
  }
""" % WIN_H
