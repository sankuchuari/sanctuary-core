#!/usr/bin/env python3
"""Generate a static light-theme Star History SVG and bust README image cache."""

from __future__ import annotations

import datetime as dt
import hashlib
import json
import math
import os
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path


def github_get_json(url: str, token: str, accept: str = "application/vnd.github+json") -> object:
    req = urllib.request.Request(
        url,
        headers={
            "Accept": accept,
            "Authorization": f"Bearer {token}",
            "X-GitHub-Api-Version": "2022-11-28",
            "User-Agent": "sanctuary-core-star-history",
        },
    )
    with urllib.request.urlopen(req, timeout=30) as resp:
        return json.loads(resp.read().decode("utf-8"))


def fetch_star_timeline(repo: str, token: str) -> tuple[dt.date, list[dt.date], int]:
    api_base = os.environ.get("GITHUB_API_URL", "https://api.github.com").rstrip("/")
    repo_info = github_get_json(f"{api_base}/repos/{repo}", token)
    created_str = str(repo_info.get("created_at", ""))[:10]
    created_date = dt.date.fromisoformat(created_str) if created_str else dt.date.today()
    total_reported = int(repo_info.get("stargazers_count", 0))

    star_dates: list[dt.date] = []
    page = 1
    while True:
        url = f"{api_base}/repos/{repo}/stargazers?per_page=100&page={page}"
        batch = github_get_json(url, token, accept="application/vnd.github.star+json")
        if not isinstance(batch, list) or not batch:
            break
        for item in batch:
            ts = item.get("starred_at") if isinstance(item, dict) else None
            if isinstance(ts, str) and len(ts) >= 10:
                star_dates.append(dt.date.fromisoformat(ts[:10]))
        if len(batch) < 100:
            break
        page += 1

    star_dates.sort()
    return created_date, star_dates, max(total_reported, len(star_dates))


def build_series(created_date: dt.date, star_dates: list[dt.date], today: dt.date) -> list[tuple[dt.date, int]]:
    start = min(created_date, star_dates[0]) if star_dates else created_date
    end = max(today, star_dates[-1]) if star_dates else max(today, start)

    counts_by_day: dict[dt.date, int] = {}
    for d in star_dates:
        counts_by_day[d] = counts_by_day.get(d, 0) + 1

    points: list[tuple[dt.date, int]] = [(start, counts_by_day.get(start, 0))]
    running = counts_by_day.get(start, 0)
    for d in sorted(counts_by_day.keys()):
        if d == start:
            continue
        running += counts_by_day[d]
        points.append((d, running))

    if points[-1][0] < end:
        points.append((end, running))

    if len(points) == 1:
        points.append((start + dt.timedelta(days=1), running))

    return points


def nice_y_max(max_val: int) -> tuple[int, list[int]]:
    if max_val <= 4:
        return 4, [0, 1, 2, 3, 4]
    raw_step = max_val / 4.0
    mag = 10 ** int(math.floor(math.log10(raw_step)))
    norm = raw_step / mag
    if norm <= 1:
        step = 1 * mag
    elif norm <= 2:
        step = 2 * mag
    elif norm <= 5:
        step = 5 * mag
    else:
        step = 10 * mag
    y_max = int(math.ceil(max_val / step) * step)
    ticks = list(range(0, y_max + 1, int(step)))
    if ticks[-1] != y_max:
        ticks.append(y_max)
    return y_max, ticks


def escape_xml(text: str) -> str:
    return (
        text.replace("&", "&amp;")
        .replace("<", "&lt;")
        .replace(">", "&gt;")
        .replace('"', "&quot;")
    )


def render_svg(repo: str, points: list[tuple[dt.date, int]], total_stars: int, updated_on: dt.date) -> str:
    w, h = 840, 420
    pad_l, pad_r, pad_t, pad_b = 68, 36, 78, 56
    plot_w = w - pad_l - pad_r
    plot_h = h - pad_t - pad_b

    start_ord = points[0][0].toordinal()
    end_ord = max(points[-1][0].toordinal(), start_ord + 1)
    span_days = end_ord - start_ord

    max_y_val = max(max(v for _, v in points), total_stars)
    y_max, y_ticks = nice_y_max(max_y_val)

    def x_pos(d: dt.date) -> float:
        return pad_l + ((d.toordinal() - start_ord) / span_days) * plot_w

    def y_pos(v: int) -> float:
        return pad_t + plot_h - (v / y_max) * plot_h

    coords = [(x_pos(d), y_pos(v)) for d, v in points]
    line_d = " ".join(
        f"{'M' if i == 0 else 'L'} {x:.2f} {y:.2f}" for i, (x, y) in enumerate(coords)
    )
    baseline_y = pad_t + plot_h
    area_d = f"{line_d} L {coords[-1][0]:.2f} {baseline_y:.2f} L {coords[0][0]:.2f} {baseline_y:.2f} Z"

    y_grid_svg: list[str] = []
    for tick in y_ticks:
        yy = y_pos(tick)
        stroke = "#d8dce6" if tick == 0 else "#edf0f5"
        y_grid_svg.append(
            f'<line x1="{pad_l}" y1="{yy:.2f}" x2="{w - pad_r}" y2="{yy:.2f}" '
            f'stroke="{stroke}" stroke-width="1" />'
        )
        y_grid_svg.append(
            f'<text x="{pad_l - 12}" y="{yy + 4:.2f}" text-anchor="end" '
            f'font-size="12" fill="#6b7280">{tick}</text>'
        )

    x_labels_svg: list[str] = []
    tick_count = min(5, span_days + 1)
    for i in range(tick_count):
        ratio = i / max(tick_count - 1, 1)
        ord_val = round(start_ord + ratio * span_days)
        d = dt.date.fromordinal(ord_val)
        xx = pad_l + ratio * plot_w
        anchor = "start" if i == 0 else ("end" if i == tick_count - 1 else "middle")
        x_labels_svg.append(
            f'<text x="{xx:.2f}" y="{baseline_y + 24:.2f}" text-anchor="{anchor}" '
            f'font-size="12" fill="#6b7280">{d.isoformat()}</text>'
        )

    dots_svg: list[str] = []
    if len(coords) <= 40:
        for x, y in coords:
            dots_svg.append(
                f'<circle cx="{x:.2f}" cy="{y:.2f}" r="3.5" fill="#ffffff" '
                f'stroke="#6750A4" stroke-width="2" />'
            )
    else:
        lx, ly = coords[-1]
        dots_svg.append(
            f'<circle cx="{lx:.2f}" cy="{ly:.2f}" r="4.5" fill="#ffffff" '
            f'stroke="#6750A4" stroke-width="2.5" />'
        )

    repo_esc = escape_xml(repo)
    star_label = f"{total_stars} Star" if total_stars == 1 else f"{total_stars} Stars"

    return f"""<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" role="img" aria-label="Star History for {repo_esc}">
  <defs>
    <linearGradient id="starArea" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#6750A4" stop-opacity="0.22" />
      <stop offset="100%" stop-color="#6750A4" stop-opacity="0.01" />
    </linearGradient>
    <style>
      text {{ font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif; }}
    </style>
  </defs>

  <rect x="1" y="1" width="{w - 2}" height="{h - 2}" rx="14" fill="#ffffff" stroke="#e5e7eb" stroke-width="1.5" />

  <text x="{pad_l}" y="38" font-size="19" font-weight="700" fill="#1f2937">Star History · {repo_esc}</text>
  <text x="{pad_l}" y="58" font-size="12" fill="#6b7280">Daily snapshot via GitHub Actions · Updated {updated_on.isoformat()} UTC</text>

  <rect x="{w - pad_r - 126}" y="22" width="126" height="30" rx="15" fill="#f3effa" stroke="#d8ccf0" stroke-width="1" />
  <text x="{w - pad_r - 63}" y="42" text-anchor="middle" font-size="13" font-weight="600" fill="#6750A4">★ {escape_xml(star_label)}</text>

  {"".join(y_grid_svg)}
  {"".join(x_labels_svg)}

  <path d="{area_d}" fill="url(#starArea)" />
  <path d="{line_d}" fill="none" stroke="#6750A4" stroke-width="2.75" stroke-linecap="round" stroke-linejoin="round" />
  {"".join(dots_svg)}

  <text x="{w - pad_r}" y="{h - 12}" text-anchor="end" font-size="11" fill="#9ca3af">GitHub Stargazers Timeline</text>
</svg>
"""


def update_readme_cache_buster(out_path: Path, svg_text: str) -> None:
    digest = hashlib.sha256(svg_text.encode("utf-8")).hexdigest()[:8]
    rel_src = f"./{out_path.as_posix().lstrip('./')}?v={digest}"
    replacement = (
        "<!-- star-history:start -->\n"
        '<div align="center">\n'
        f'  <img src="{rel_src}" alt="Star History Chart" width="90%" />\n'
        "</div>\n"
        "<!-- star-history:end -->"
    )
    pattern = re.compile(
        r"<!-- star-history:start -->.*?<!-- star-history:end -->",
        flags=re.DOTALL,
    )
    for readme_name in ("README.md", "README.en.md"):
        readme_path = Path(readme_name)
        if not readme_path.is_file():
            continue
        old = readme_path.read_text(encoding="utf-8")
        new, count = pattern.subn(replacement, old, count=1)
        if count > 0 and new != old:
            readme_path.write_text(new, encoding="utf-8")
            print(f"Updated {readme_name} with cache-buster ?v={digest}")


def main() -> int:
    repo = os.environ.get("GITHUB_REPOSITORY", "sankuchuari/sanctuary-core")
    out_path = Path(os.environ.get("STAR_HISTORY_OUT", "docs/assets/star-history-light.svg"))
    today = dt.datetime.now(dt.timezone.utc).date()

    if "--init-placeholder" in sys.argv:
        created_date = today - dt.timedelta(days=7)
        points = build_series(created_date, [], today)
        total_stars = 0
    else:
        token = os.environ.get("GITHUB_TOKEN", "").strip()
        if not token:
            print("Error: GITHUB_TOKEN is required", file=sys.stderr)
            return 1
        try:
            created_date, star_dates, total_stars = fetch_star_timeline(repo, token)
        except urllib.error.HTTPError as exc:
            print(f"GitHub API HTTP error {exc.code}: {exc.read().decode('utf-8', 'ignore')}", file=sys.stderr)
            return 1
        points = build_series(created_date, star_dates, today)

    svg = render_svg(repo, points, total_stars, today)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(svg, encoding="utf-8")
    update_readme_cache_buster(out_path, svg)
    print(f"Generated {out_path} ({total_stars} stars, {len(points)} points)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
