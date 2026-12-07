"""MkDocs hooks of the handbook, named by `hooks:` in mkdocs.yml.

A relative link from a page into a file that `exclude_docs` leaves out of the site (the
ADRs, the notes for agents, the research notes) leads nowhere on the site, so a page
links to those at the repository (ADR 0008, decision 7). MkDocs 1.6.1 notes such a link
at INFO at most, whatever `validation` asks, so the strict build passes it; this hook
warns of it, and the strict build fails.
"""

import logging
from html.parser import HTMLParser
from urllib.parse import urljoin, urlsplit

log = logging.getLogger("mkdocs.hooks.handbook")


class _Targets(HTMLParser):
    def __init__(self):
        super().__init__()
        self.targets = []

    def handle_starttag(self, _tag, attrs):
        self.targets += [value for name, value in attrs if name in ("href", "src") and value]


def on_page_content(html, page, config, files):
    # MkDocs has already turned a link to a file it knows into that file's URL,
    # relative to the page, excluded files included: resolve each target back.
    left_out = {file.url: file.src_uri for file in files if file.inclusion.is_excluded()}
    if not left_out:
        return html
    parser = _Targets()
    parser.feed(html)
    base = "http://handbook/" + page.url
    for target in parser.targets:
        parts = urlsplit(urljoin(base, target))
        if parts.netloc != "handbook":
            continue
        src_uri = left_out.get(parts.path.removeprefix("/"))
        if src_uri is not None:
            log.warning(
                f"Doc file '{page.file.src_uri}' links to '{src_uri}', which the site "
                "leaves out (exclude_docs): link to it at the repository."
            )
    return html
