import os, re, json, shutil, html
import markdown

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SRC = os.path.join(ROOT, "docs", "user")
OUT = os.path.join(ROOT, "tools", "docs", "_site")

# 清理输出目录
if os.path.exists(OUT):
    shutil.rmtree(OUT)
os.makedirs(OUT, exist_ok=True)

GROUP_TITLES = {
    "getting-started": "开始使用",
    "input": "打字",
    "learning": "学语言",
    "personalize": "个性化",
    "cloud": "AI 服务",
    "platforms": "各平台",
    "help": "隐私与帮助",
    "advanced": "进阶",
}
GROUP_ORDER = ["getting-started", "input", "learning", "personalize", "cloud", "platforms", "help", "advanced"]

# 收集所有页面
pages = []
for dp, dn, fn in os.walk(SRC):
    dn[:] = [d for d in dn if d != "i18n"]
    for f in fn:
        if not f.endswith(".md"):
            continue
        full = os.path.join(dp, f)
        rel = os.path.relpath(full, SRC).replace(os.sep, "/")
        pages.append((rel, full))

# 解析 frontmatter
def parse_fm(text):
    title, order, desc = "", 999, ""
    if text.startswith("---"):
        m = re.match(r"^---\s*\n(.*?)\n---\s*\n", text, re.S)
        if m:
            fm = m.group(1)
            for line in fm.splitlines():
                if line.startswith("title:"):
                    title = line.split(":", 1)[1].strip().strip('"')
                elif line.startswith("order:"):
                    try:
                        order = int(line.split(":", 1)[1].strip())
                    except Exception:
                        pass
                elif line.startswith("description:"):
                    desc = line.split(":", 1)[1].strip().strip('"')
            text = text[m.end():]
    return title, order, desc, text

meta = {}
for rel, full in pages:
    text = open(full, encoding="utf-8").read()
    title, order, desc, body = parse_fm(text)
    meta[rel] = {"title": title, "order": order, "desc": desc, "body": body, "full": full}

# 输出 URL: docs/<rel去.md>.html；index.md -> docs/<dir>/index.html
def out_path(rel):
    return os.path.join(OUT, "docs", rel[:-3] + ".html")

def url_for(rel):
    return "/docs/" + rel[:-3] + ".html"

# 侧边导航
def build_nav():
    groups = {}
    for rel, m in meta.items():
        if rel == "index.md":
            continue
        parts = rel.split("/")
        g = parts[0] if len(parts) > 1 else "_root"
        groups.setdefault(g, []).append((rel, m))
    items = []
    for g in GROUP_ORDER:
        if g not in groups:
            continue
        items.append(f'<div class="grp">{html.escape(GROUP_TITLES.get(g,g))}</div>')
        for rel, m in sorted(groups[g], key=lambda x: (x[1]["order"], x[0])):
            name = m["title"] or rel[:-3]
            items.append(f'<a href="/{url_for(rel).lstrip("/")}">{html.escape(name)}</a>')
    # 为 docs/help/index 生成直达
    return "\n".join(items)

NAV = build_nav()

TPL = """<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title} · 逸码 Yima 文档</title>
<style>
:root{{--bg:#fff;--fg:#1a1a1a;--mut:#666;--bd:#e5e5e5;--acc:#2b6cb0;--nav:#f7f8fa}}
@media(prefers-color-scheme:dark){{:root{{--bg:#16181d;--fg:#e8e8e8;--mut:#9aa0a6;--bd:#333;--acc:#63a4e0;--nav:#1e2026}}}}
*{{box-sizing:border-box}}
body{{margin:0;font-family:-apple-system,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif;background:var(--bg);color:var(--fg);line-height:1.7}}
header{{padding:14px 24px;border-bottom:1px solid var(--bd);font-weight:600}}
header a{{color:var(--acc);text-decoration:none}}
.wrap{{display:flex;max-width:1100px;margin:0 auto}}
nav{{width:230px;flex:none;padding:20px 16px;border-right:1px solid var(--bd);background:var(--nav);font-size:14px;max-height:calc(100vh - 53px);overflow:auto;position:sticky;top:0}}
nav .grp{{font-weight:600;margin:14px 0 6px;color:var(--mut)}}
nav a{{display:block;color:var(--fg);text-decoration:none;padding:3px 0}}
nav a:hover{{color:var(--acc)}}
main{{padding:28px 36px;flex:1;min-width:0}}
h1{{font-size:26px;margin:0 0 16px}}
h2{{font-size:20px;margin:28px 0 12px;border-bottom:1px solid var(--bd);padding-bottom:6px}}
h3{{font-size:17px;margin:20px 0 8px}}
a{{color:var(--acc)}}
code{{background:var(--nav);padding:1px 5px;border-radius:4px;font-size:13px}}
pre{{background:var(--nav);padding:14px;border-radius:8px;overflow:auto}}
pre code{{background:none;padding:0}}
table{{border-collapse:collapse;width:100%;margin:14px 0}}
th,td{{border:1px solid var(--bd);padding:8px 10px;text-align:left}}
th{{background:var(--nav)}}
blockquote{{border-left:3px solid var(--acc);margin:14px 0;padding:6px 14px;color:var(--mut)}}
.foot{{margin-top:40px;padding-top:16px;border-top:1px solid var(--bd);color:var(--mut);font-size:13px}}
</style>
</head>
<body>
<header><a href="/docs/index.html">逸码 Yima</a> · 使用文档</header>
<div class="wrap">
<nav>{nav}</nav>
<main>
{body}
<div class="foot">逸码 Yima 使用文档 · 由仓库 docs/user 自动生成</div>
</main>
</div>
</body>
</html>
"""

md = markdown.Markdown(extensions=["tables", "fenced_code", "toc"])

for rel, m in meta.items():
    body_html = md.convert(m["body"])
    md.reset()
    # 内部 .md 链接 -> .html
    body_html = re.sub(r'(href=")([^"]+)\.md(#?[^"]*)"', lambda mm: mm.group(1) + mm.group(2) + ".html" + mm.group(3) + '"', body_html)
    title = m["title"] or "逸码文档"
    out = out_path(rel)
    os.makedirs(os.path.dirname(out), exist_ok=True)
    open(out, "w", encoding="utf-8").write(TPL.format(title=html.escape(title), nav=NAV, body=body_html))

# 额外生成 /docs/help/index/index.html 以便 /docs/help/index 目录形式访问
idx = os.path.join(OUT, "docs", "help", "index", "index.html")
os.makedirs(os.path.dirname(idx), exist_ok=True)
shutil.copyfile(os.path.join(OUT, "docs", "help", "index.html"), idx)

# 根 index.html 跳转到 docs
open(os.path.join(OUT, "index.html"), "w", encoding="utf-8").write(
    '<!DOCTYPE html><html><head><meta charset="utf-8"><meta http-equiv="refresh" content="0;url=/docs/index.html"></head><body><a href="/docs/index.html">逸码文档</a></body></html>'
)

# 生成 .nojekyll
open(os.path.join(OUT, ".nojekyll"), "w").write("")

print("生成页面数:", len(pages))
print("目标文件存在:", os.path.exists(os.path.join(OUT, "docs", "help", "index.html")))
