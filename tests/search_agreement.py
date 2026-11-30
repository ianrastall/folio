"""Checks that the reader page counts search matches in every section of a
book exactly as the core does.

usage: python -I tests/search_agreement.py <book> <query> [--case] [--word]

Needs the release CLI (cargo build --release -p folio-cli) and Microsoft Edge.

The core's counts come from `folio search`. Each section is written out with
`folio resource` and parsed in headless Edge as the reader page would parse
it (XHTML as XML, falling back to HTML), then counted with the search code
taken verbatim from reader.js.
"""
import base64
import json
import os
import re
import subprocess
import sys
import tempfile

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
READER = os.path.join(REPO, "src", "Folio.App", "Assets", "reader", "reader.js")


def find_cli():
    meta = subprocess.run(["cargo", "metadata", "--no-deps", "--format-version", "1"], cwd=REPO,
                          capture_output=True, text=True, encoding="utf-8").stdout
    target = json.loads(meta)["target_directory"]
    for sub in (os.path.join("x86_64-pc-windows-msvc", "release"), "release"):
        path = os.path.join(target, sub, "folio.exe")
        if os.path.exists(path):
            return path
    sys.exit("Build the CLI first: cargo build --release -p folio-cli")


def find_edge():
    for base in (os.environ.get("ProgramFiles(x86)", ""), os.environ.get("ProgramFiles", "")):
        path = os.path.join(base, "Microsoft", "Edge", "Application", "msedge.exe")
        if os.path.exists(path):
            return path
    sys.exit("Microsoft Edge was not found.")


CLI = find_cli()
EDGE = find_edge()

book, query = sys.argv[1], sys.argv[2]
match_case, whole_word = "--case" in sys.argv, "--word" in sys.argv
args = [CLI, "search", book, query] + (["--match-case"] if match_case else []) + (["--whole-word"] if whole_word else [])
out = subprocess.run(args, capture_output=True, text=True, encoding="utf-8").stdout
sections = [(m.group(2), int(m.group(3))) for m in re.finditer(r"^section (\d+) (.*): (\d+)$", out, re.M)]

work = tempfile.mkdtemp(prefix="folio-search-agreement-")
items = []
for i, (path, expected) in enumerate(sections):
    target = os.path.join(work, f"{i:04}.bin")
    info = subprocess.run([CLI, "resource", book, path, target], capture_output=True, text=True, encoding="utf-8").stdout
    media = re.search(r"\((.*?), \d+ bytes\)", info)
    data = open(target, "rb").read()
    items.append({"path": path, "media": media.group(1) if media else "", "expected": expected,
                  "data": base64.b64encode(data).decode()})

js = open(READER, encoding="utf-8").read()
block = js[js.index("// ---------------------------------------------------------------- search"):
           js.index("// ---------------------------------------------------------------- input")]
harness = """<!DOCTYPE html><html><body><pre id="out">running</pre><script>
const count = new Function(%s + "; return (doc, q, mc, ww) => { const needle = normalize(q); search = needle.length ? { needle, matchCase: mc, wholeWord: ww } : null; return findAll(doc).length; };")();
const items = %s;
const results = [];
for (const item of items) {
  const bytes = Uint8Array.from(atob(item.data), (c) => c.charCodeAt(0));
  const head = new TextDecoder('latin1').decode(bytes.slice(0, 4096)).toLowerCase();
  let charset = (item.media.match(/charset=([\\w-]+)/i) || [])[1]
    || (head.match(/<\\?xml[^>]*encoding=["']([\\w-]+)/) || [])[1]
    || (head.match(/charset=["']?([\\w-]+)/) || [])[1] || 'utf-8';
  let decoder;
  try { decoder = new TextDecoder(charset); } catch { decoder = new TextDecoder('utf-8'); }
  const text = decoder.decode(bytes);
  const xml = /xhtml|xml/.test(item.media);
  let doc = new DOMParser().parseFromString(text, xml ? 'application/xhtml+xml' : 'text/html');
  if (xml && doc.getElementsByTagName('parsererror').length > 0) doc = new DOMParser().parseFromString(text, 'text/html');
  results.push({ path: item.path, expected: item.expected, page: count(doc, %s, %s, %s) });
}
document.getElementById('out').textContent = JSON.stringify(results);
</script></body></html>""" % (json.dumps(block), json.dumps(items), json.dumps(query), json.dumps(match_case), json.dumps(whole_word))
page = os.path.join(work, "harness.html")
open(page, "w", encoding="utf-8").write(harness)
dom = subprocess.run([EDGE, "--headless=new", "--disable-gpu", "--no-first-run", f"--user-data-dir={work}\\profile",
                      "--virtual-time-budget=60000", "--dump-dom", "file:///" + page.replace("\\", "/")],
                     capture_output=True, text=True, encoding="utf-8", timeout=600).stdout
found = re.search(r'<pre id="out">(.*?)</pre>', dom, re.S)
if not found or found.group(1) == "running":
    print("the harness did not finish:", dom[-500:])
    sys.exit(1)
results = json.loads(found.group(1).replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", '"'))
bad = [r for r in results if r["expected"] != r["page"]]
total = sum(r["expected"] for r in results)
print(f"{os.path.basename(book)}: {len(results)} sections, {total} matches for {query!r}; {len(bad)} sections differ")
for r in bad[:15]:
    print(f"  {r['path']}: core {r['expected']}, page {r['page']}")
