#!/usr/bin/env python3
"""Render the handbook diagrams in light and dark variants from one palette.

This is countersign's ``scripts/render_diagrams.py``, as its main at 5988288 has
it, with changes of zae-tunnel's own (ADR-0001-008, decision 8; #190, decision 34):

* It names the pack of AWS's icons to Mermaid by a URL with the pack's version,
  ``ICON_PACKS`` below. Mermaid fetches the pack when it renders, and draws each
  icon into the rendering, so the rendering refers to nothing outside itself.
* It writes the SHA-256 of a Mermaid source into each of its renderings, as a
  comment before the ``<svg>``. Two renderings of one source differ in a few
  numbers, so ``scripts/diagrams.test.mjs`` compares that hash with the source's,
  and never renders.
* It puts a flowchart's colours in the form a flowchart takes, a hex value, as in
  ``classDef zone fill:{zone-fill},stroke:{zone-stroke}``: the ``rgb()`` that a
  sequence's ``rect`` takes would split at its commas there.
* It checks every source and the theme before it renders any, so a stray colour
  never leaves some diagrams rendered and others not, and it takes the folder of
  the diagrams as ``--diagrams``, which its test uses.

Every colour comes from docs/assets/diagrams/palette.json.

* Hand-drawn diagrams (``*.svg`` with a ``palette:start``/``palette:end`` style
  block) are the light source. Outside that block they may use colours only
  through ``var(--token)``. This script rewrites the block from the tokens and
  writes ``<name>-dark.svg`` beside them.
* Mermaid diagrams (``*.mmd``) and their ``theme.json`` name colours as
  ``{token}``, for example ``rect {band-request}``, ``linkStyle 0
  stroke:{traffic}`` or ``"actorBkg": "{actor-fill}"``. The script resolves each
  reference once per mode and exports ``<name>.svg`` and ``<name>-dark.svg``.

Any other colour (hex, ``rgb()``/``hsl()``, a named colour) stops the script
with the file and value, so a diagram can't silently keep a light colour in
dark mode. The icons of AWS keep their own colours in both modes: they are drawn
from the pack, not from a source.

Run from the checkout root:

    python3 scripts/render-diagrams.py            # everything
    python3 scripts/render-diagrams.py --hand     # hand-drawn SVGs only
    python3 scripts/render-diagrams.py --mermaid  # Mermaid diagrams only

Mermaid export needs Node, a Chromium that Puppeteer can launch, and the network,
for Mermaid's command line and the pack of icons. Set PUPPETEER_EXECUTABLE_PATH
to use an existing browser.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MERMAID_CLI = "@mermaid-js/mermaid-cli@11.12.0"
# Each pack by the name a source gives it (`logos:aws-lambda`), and a URL with its version.
ICON_PACKS = {"logos": "https://unpkg.com/@iconify-json/logos@1.2.20/icons.json"}
BLOCK = re.compile(r"/\* palette:start \*/.*?/\* palette:end \*/", re.S)
TOKEN = re.compile(r"\{([a-z][a-z0-9-]*)\}")
VIEWBOX = re.compile(r'viewBox="([-\d.]+) ([-\d.]+) ([\d.]+) ([\d.]+)"')

# Colour literals that must not appear outside the palette.
LITERAL = re.compile(r"#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\s*\(", re.I)
# Colour-bearing properties, as SVG attributes (fill="…"), CSS (fill: …) or a
# flowchart's styles (fill:…,stroke:…), whose value ends at a comma or the line's end.
PAINT = re.compile(
    r"""(?<![\w-])(fill|stroke|stop-color|flood-color|lighting-color|color|background(?:-color)?)"""
    r"""\s*(?:=\s*["']|:\s*)(\{[a-z][a-z0-9-]*\}|[^;,"'}\n]+)""",
    re.I,
)
# Values a paint property may hold without naming a colour.
NEUTRAL = {"none", "transparent", "currentcolor", "inherit", "context-fill", "context-stroke"}
MODES = (("light", ""), ("dark", "-dark"))


def load_palette(diagrams: Path) -> tuple[str, dict[str, dict[str, str]]]:
    data = json.loads((diagrams / "palette.json").read_text())
    tokens = {name: {m: v.lower() for m, v in modes.items()} for name, modes in data["tokens"].items()}
    for name, modes in tokens.items():
        for mode in ("light", "dark"):
            if not re.fullmatch(r"#[0-9a-f]{6}", modes.get(mode, "")):
                sys.exit(f"palette.json: token {name!r} needs a six-digit hex {mode} value")
    return data["font"], tokens


def stray_colours(text: str, allowed_value) -> list[str]:
    """Return every colour in `text` that does not go through the palette."""
    found = [m.group(0) for m in LITERAL.finditer(text)]
    for prop, value in PAINT.findall(text):
        value = value.strip()
        if value.lower() not in NEUTRAL and not allowed_value(value):
            found.append(f"{prop}: {value}")
    return found


def require_palette(text: str, where: str, allowed_value) -> None:
    stray = stray_colours(text, allowed_value)
    if stray:
        sys.exit(f"{where}: colours must come from palette.json, found: {', '.join(sorted(set(stray)))}")


def palette_block(font: str, tokens: dict, mode: str) -> str:
    props = ";".join(f"--{name}:{t[mode]}" for name, t in tokens.items())
    return f"/* palette:start */ svg{{{props};--font:{font}}} /* palette:end */"


def render_hand(diagrams: Path, font: str, tokens: dict) -> None:
    def via_var(value: str) -> bool:
        return value.startswith(("var(--", "url(#"))

    for src in sorted(diagrams.glob("*.svg")):
        text = src.read_text()
        if src.stem.endswith("-dark") or "palette:start" not in text:
            continue
        require_palette(BLOCK.sub("", text), src.name, via_var)
        # A function, not a template string, so palette values are inserted literally.
        light = BLOCK.sub(lambda _: palette_block(font, tokens, "light"), text)
        dark = BLOCK.sub(lambda _: palette_block(font, tokens, "dark"), text)
        src.write_text(light)
        src.with_name(f"{src.stem}-dark.svg").write_text(dark)
        print(f"hand     {src.name} -> {src.stem}-dark.svg")


def resolve(text: str, tokens: dict, mode: str, where: str, rgb: bool = False) -> str:
    """Replace each {token} with its colour for `mode`."""

    def colour(m: re.Match) -> str:
        name = m.group(1)
        if name not in tokens:
            sys.exit(f"{where}: unknown palette token {{{name}}}")
        value = tokens[name][mode]
        if rgb:  # Mermaid's `rect` statement takes rgb(), not hex.
            return "rgb(%d,%d,%d)" % tuple(int(value[i : i + 2], 16) for i in (1, 3, 5))
        return value

    return TOKEN.sub(colour, text)


def is_token(value: str) -> bool:
    return TOKEN.fullmatch(value) is not None


def kind(source: str) -> str:
    """The diagram's type, as its first statement names it: `flowchart`, `sequenceDiagram`, …"""
    for line in source.splitlines():
        line = line.strip()
        if line and not line.startswith("%%"):
            return line.split()[0]
    return ""


def fix_size(svg: str) -> str:
    """Give Mermaid output an intrinsic size so it is never stretched past 1:1."""
    m = VIEWBOX.search(svg)
    if not m:
        return svg
    width, height = (round(float(v)) for v in m.group(3, 4))
    head, rest = svg.split(">", 1)
    head = re.sub(r'\s(?:width|height)="[^"]*"', "", head)
    head = re.sub(r"max-width:\s*[\d.]+px;?\s*", "", head)
    head += f' width="{width}" height="{height}"'
    return head + ">" + rest


def stamp(svg: str, name: str, digest: str) -> str:
    """Write the source's hash into the rendering, before its `<svg>`."""
    at = svg.index("<svg")
    note = (
        f"<!-- Rendered by scripts/render-diagrams.py from {name}.mmd, sha256:{digest}. "
        "Edit the source and render again. -->\n"
    )
    return svg[:at] + note + svg[at:]


def mmdc(name: str, source: str, theme: dict, out: Path, background: str, puppeteer: Path | None) -> None:
    with tempfile.TemporaryDirectory() as tmp:
        cfg = Path(tmp) / "theme.json"
        cfg.write_text(json.dumps(theme))
        mmd = Path(tmp) / f"{name}.mmd"
        mmd.write_text(source)
        packs = ",".join(f"{pack}#{url}" for pack, url in ICON_PACKS.items())
        cmd = ["npx", "--yes", f"--package={MERMAID_CLI}", "mmdc", "-i", str(mmd), "-o", str(out),
               "-c", str(cfg), "-I", name, "-b", background, "-q", "--iconPacksNamesAndUrls", packs]
        if puppeteer:
            cmd += ["-p", str(puppeteer)]
        subprocess.run(cmd, check=True)
    out.write_text(fix_size(out.read_text()))


def mermaid_theme(diagrams: Path, font: str, tokens: dict, mode: str) -> dict:
    path = diagrams / "theme.json"
    raw = path.read_text()
    require_palette(raw, path.name, is_token)
    theme = json.loads(raw)
    for key, value in theme["themeVariables"].items():
        if key not in ("fontFamily", "fontSize") and not is_token(str(value)):
            sys.exit(f"{path.name}: themeVariables.{key} must name a palette token, not {value!r}")
    theme = json.loads(resolve(raw, tokens, mode, path.name))
    theme["themeVariables"]["fontFamily"] = font
    # Mermaid measures text with the top-level font, which overrides per-diagram
    # settings, so it must match the drawn font or labels overflow their boxes.
    theme["fontFamily"] = font
    return theme


def mermaid_sources(diagrams: Path, tokens: dict) -> list[tuple[Path, dict[str, str]]]:
    """Each source with its text resolved for each mode, all checked before any renders."""
    resolved = []
    for src in sorted(diagrams.glob("*.mmd")):
        source = src.read_text()
        require_palette(source, src.name, is_token)
        for statement in re.findall(r"^\s*rect\s+(\S.*?)\s*$", source, re.M):
            if not is_token(statement):
                sys.exit(f"{src.name}: `rect {statement}` must name a palette token, e.g. rect {{band-request}}")
        rgb = kind(source) == "sequenceDiagram"
        resolved.append((src, {mode: resolve(source, tokens, mode, src.name, rgb=rgb) for mode, _ in MODES}))
    return resolved


def render_mermaid(diagrams: Path, font: str, tokens: dict) -> None:
    themes = {mode: mermaid_theme(diagrams, font, tokens, mode) for mode, _ in MODES}
    sources = mermaid_sources(diagrams, tokens)
    puppeteer = None
    exe = os.environ.get("PUPPETEER_EXECUTABLE_PATH")
    with tempfile.TemporaryDirectory() as tmp:
        if exe:
            puppeteer = Path(tmp) / "puppeteer.json"
            puppeteer.write_text(json.dumps({"executablePath": exe, "args": ["--no-sandbox"]}))
        for src, resolved in sources:
            digest = hashlib.sha256(src.read_bytes()).hexdigest()
            for mode, suffix in MODES:
                out = src.with_name(f"{src.stem}{suffix}.svg")
                mmdc(src.stem, resolved[mode], themes[mode], out, tokens["bg"][mode], puppeteer)
                out.write_text(stamp(out.read_text(), src.stem, digest))
            print(f"mermaid  {src.name} -> {src.stem}.svg, {src.stem}-dark.svg")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    only = parser.add_mutually_exclusive_group()
    only.add_argument("--hand", action="store_true", help="only hand-drawn SVGs")
    only.add_argument("--mermaid", action="store_true", help="only Mermaid diagrams")
    parser.add_argument("--diagrams", type=Path, default=ROOT / "docs" / "assets" / "diagrams",
                        help="the folder of the diagrams, palette.json and theme.json")
    args = parser.parse_args()
    font, tokens = load_palette(args.diagrams)
    if not args.mermaid:
        render_hand(args.diagrams, font, tokens)
    if not args.hand:
        render_mermaid(args.diagrams, font, tokens)


if __name__ == "__main__":
    main()
