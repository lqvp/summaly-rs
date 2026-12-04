#!/usr/bin/env python3
"""Wikipedia article enrichment through the public MediaWiki API."""

import json
import re
import sys
from urllib.parse import quote, unquote, urlencode, urlparse

from common import clip, compact, fail, fetch_json, read_request, write_response

WIKI_PATH = re.compile(r"^/wiki/(.+?)/?$")


def main() -> None:
    req = read_request()
    parsed = urlparse(req["url"])
    host = (parsed.hostname or "").lower()
    match = WIKI_PATH.match(parsed.path)
    if not match or not host.endswith(".wikipedia.org"):
        fail("not a Wikipedia article")

    lang = host.split(".", 1)[0]
    if not lang or lang == "www":
        fail("Wikipedia language subdomain is missing")

    title = unquote(match.group(1))
    query = urlencode(
        {
            "format": "json",
            "formatversion": "2",
            "action": "query",
            "prop": "extracts|pageimages|info",
            "inprop": "url",
            "exintro": "1",
            "explaintext": "1",
            "redirects": "1",
            "piprop": "thumbnail",
            "pithumbsize": "640",
            "titles": title,
        },
        quote_via=quote,
    )
    data = fetch_json(f"https://{lang}.wikipedia.org/w/api.php?{query}")
    pages = (data.get("query") or {}).get("pages") or []
    if not pages or pages[0].get("missing"):
        fail("Wikipedia page was not found")

    page = pages[0]
    image = (page.get("thumbnail") or {}).get("source") or (
        f"https://wikipedia.org/static/images/project-logos/{lang}wiki.png"
    )
    write_response(
        compact(
            {
                "title": page.get("title"),
                "icon": "https://wikipedia.org/static/favicon/wikipedia.ico",
                "description": clip(page.get("extract"), 300),
                "thumbnail": image,
                "thumbnailStyle": "summary",
                "sitename": "Wikipedia",
                "extra": {
                    "page": {
                        "id": page.get("pageid"),
                        "language": lang,
                        "canonicalUrl": page.get("canonicalurl"),
                    }
                },
            }
        )
    )


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        print(f"Wikipedia plugin error: {error}", file=sys.stderr)
        sys.exit(1)
