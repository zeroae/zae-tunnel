"""MkDocs hooks of the handbook, named by `hooks:` in mkdocs.yml.

A relative link from a page into a file that `exclude_docs` leaves out of the site (the
ADRs, the notes for agents, the research notes) leads nowhere on the site, so a page
links to those at the repository (ADR-0001-008, decision 7). MkDocs 1.6.1 notes such a link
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
    # MkDocs has already turned a Markdown link to a file it knows into that file's URL,
    # relative to the page, excluded files included; a link in raw HTML it leaves as
    # written, relative to the page's file. Resolve each target both ways.
    excluded = [file for file in files if file.inclusion.is_excluded()]
    if not excluded:
        return html
    by_url = {file.url: file.src_uri for file in excluded}
    by_src = {file.src_uri: file.src_uri for file in excluded}
    parser = _Targets()
    parser.feed(html)
    bases = (("http://handbook/" + page.url, by_url), ("http://handbook/" + page.file.src_uri, by_src))
    for target in parser.targets:
        src_uri = None
        for base, left_out in bases:
            parts = urlsplit(urljoin(base, target))
            if parts.netloc == "handbook":
                src_uri = src_uri or left_out.get(parts.path.removeprefix("/"))
        if src_uri is not None:
            log.warning(
                f"Doc file '{page.file.src_uri}' links to '{src_uri}', which the site "
                "leaves out (exclude_docs): link to it at the repository."
            )
    return html
