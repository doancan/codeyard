#!/usr/bin/env python3
"""Draws Codeyard's own file icon sets, Prism and Line (see docs/file-icons.md). Original artwork, no upstream sources.

    scripts/drawn_icon_sets.py [--out crates/app]

Both sets share one vocabulary of small glyphs (code, data, markup, image, lock, ...) and one colour per kind of file:
- Prism: a filled page in the kind's colour with the glyph knocked out in white (or near-black on light colours);
- Line: a grey outlined page with the glyph drawn in the kind's colour.
Colours are held to a middle lightness, so every icon reads on light and dark color themes alike (the icons are images; the
color theme does not recolour them). Everything is plain paths in a 16x16 viewBox: no text, styles or filters.

Run on its own, the script rewrites only `assets/file-icons/{prism,line}/` with their mappings and `src/file_icons_drawn.rs`,
the table that embeds them. `scripts/icon-sets.py` calls `build` too, after the upstream sets.
"""

import argparse
import importlib.util
import sys
from pathlib import Path

SETS = ("prism", "line")
# The upstream sets, in the order of their asset table (`src/file_icons_assets.rs`); the drawn sets have their own
# (`src/file_icons_drawn.rs`), so neither generated file outgrows the size limit of scripts/arch-check.sh.
UPSTREAM = ("material", "catppuccin-mocha", "catppuccin-latte", "vscode", "seti")

# --- Glyphs: stroke paths (round caps and joins) drawn for the page's lower area, centred near (8, 9.6) ----------------
G = {
    "code": "M6.6 7.4 4.9 9.6l1.7 2.2M9.4 7.4l1.7 2.2-1.7 2.2",
    "markup": "M6.3 7.6 4.8 9.6l1.5 2M9.7 7.6l1.5 2-1.5 2M8.6 7.2l-1.2 4.8",
    "data": "M6.8 7.2c-.9 0-1.1.4-1.1 1.1v.5c0 .5-.3.8-.8.8.5 0 .8.3.8.8v.5c0 .7.2 1.1 1.1 1.1M9.2 7.2c.9 0 1.1.4 1.1 1.1v.5c0 .5.3.8.8.8-.5 0-.8.3-.8.8v.5c0 .7-.2 1.1-1.1 1.1",
    "style": "M6.9 7.2l-.6 4.8M9.7 7.2l-.6 4.8M5.2 8.6h5.8M4.9 10.6h5.8",
    "config": "M4.9 8.4h6.2M4.9 10.9h6.2",
    "text": "M5 7.6h6M5 9.6h6M5 11.6h3.8",
    "markdown": "M4.9 11.8V7.4l1.6 2 1.6-2v4.4M10.4 7.4v4.2M9.2 10.5l1.2 1.2 1.2-1.2",
    "image": "M4.9 11.9l2.2-2.8 1.5 1.5 1-1 1.6 2.3z",
    "audio": "M7.9 11.4V7.3l2.9-.6v3.9",
    "video": "M6.5 7.3v4.6l4-2.3z",
    "archive": "M8 5.6v.9M8 7.4v.9M6.8 9.6h2.4v2.6H6.8z",
    "lock": "M6.6 9.2V8.1a1.4 1.4 0 0 1 2.8 0v1.1",
    "key": "M7.7 9.6h3.4M10.1 9.6v1.4M11.1 9.6v1",
    "database": "M5.3 8v3.4c0 .7 1.2 1.2 2.7 1.2s2.7-.5 2.7-1.2V8M5.3 9.7c0 .7 1.2 1.2 2.7 1.2s2.7-.5 2.7-1.2",
    "shell": "M5.1 7.8l1.8 1.6-1.8 1.6M8.1 11.6h2.8",
    "git": "M6 8.2v2.6M6.6 11.6c2.4 0 3.4-.8 3.4-2.4V9",
    "test": "M5.4 9.8l1.8 1.8 3.4-4",
    "binary": "M6.2 7.8h3.6v3.6H6.2zM6.8 6.6v1.2M9.2 6.6v1.2M6.8 11.4v1.2M9.2 11.4v1.2",
    "font": "M5.5 12l2.5-5.2 2.5 5.2M6.4 10.3h3.2",
    "package": "M8 6.6l3 1.5v3.2L8 12.8l-3-1.5V8.1zM5 8.1l3 1.5 3-1.5M8 9.6v3.2",
    "info": "M8 9.2v3",
    "license": "M7.1 10.6l-.6 2 1.5-.8 1.5.8-.6-2",
    "table": "M5.1 7.4h5.8v4.6H5.1zM5.1 9.7h5.8M8 7.4v4.6",
    "slides": "M5 7.4h6v3.4H5zM8 10.8v1.4M6.6 12.4h2.8",
    "diff": "M6.4 6.8v3M4.9 8.3h3M8.6 11.6h3",
    "web": "M8 7a2.6 2.6 0 1 0 0 5.2A2.6 2.6 0 1 0 8 7zM5.4 9.6h5.2M8 7c-1.4 1.4-1.4 3.8 0 5.2M8 7c1.4 1.4 1.4 3.8 0 5.2",
    "blank": "",
}
# Filled shapes that go with a glyph (dots, heads of notes, the sun, the body of a padlock).
F = {
    "config": '<circle cx="6.8" cy="8.4" r="1.05"/><circle cx="9.4" cy="10.9" r="1.05"/>',
    "image": '<circle cx="10" cy="7.6" r=".9"/>',
    "audio": '<circle cx="6.8" cy="11.4" r="1.15"/><circle cx="9.7" cy="10.6" r="1.15"/>',
    "lock": '<rect x="5.6" y="9.1" width="4.8" height="3.4" rx=".7"/>',
    "key": '<circle cx="6.5" cy="9.6" r="1.5"/>',
    "database": '<ellipse cx="8" cy="7.9" rx="2.7" ry="1.1"/>',
    "git": '<circle cx="6" cy="7.6" r="1"/><circle cx="6" cy="11.6" r="1"/><circle cx="10" cy="8.4" r="1"/>',
    "info": '<circle cx="8" cy="7.4" r=".9"/>',
    "license": '<circle cx="8" cy="8.7" r="2"/>',
    "video": "",
}
# Glyphs whose filled part should stay hollow in Line (a solid blob reads heavier than the strokes around it).
HOLLOW_IN_LINE = {"license", "key", "database", "lock"}

# --- Colours: one per kind of file, held to a middle lightness by `balance` -----------------------------------------
C = {
    "rust": "#c4673a", "python": "#3b78c2", "js": "#c9a227", "ts": "#3178c6", "go": "#119cbd", "c": "#5a6fbf",
    "cpp": "#6c5fc7", "csharp": "#7d55c7", "java": "#c8742e", "kotlin": "#8b5bd6", "swift": "#e0573a", "ruby": "#c0393f",
    "php": "#6f7cc0", "lua": "#3d5fc0", "zig": "#d39a26", "dart": "#1f9bc9", "scala": "#c7403c", "elixir": "#7d4fa8",
    "haskell": "#7a5aa6", "ocaml": "#d0742a", "r": "#2f78c4", "julia": "#9558b2", "perl": "#3f86a8", "shell": "#4f9a5a",
    "html": "#d9603a", "css": "#3a8ad0", "sass": "#c6538c", "vue": "#3fa877", "svelte": "#e2532b", "astro": "#b0532e",
    "json": "#b58a1e", "yaml": "#c24a4a", "toml": "#9a6a3a", "xml": "#d07a32", "config": "#7c8593", "env": "#a8902a",
    "md": "#4b86d0", "text": "#7c8593", "doc": "#3c74c7", "tex": "#3f8a6a", "csv": "#3f9a5a", "sql": "#c88a2a",
    "db": "#c88a2a", "graphql": "#d0408f", "proto": "#5f8a9a", "lock": "#8a8f9a", "log": "#7c8593", "diff": "#3f9a5a",
    "image": "#b056c0", "design": "#d04f8c", "audio": "#d0553f", "video": "#cc4a64", "pdf": "#cc3b3b", "sheet": "#2f9a55",
    "slides": "#d06a2c", "archive": "#a07a3a", "binary": "#6c7480", "font": "#c2443c", "notebook": "#e0782a",
    "infra": "#7b5cc8", "nix": "#5277c3", "key": "#b5952a", "web": "#2f8fbf", "git": "#e0583c", "docker": "#2496d4",
    "node": "#5a9a3a", "test": "#3f9a5a", "build": "#7c8593", "apple": "#8a8f9a", "android": "#3f9a5a", "info": "#3b78c2",
    "license": "#b58a1e", "lisp": "#7a5aa6", "solidity": "#6c7480", "template": "#3f9a7a", "folder": "#6f8fd0",
}

KINDS = {}  # extension or file name -> (glyph, colour key)


def kind(glyph, color, *keys):
    for k in keys:
        KINDS[k] = (glyph, color)


kind("code", "rust", "rs")
kind("code", "python", "py", "pyi", "pyw")
kind("code", "js", "js", "jsx", "mjs", "cjs", "min.js")
kind("code", "ts", "ts", "tsx", "mts", "cts", "d.ts")
kind("code", "go", "go")
kind("code", "c", "c", "h")
kind("code", "cpp", "cpp", "cc", "cxx", "hpp", "hh")
kind("code", "csharp", "cs")
kind("code", "java", "java", "class", "jar", "war")
kind("code", "kotlin", "kt", "kts")
kind("code", "swift", "swift")
kind("code", "c", "m", "mm")
kind("code", "ruby", "rb", "rake", "gemspec", "erb")
kind("code", "php", "php")
kind("code", "lua", "lua")
kind("code", "zig", "zig", "v", "odin", "nim", "cr", "gleam", "d")
kind("code", "dart", "dart")
kind("code", "scala", "scala")
kind("code", "lisp", "clj", "cljs", "el", "lisp", "scm", "rkt")
kind("code", "elixir", "ex", "exs", "erl")
kind("code", "haskell", "hs")
kind("code", "ocaml", "ml", "mli")
kind("code", "r", "r")
kind("code", "julia", "jl")
kind("code", "perl", "pl", "pm")
kind("code", "solidity", "sol")
kind("code", "web", "wasm", "wat")
kind("shell", "shell", "sh", "bash", "zsh", "fish", "ps1", "psm1", "bat", "cmd")
kind("markup", "html", "html", "htm", "xhtml")
kind("markup", "xml", "xml", "xsd", "xsl", "plist", "storyboard", "xib", "entitlements")
kind("markup", "vue", "vue")
kind("markup", "svelte", "svelte")
kind("markup", "astro", "astro")
kind("markup", "template", "hbs", "ejs", "pug", "jinja", "njk", "twig", "liquid", "mdx")
kind("style", "css", "css", "module.css", "min.css", "styl")
kind("style", "sass", "scss", "sass", "less", "module.scss")
kind("data", "json", "json", "jsonc", "json5", "jsonl", "map", "cjs.map", "tsbuildinfo")
kind("config", "yaml", "yaml", "yml")
kind("config", "toml", "toml")
kind("config", "config", "ini", "conf", "cfg", "properties", "xcconfig", "editorconfig", "pbxproj", "xcworkspace", "xcodeproj",
     "gradle", "cmake", "mk", "make", "vim", "mod", "sum", "podspec", "hcl", "tf", "tfvars", "bicep", "prisma", "http", "rest")
kind("config", "infra", "tf", "tfvars", "hcl", "bicep")
kind("config", "nix", "nix")
kind("key", "env", "env")
kind("markdown", "md", "md", "markdown")
kind("text", "text", "txt", "rst", "adoc")
kind("text", "doc", "doc", "docx", "odt", "pages", "rtf")
kind("text", "tex", "tex", "bib")
kind("text", "pdf", "pdf")
kind("text", "log", "log")
kind("table", "csv", "csv", "tsv")
kind("table", "sheet", "xls", "xlsx", "ods", "numbers")
kind("slides", "slides", "ppt", "pptx", "odp", "key")
kind("database", "sql", "sql")
kind("database", "db", "db", "sqlite", "sqlite3")
kind("data", "graphql", "graphql", "gql")
kind("data", "proto", "proto", "thrift")
kind("data", "notebook", "ipynb")
kind("lock", "lock", "lock", "lockb")
kind("diff", "diff", "diff", "patch")
kind("image", "image", "png", "jpg", "jpeg", "gif", "webp", "ico", "bmp", "tiff", "avif", "heic")
kind("image", "design", "svg", "psd", "ai", "sketch", "fig")
kind("audio", "audio", "mp3", "wav", "ogg", "flac", "m4a", "aac")
kind("video", "video", "mp4", "mov", "avi", "mkv", "webm", "m4v")
kind("archive", "archive", "zip", "tar", "gz", "tgz", "xz", "bz2", "zst", "7z", "rar", "dmg", "iso", "img", "apk", "aab", "ipa")
kind("binary", "binary", "exe", "msi", "dll", "so", "dylib", "o", "a", "obj", "lib")
kind("font", "font", "ttf", "otf", "woff", "woff2", "eot")
kind("key", "key", "pem", "crt", "cer", "asc", "gpg", "pub")
kind("test", "test", "test.ts", "spec.ts", "test.tsx", "spec.tsx", "test.js", "spec.js", "test.jsx", "spec.jsx")
kind("slides", "design", "stories.tsx", "stories.ts")
kind("config", "js", "config.js")
kind("config", "ts", "config.ts")
kind("package", "docker", "dockerfile")
kind("git", "git", "gitignore")

# Whole file names (lower case).
kind("package", "node", "package.json", "package-lock.json", "yarn.lock", "pnpm-lock.yaml", "bun.lockb")
kind("package", "rust", "cargo.toml", "cargo.lock")
kind("package", "go", "go.mod", "go.sum")
kind("package", "python", "pyproject.toml", "requirements.txt", "pipfile", "pipfile.lock", "poetry.lock", "setup.py", "setup.cfg", "tox.ini")
kind("package", "ruby", "gemfile", "gemfile.lock", "rakefile")
kind("package", "php", "composer.json", "composer.lock")
kind("package", "java", "pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts", "gradlew", "gradle.properties")
kind("package", "swift", "package.swift", "podfile", "cartfile")
kind("shell", "build", "makefile", "justfile", "cmakelists.txt", "procfile", "vagrantfile")
kind("package", "docker", "dockerfile", "docker-compose.yml", "docker-compose.yaml", "compose.yml", "compose.yaml", ".dockerignore")
kind("git", "git", ".gitignore", ".gitattributes", ".gitmodules", ".gitkeep", ".mailmap", "codeowners")
kind("config", "config", ".editorconfig", ".prettierrc", ".prettierrc.json", ".prettierignore", ".eslintrc", ".eslintrc.js",
     ".eslintrc.json", ".eslintignore", "eslint.config.js", "eslint.config.mjs", "eslint.config.ts", ".babelrc", "babel.config.js",
     ".npmrc", ".yarnrc", ".yarnrc.yml", ".browserslistrc", ".stylelintrc", ".nvmrc", ".node-version", ".tool-versions",
     ".python-version", ".ruby-version", "rust-toolchain", "rust-toolchain.toml", "rustfmt.toml", ".rustfmt.toml", "clippy.toml",
     "deny.toml", ".swiftlint.yml", "nginx.conf", "robots.txt", "cname", "renovate.json", "vercel.json", "netlify.toml", "firebase.json")
kind("config", "ts", "tsconfig.json", "tsconfig.base.json", "jsconfig.json", "vite.config.ts", "next.config.ts", "nuxt.config.ts",
     "tailwind.config.ts", "vitest.config.ts", "playwright.config.ts", "cypress.config.ts", "jest.config.ts")
kind("config", "js", "vite.config.js", "webpack.config.js", "rollup.config.js", "next.config.js", "next.config.mjs", "svelte.config.js",
     "astro.config.mjs", "tailwind.config.js", "postcss.config.js", "postcss.config.cjs", "jest.config.js")
kind("key", "env", ".env", ".env.local", ".env.example", ".env.development", ".env.production")
kind("info", "info", "readme.md", "readme", "readme.txt")
kind("license", "license", "license", "license.md", "license.txt", "licence", "copying", "notice")
kind("text", "md", "changelog.md", "changelog", "contributing.md", "code_of_conduct.md", "security.md", "authors")
kind("shell", "infra", "jenkinsfile", ".travis.yml", ".gitlab-ci.yml", "azure-pipelines.yml")
kind("image", "design", "favicon.ico")
kind("code", "rust", "mod.rs", "lib.rs", "main.rs", "build.rs")
kind("code", "ts", "index.ts", "main.ts")
kind("code", "js", "index.js")
kind("markup", "html", "index.html")
kind("code", "go", "main.go")
kind("code", "python", "main.py", "__init__.py", "manage.py", "app.py")

# Folders: (glyph or "" for a plain folder, colour key).
FOLDER_KINDS = {}


def folder(glyph, color, *names):
    for n in names:
        FOLDER_KINDS[n] = (glyph, color)


folder("code", "ts", "src", "source", "sources", "lib", "libs", "app", "apps", "core", "pkg", "internal", "crates", "include", "inc",
       "cmd", "components", "component", "modules", "packages", "package")
folder("test", "test", "test", "tests", "spec", "specs", "__tests__", "__mocks__", "e2e", "mocks", "stubs", "fixtures", "coverage")
folder("text", "md", "docs", "doc", "documentation", "examples", "example", "samples", "demo", "demos")
folder("git", "git", ".git", ".github", ".gitlab", ".husky", "workflows", ".circleci", "ci", "actions")
folder("package", "node", "node_modules", "vendor")
folder("binary", "build", "build", "dist", "out", "target", "bin", "obj", "debug", "release", "generated", "gen", ".next", ".nuxt",
       ".svelte-kit", ".turbo")
folder("image", "image", "assets", "images", "img", "icons", "media", "public", "static", "resources", "res")
folder("config", "config", "config", "configs", ".config", ".vscode", ".idea", ".devcontainer", "settings")
folder("shell", "shell", "scripts", "script", "tools", "util", "utils", "helpers", "helper", "deploy", "installer")
folder("style", "css", "styles", "css", "scss", "themes", "theme", "animations")
folder("database", "db", "db", "database", "data", "migrations", "schemas", "models", "model")
folder("package", "docker", "docker", "k8s", "kubernetes", "terraform", "ansible")
folder("web", "web", "web", "www", "site", "pages", "routes", "views", "view", "layouts", "templates", "api", "server", "client",
       "frontend", "backend")
folder("audio", "audio", "audio", "sounds")
folder("video", "video", "video")
folder("font", "font", "fonts")
folder("markup", "template", "locales", "i18n", "lang", "translations")
folder("lock", "lock", "tmp", "temp", "cache", ".cache", "logs", "log")


# --- Colour handling -----------------------------------------------------------------------------------------------------

def _lin(v):
    return v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4


def luminance(hexcolor):
    r, g, b = (int(hexcolor[i:i + 2], 16) / 255 for i in (1, 3, 5))
    return 0.2126 * _lin(r) + 0.7152 * _lin(g) + 0.0722 * _lin(b)


def balance(hexcolor, lo=0.13, hi=0.24):
    """Scales a colour toward black or white until its luminance is in [lo, hi]: at least 3:1 against white and against a
    near-black editor (#1e1e1e). Mid-tone surfaces of a few themes (Nord's selected row) give less, down to about 1.7:1."""
    rgb = [int(hexcolor[i:i + 2], 16) for i in (1, 3, 5)]
    for _ in range(200):
        y = luminance("#%02x%02x%02x" % tuple(rgb))
        if lo <= y <= hi:
            break
        if y > hi:
            rgb = [max(0, round(c * 0.97)) for c in rgb]
        else:
            rgb = [min(255, round(c + (255 - c) * 0.03)) for c in rgb]
    return "#%02x%02x%02x" % tuple(rgb)


GREY = "#868c97"  # Line's outlines: 3:1 against white and against #1e1e1e.


# --- Drawing ---------------------------------------------------------------------------------------------------------------

PAGE = "M4.2 1.5h4.9l3.4 3.4v8.6a1 1 0 0 1-1 1H4.2a1 1 0 0 1-1-1v-11a1 1 0 0 1 1-1z"
FOLD = "M9.1 1.5v2.9a.5.5 0 0 0 .5.5h2.9z"
FOLDER = "M1.5 4.2a1 1 0 0 1 1-1h3.7l1.5 1.6h5.8a1 1 0 0 1 1 1v6.9a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z"
FOLDER_BACK = "M1.5 4.2a1 1 0 0 1 1-1h3.7l1.5 1.6h5.8a1 1 0 0 1 1 1v1H3.3l-1.8 5.6z"
FOLDER_FRONT = "M3.3 6.8h11.4a.6.6 0 0 1 .6.8l-1.6 5.5a1 1 0 0 1-1 .6H2.3a.6.6 0 0 1-.6-.8z"


def svg(body):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">{body}</svg>\n'


def glyph(name, ink, fill_ink=None, width="1.3", hollow=False):
    out = ""
    if G.get(name):
        out += (f'<path d="{G[name]}" fill="none" stroke="{ink}" stroke-width="{width}" stroke-linecap="round" '
                f'stroke-linejoin="round"/>')
    shapes = F.get(name, "")
    if name == "video":
        out = f'<path d="{G[name]}" fill="{ink}" stroke="{ink}" stroke-width="1" stroke-linejoin="round"/>'
    elif name == "image":
        out = f'<path d="{G[name]}" fill="{ink}" stroke="{ink}" stroke-width=".8" stroke-linejoin="round"/>'
    if shapes:
        if hollow:
            out += f'<g fill="none" stroke="{ink}" stroke-width="1.1">{shapes}</g>'
        else:
            out += f'<g fill="{fill_ink or ink}">{shapes}</g>'
    return out


def ink_on(color):
    """Prism's glyphs are white throughout: `balance` caps a fill's luminance at 0.24, so white keeps at least 3.6:1."""
    assert luminance(color) <= 0.24, color
    return "#ffffff"


def prism_file(g, color):
    ink = ink_on(color)
    return svg(f'<path d="{PAGE}" fill="{color}"/><path d="{FOLD}" fill="#ffffff" fill-opacity=".4"/>{glyph(g, ink)}')


def line_file(g, color):
    page = (f'<path d="{PAGE}" fill="none" stroke="{GREY}" stroke-width="1.1" stroke-linejoin="round"/>'
            f'<path d="M9.1 1.9v2.5a.5.5 0 0 0 .5.5h2.5" fill="none" stroke="{GREY}" stroke-width="1.1" stroke-linejoin="round"/>')
    return svg(page + glyph(g, color, hollow=g in HOLLOW_IN_LINE))


def on_folder(g, ink, hollow=False):
    if not g:
        return ""
    # The page glyphs are drawn around (8, 9.6); on a folder they sit a little lower and smaller.
    return f'<g transform="translate(8 9.7) scale(.72) translate(-8 -9.6)">{glyph(g, ink, width="1.6", hollow=hollow)}</g>'


def prism_folder(g, color, open_):
    ink = ink_on(color)
    if open_:
        body = f'<path d="{FOLDER_BACK}" fill="{color}"/><path d="{FOLDER_FRONT}" fill="{color}"/><path d="{FOLDER_FRONT}" fill="#ffffff" fill-opacity=".25"/>'
    else:
        body = f'<path d="{FOLDER}" fill="{color}"/><path d="M1.5 6.2h13" stroke="#ffffff" stroke-opacity=".3" stroke-width=".8"/>'
    return svg(body + on_folder(g, ink))


def line_folder(g, color, open_):
    stroke = f'fill="none" stroke="{GREY}" stroke-width="1.1" stroke-linejoin="round"'
    if open_:
        body = f'<path d="M2.3 12.6V4.2a1 1 0 0 1 1-1h2.9l1.5 1.6h5a1 1 0 0 1 1 1v1" {stroke}/><path d="{FOLDER_FRONT}" {stroke}/>'
    else:
        body = f'<path d="{FOLDER}" {stroke}/>'
    return svg(body + on_folder(g, color, hollow=g in HOLLOW_IN_LINE))


# --- Building ------------------------------------------------------------------------------------------------------------

class DrawnSet:
    def __init__(self, name):
        self.name = name
        self.names, self.exts, self.folders, self.defaults = {}, {}, {}, {}
        self.files = {}  # icon stem -> svg text

    @property
    def used(self):
        return set(self.files)

    def tsv(self):
        lines = [f"n\t{k}\t{v}" for k, v in sorted(self.names.items())]
        lines += [f"e\t{k}\t{v}" for k, v in sorted(self.exts.items())]
        lines += [f"f\t{k}\t{c}\t{o}" for k, (c, o) in sorted(self.folders.items())]
        lines += [f"d\tfile\t{self.defaults['file']}", "d\tfolder\t" + "\t".join(self.defaults["folder"])]
        return "\n".join(lines) + "\n"


def build_set(name, extensions, names, folders):
    s = DrawnSet(name)
    draw_file = prism_file if name == "prism" else line_file
    draw_folder = prism_folder if name == "prism" else line_folder

    def file_icon(g, color_key):
        stem = f"{g}-{color_key}"
        if stem not in s.files:
            s.files[stem] = draw_file(g, balance(C[color_key]))
        return stem

    def folder_icon(g, color_key):
        base = f"folder-{g or 'plain'}-{color_key}"
        if base not in s.files:
            color = balance(C[color_key])
            s.files[base] = draw_folder(g, color, False)
            s.files[base + "-open"] = draw_folder(g, color, True)
        return base, base + "-open"

    for n in names:
        if n in KINDS:
            s.names[n] = file_icon(*KINDS[n])
    for e in extensions:
        if e in KINDS:
            s.exts[e] = file_icon(*KINDS[e])
    for f in folders:
        if f in FOLDER_KINDS:
            s.folders[f] = folder_icon(*FOLDER_KINDS[f])
    s.defaults["file"] = file_icon("blank", "text")
    s.defaults["folder"] = folder_icon("", "folder")
    return s


def build(out, extensions, names, folders):
    """Writes both drawn sets under `out/assets/file-icons/` and returns them (for the report and the asset table)."""
    sets = []
    for name in SETS:
        s = build_set(name, extensions, names, folders)
        d = Path(out) / "assets/file-icons" / name
        if d.exists():
            for p in d.glob("*.svg"):
                p.unlink()
        d.mkdir(parents=True, exist_ok=True)
        for stem, text in sorted(s.files.items()):
            (d / f"{stem}.svg").write_text(text, encoding="utf-8")
        (Path(out) / "assets/file-icons" / f"{name}.tsv").write_text(s.tsv(), encoding="utf-8")
        sets.append(s)
    return sets


def _table(out, sets, const, script, file):
    icons_dir = Path(out) / "assets/file-icons"
    rows = []
    for name in sets:
        for p in sorted((icons_dir / name).glob("*.svg")):
            rows.append(f'    ("file-icons/{name}/{p.name}", include_bytes!("../assets/file-icons/{name}/{p.name}")),')
    code = [f"//! Generated by `{script}`: the file icons of the icon themes (see docs/file-icons.md). Do not edit.", "",
            f"pub(crate) const {const}: &[(&str, &[u8])] = &["] + rows + ["];", ""]
    (Path(out) / "src" / file).write_text("\n".join(code), encoding="utf-8")


def write_asset_table(out, upstream=True):
    """The asset tables from the set folders on disk: `src/file_icons_drawn.rs` always, `src/file_icons_assets.rs` (the
    upstream sets) only when icon-sets.py rebuilt them."""
    if upstream:
        _table(out, UPSTREAM, "FILE_ICONS", "scripts/icon-sets.py", "file_icons_assets.rs")
    _table(out, SETS, "DRAWN_ICONS", "scripts/drawn_icon_sets.py", "file_icons_drawn.rs")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default="crates/app")
    args = ap.parse_args()
    # The name lists live in icon-sets.py (a file name with a dash, so it is loaded by path).
    spec = importlib.util.spec_from_file_location("icon_sets", Path(__file__).with_name("icon-sets.py"))
    lists = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(lists)
    for s in build(args.out, lists.EXTENSIONS, lists.NAMES, lists.FOLDERS):
        print(f"{s.name:18} {len(s.files):4} icons  names {len(s.names)} exts {len(s.exts)} folders {len(s.folders)}", file=sys.stderr)
    write_asset_table(args.out, upstream=False)


if __name__ == "__main__":
    main()
