"""Draws the candidates for zae-tunnel's mark, favicon and wordmark (#203).

They follow the design language of zae-tunnel's siblings, zae-limiter and countersign:
the mark is a few plain rectangles in one colour, black on a light page and white on
the purple header or a dark page; the favicon is that mark in white on a purple square
with rounded corners; and the wordmark is the mark, a purple rule (white on a dark
page) and the name in the system's sans-serif at weight 600, laid out as countersign's
wordmark is (its docs/assets/wordmark.svg). The only colour is the purple, #2b0548.

Each candidate gets, in its own folder: `mark.svg` (white, for the header),
`favicon.svg`, `wordmark.svg` (for a light page) and `wordmark-dark.svg` (for a dark
one). Once the owner picks one, its four files are copied to docs/assets/brand/ and
this folder is removed.

    python3 docs/assets/brand/candidates/draw.py
"""

from pathlib import Path

HERE = Path(__file__).parent

PURPLE = "#2b0548"
BLACK = "#000000"
WHITE = "#ffffff"
FONT = "system-ui, -apple-system, Segoe UI, Roboto, Helvetica, Arial, sans-serif"

# The marks, each a list of rectangles (x, y, width, height) on a 32 by 32 grid, as
# countersign's is. Its bars are 18 by 6 with a gap of 4; zae-limiter's are upright.
CANDIDATES = {
    "a": (
        "Passage",
        # Two equal bars, one above the other: the walls of a passage, and the way
        # through between them. countersign's bars, set level rather than offset.
        [(3, 8, 26, 6), (3, 18, 26, 6)],
    ),
    "b": (
        "Portal",
        # zae-limiter's two upright bars, joined across the top: a tunnel's mouth.
        [(7, 6, 18, 6), (7, 12, 6, 14), (19, 12, 6, 14)],
    ),
    "c": (
        "Step",
        # countersign's two offset bars, joined: one end reaches the other.
        [(3, 6, 18, 6), (15, 12, 6, 8), (11, 20, 18, 6)],
    ),
}


def rects(boxes, colour, transform=""):
    inner = "".join(f'<rect x="{x}" y="{y}" width="{w}" height="{h}"/>' for x, y, w, h in boxes)
    move = f' transform="{transform}"' if transform else ""
    return f'<g fill="{colour}"{move}>{inner}</g>'


def svg(width, height, body):
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" '
        f'width="{width}" height="{height}" role="img" aria-labelledby="title">\n'
        f'  <title id="title">zae-tunnel</title>\n  {body}\n</svg>\n'
    )


def wordmark(boxes, ink, rule):
    """countersign's wordmark, with this mark and this name."""
    return svg(
        640,
        140,
        rects(boxes, ink, "translate(9 14) scale(3.5)")
        + "\n  "
        + f'<rect x="142" y="28" width="5" height="84" fill="{rule}"/>\n  '
        + f'<text x="173" y="93" fill="{ink}" font-family="{FONT}" font-size="69" '
        + 'font-weight="600">zae-tunnel</text>',
    )


def main():
    for letter, (name, boxes) in CANDIDATES.items():
        folder = HERE / letter
        folder.mkdir(exist_ok=True)
        (folder / "mark.svg").write_text(svg(32, 32, rects(boxes, WHITE)))
        (folder / "favicon.svg").write_text(
            svg(32, 32, f'<rect width="32" height="32" rx="6" fill="{PURPLE}"/>\n  ' + rects(boxes, WHITE))
        )
        (folder / "wordmark.svg").write_text(wordmark(boxes, BLACK, PURPLE))
        (folder / "wordmark-dark.svg").write_text(wordmark(boxes, WHITE, WHITE))
        print(f"{letter}: {name}")


if __name__ == "__main__":
    main()
