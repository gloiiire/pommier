#!/usr/bin/env python3
"""Render every pommier diagram twice — dark and light — with one shared style.

    uv run diagrams/render.py                       every *.d2 here → diagrams/*.svg
    uv run diagrams/render.py path/a.d2 out/dir     one diagram, anywhere

Adapted from ONTBible/.github (diagrams/render.py): same 22px text, same 3px
strokes, same two renders. Only the palette and the classes are pommier's.

Why two files: a GitHub README shows images, not themes. The README picks one
through <picture> and prefers-color-scheme. The author reads in dark mode with
a severe keratoconus, so the dark render is the one that matters; the light
one exists for everyone else.

Why a shared style: every diagram of the README must look like one tool.
Diagrams declare a class (pommier, apple, step, file, detail, group, arrow,
arrow-strong); this script supplies what each class looks like.
"""

import pathlib
import subprocess
import sys

# pommier's palette: leaf green for pommier, apple red for Apple. Text is at
# least 13:1 against every fill it sits on (WCAG AAA asks 7:1): the author
# reads these with a severe keratoconus, in dark mode.
THEMES = {
    "dark": dict(page="#0E1311", card="#16201B", text="#EEF4EE", leaf="#7FD493",
                 apple="#FF8A80", line="#DCE6DD", group="#1B2721", muted="#9FB0A5"),
    "light": dict(page="#F7FAF5", card="#FFFFFF", text="#13241A", leaf="#1E6B34",
                  apple="#A8261B", line="#13241A", group="#E8F0E6", muted="#4E5F54"),
}


def style_header(c: dict) -> str:
    box = (f'font-size: 22; font-color: "{c["text"]}"; stroke-width: 3; '
           f'border-radius: 10; fill: "{c["card"]}"')
    # N7 is the background D2 paints behind edge labels; left at its light
    # default, dark labels became ivory on white.
    return f"""
vars: {{ d2-config: {{ pad: 40; theme-overrides: {{ N7: "{c['page']}"; N1: "{c['text']}" }} }} }}
style: {{ fill: "{c['page']}" }}
classes: {{
  pommier: {{ style: {{ {box}; stroke: "{c['leaf']}"; bold: true }} }}
  apple: {{ style: {{ {box}; stroke: "{c['apple']}" }} }}
  step: {{ style: {{ {box}; stroke: "{c['leaf']}" }} }}
  file: {{ style: {{ {box}; stroke: "{c['muted']}" }} }}
  detail: {{ style: {{ {box}; font-size: 20; stroke: "{c['muted']}"; stroke-dash: 4 }} }}
  group: {{ style: {{ fill: "{c['group']}"; stroke: "{c['muted']}"; stroke-width: 2; border-radius: 14; font-size: 22; font-color: "{c['text']}" }} }}
  arrow: {{ style: {{ stroke: "{c['line']}"; stroke-width: 3; font-size: 19; font-color: "{c['text']}" }} }}
  arrow-strong: {{ style: {{ stroke: "{c['leaf']}"; stroke-width: 4; font-size: 19; font-color: "{c['text']}"; bold: true }} }}
}}
"""


def render(source: pathlib.Path, out_dir: pathlib.Path) -> None:
    body = source.read_text(encoding="utf-8")
    out_dir.mkdir(parents=True, exist_ok=True)
    for theme, colors in THEMES.items():
        staged = out_dir / f".{source.stem}-{theme}.d2"
        staged.write_text(style_header(colors) + body, encoding="utf-8")
        target = out_dir / f"{source.stem}-{theme}.svg"
        try:
            subprocess.run(["d2", "--layout=elk", str(staged), str(target)], check=True,
                           capture_output=True, text=True)
        finally:
            staged.unlink()
        print(f"  {target}")


def main() -> int:
    here = pathlib.Path(__file__).resolve().parent
    if len(sys.argv) == 3:
        render(pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]))
        return 0
    for source in sorted(here.glob("*.d2")):
        render(source, here)
    return 0


if __name__ == "__main__":
    sys.exit(main())
