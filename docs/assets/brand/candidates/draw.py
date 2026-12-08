"""Draws the candidates for zae-tunnel's mark, favicon and wordmark (#203).

Each candidate gets, in its own folder: `mark.svg` (white, for the site's header, which
is countersign's purple in both themes), `favicon.svg`, `wordmark.svg` (for a light
page) and `wordmark-dark.svg` (for a dark one). The colours are countersign's, from
docs/stylesheets/handbook.css and docs/assets/diagrams/palette.json, unchanged. The
wordmark's letters are paths drawn here on a grid, so no font is needed to show them.

This file goes with the candidates: once the owner picks one, its four files are copied
to docs/assets/brand/ and this folder is removed.

    python3 docs/assets/brand/candidates/draw.py
"""

from pathlib import Path

HERE = Path(__file__).parent

# Countersign's colours (handbook.css, palette.json).
PRIMARY = "#2b0548"  # --md-primary-fg-color, the header in both themes
ACCENT_LIGHT = "#224805"  # --md-accent-fg-color
ACCENT_DARK = "#a1ca7c"  # --md-accent-fg-color on slate
LINK_DARK = "#c49bdf"  # --md-typeset-a-color on slate
TEXT_LIGHT = "#251c2b"  # palette text, light
TEXT_DARK = "#ece6f1"  # palette text, dark
WHITE = "#ffffff"

THEMES = {
    # role: (light page, dark page, header or favicon on PRIMARY)
    "ink": (PRIMARY, TEXT_DARK, WHITE),
    "accent": (ACCENT_LIGHT, ACCENT_DARK, ACCENT_DARK),
    "rule": (PRIMARY, LINK_DARK, WHITE),
    "text": (TEXT_LIGHT, TEXT_DARK, WHITE),
}
LIGHT, DARK, ON_PRIMARY = 0, 1, 2

# The letters, on a grid whose x-height is 40, with strokes 9 wide. Each is its advance
# and its parts: ("stroke", path) is drawn along a centre line with flat ends, and
# ("fill", path) is filled. The baseline is y = 0 and y grows downwards, as in SVG.
GLYPHS = {
    "z": (
        32,
        [
            (
                "fill",
                "M1 -40H31V-31L12.6 -9H31V0H1V-9L19.4 -31H1Z",
            )
        ],
    ),
    "a": (
        40,
        [
            ("stroke", "M4.5 -20A15.5 15.5 0 1 0 35.5 -20A15.5 15.5 0 1 0 4.5 -20Z"),
            ("stroke", "M35.5 -40V0"),
        ],
    ),
    "e": (
        40,
        [
            ("stroke", "M4.5 -20H35.5"),
            ("stroke", "M35.5 -20A15.5 15.5 0 1 0 30.96 -9.04"),
        ],
    ),
    "-": (16, [("stroke", "M0 -19H16")]),
    "t": (22, [("stroke", "M8.5 -54V0"), ("stroke", "M0 -35.5H22")]),
    "u": (
        34,
        [
            ("stroke", "M4.5 -40V-17A12.5 12.5 0 0 0 29.5 -17"),
            ("stroke", "M29.5 -40V0"),
        ],
    ),
    "n": (
        34,
        [
            ("stroke", "M4.5 0V-40"),
            ("stroke", "M4.5 -23A12.5 12.5 0 0 1 29.5 -23V0"),
        ],
    ),
    "l": (9, [("stroke", "M4.5 -58V0")]),
}
STROKE = 9
GAP = 7  # between two letters' boxes


def letters(text, x, baseline, scale, colour):
    """The letters of `text` from `x` on `baseline`, and the x where they end."""
    parts = []
    at = 0.0
    for index, char in enumerate(text):
        advance, shapes = GLYPHS[char]
        for kind, path in shapes:
            if kind == "fill":
                parts.append(f'<path transform="translate({at:g} 0)" d="{path}"/>')
            else:
                parts.append(
                    f'<path transform="translate({at:g} 0)" d="{path}" fill="none" '
                    f'stroke="{colour}" stroke-width="{STROKE}"/>'
                )
        at += advance + (GAP if index < len(text) - 1 else 0)
    group = (
        f'<g fill="{colour}" transform="translate({x:g} {baseline:g}) scale({scale:g})">'
        + "".join(parts)
        + "</g>"
    )
    return group, x + at * scale


# The marks, each drawn on a 32 by 32 grid by a function of its colours.
def portal(ink, accent):
    """A tunnel's mouth, with the port it leads to inside."""
    return (
        f'<path d="M8 27V16A8 8 0 0 1 24 16V27" fill="none" stroke="{ink}" stroke-width="6"/>'
        f'<rect x="13" y="20" width="6" height="7" fill="{accent}"/>'
    )


def linked(ink, accent):
    """Countersign's two bars, joined by a passage: one end reaches the other."""
    return (
        f'<g fill="{ink}"><rect x="3" y="6" width="18" height="6"/>'
        f'<rect x="11" y="20" width="18" height="6"/></g>'
        f'<rect x="14" y="12" width="4" height="8" fill="{accent}"/>'
    )


def under(ink, accent):
    """A way that goes under a wall and up the other side: no port is opened in it."""
    return (
        f'<rect x="13" y="2" width="6" height="16" fill="{accent}"/>'
        f'<path d="M7 5V18A9 9 0 0 0 25 18V5" fill="none" stroke="{ink}" stroke-width="6"/>'
    )


def route(ink, accent):
    """A route in the shape of a z, from one end to the other."""
    return (
        f'<path d="M7 8H24L8 24H25" fill="none" stroke="{ink}" stroke-width="5" '
        f'stroke-linejoin="round"/>'
        f'<circle cx="7" cy="8" r="4.5" fill="{accent}"/>'
        f'<circle cx="25" cy="24" r="4.5" fill="{accent}"/>'
    )


CANDIDATES = {
    "a": ("Portal", portal, "rule"),
    "b": ("Linked bars", linked, "rule"),
    "c": ("Under the wall", under, "rule"),
    "d": ("Route", route, None),
}


def svg(width, height, title, body):
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width:g} {height:g}" '
        f'width="{width:g}" height="{height:g}" role="img" aria-labelledby="title">\n'
        f'  <title id="title">{title}</title>\n  {body}\n</svg>\n'
    )


def colours(theme):
    return THEMES["ink"][theme], THEMES["accent"][theme]


def wordmark(draw, rule, theme):
    """The mark, a rule and the name, laid out as countersign's wordmark is."""
    ink, accent = colours(theme)
    text = THEMES["text"][theme]
    if rule is None:
        # The mark stands for the name's z, at the letters' size.
        # Its bars, 5.5 to 26.5 on its grid, span the letters' x-height, 44 high.
        mark = f'<g transform="translate(8 36.45) scale(2.1)">{draw(ink, accent)}</g>'
        name, end = letters("ae-tunnel", 77, 92, 1.1, text)
        return end + 20, mark + name
    mark = f'<g transform="translate(9 14) scale(3.5)">{draw(ink, accent)}</g>'
    bar = f'<rect x="142" y="28" width="5" height="84" fill="{THEMES[rule][theme]}"/>'
    name, end = letters("zae-tunnel", 173, 92, 1.1, text)
    return end + 20, mark + bar + name


def main():
    for letter, (name, draw, rule) in CANDIDATES.items():
        folder = HERE / letter
        folder.mkdir(exist_ok=True)
        title = "zae-tunnel"
        white, accent = THEMES["ink"][ON_PRIMARY], THEMES["accent"][ON_PRIMARY]
        (folder / "mark.svg").write_text(svg(32, 32, title, draw(white, accent)))
        (folder / "favicon.svg").write_text(
            svg(
                32,
                32,
                title,
                f'<rect width="32" height="32" rx="6" fill="{PRIMARY}"/>'
                + draw(white, accent),
            )
        )
        for theme, file in ((LIGHT, "wordmark.svg"), (DARK, "wordmark-dark.svg")):
            width, body = wordmark(draw, rule, theme)
            (folder / file).write_text(svg(round(width), 140, title, body))
        print(f"{letter}: {name}")


if __name__ == "__main__":
    main()
