#!/usr/bin/env python3
"""Draws the Flakyfy pulse: app/Assets/flakyfy_logo.svg and flakyfy_logo.png (needs pycairo)."""
import cairo

S = 1024
COLOUR = "#22C3A6"
WIDTH = 70
# One smooth wave, absolute "M x y" then cubic "C x1 y1 x2 y2 x y" segments.
PATH = (
    "M110 512 C156 458.6666666666667 178 458.6666666666667 224 512 C270 672.0 292 672.0 338 512 "
    "C384 192.0 406 192.0 452 512 C498 912.0 520 912.0 566 512 C612 192.0 634 192.0 680 512 "
    "C726 672.0 748 672.0 794 512 C840 458.6666666666667 862 458.6666666666667 908 512"
)


def draw(ctx):
    n = [float(v) for v in PATH.replace("M", " ").replace("C", " ").split()]
    ctx.move_to(*n[:2])
    for i in range(2, len(n), 6):
        ctx.curve_to(*n[i : i + 6])
    ctx.set_source_rgb(*(int(COLOUR[i : i + 2], 16) / 255 for i in (1, 3, 5)))
    ctx.set_line_width(WIDTH)
    ctx.set_line_cap(cairo.LINE_CAP_ROUND)
    ctx.set_line_join(cairo.LINE_JOIN_ROUND)
    ctx.stroke()


out = "app/Assets/flakyfy_logo"
# Cairo's SVG is bloated; the same path as plain SVG is the clean file.
with open(out + ".svg", "w") as f:
    f.write(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {S} {S}" width="{S}" height="{S}">'
        f'<path d="{PATH}" fill="none" stroke="{COLOUR}" stroke-width="{WIDTH}" '
        'stroke-linecap="round" stroke-linejoin="round"/></svg>\n'
    )
png = cairo.ImageSurface(cairo.FORMAT_ARGB32, S, S)
draw(cairo.Context(png))
png.write_to_png(out + ".png")
