"""Score OCR output (JSON lines from ocr-spike) against truth.json.

Usage: python3 -I score.py truth.json results/<engine>.jsonl [...]

Recall = share of ground-truth caption words found in the OCR text (multiset, case- and
punctuation-insensitive). "Search recall" counts only words of 4+ letters, which is what
people type into a search box. Extra words (e.g. text baked into the template) aren't
penalised: they don't hurt search.
"""
import collections, json, re, statistics, sys


def words(s):
    s = s.lower().replace("’", "'").replace("‘", "'")
    return [w.strip("'") for w in re.findall(r"[a-z0-9']+", s) if w.strip("'")]


def recall(truth, found, min_len=1):
    t = [w for w in truth if len(w) >= min_len]
    if not t:
        return None
    have = collections.Counter(found)
    hit = 0
    for w in t:
        if have[w] > 0:
            have[w] -= 1
            hit += 1
    return hit / len(t)


truth = {t["file"]: words(" ".join(t["caption"])) for t in json.load(open(sys.argv[1]))}
for path in sys.argv[2:]:
    rows = [json.loads(l) for l in open(path)]
    load = next(r["load_ms"] for r in rows if "load_ms" in r)
    rows = [r for r in rows if "file" in r]
    r_all = [recall(truth[r["file"]], words(r["text"])) for r in rows]
    r_srch = [x for r in rows if (x := recall(truth[r["file"]], words(r["text"]), 4)) is not None]
    ms = [r["ms"] for r in rows]
    print(f"== {path}")
    print(f"  word recall   {statistics.mean(r_all):.0%}   search recall {statistics.mean(r_srch):.0%}")
    print(f"  load {load} ms   per image median {statistics.median(ms):.0f} ms, max {max(ms)} ms, total {sum(ms)/1000:.1f} s")
    for r, a in sorted(zip(rows, r_all), key=lambda x: x[1]):
        if a < 1:
            missing = sorted(set(truth[r["file"]]) - set(words(r["text"])))
            print(f"    {a:4.0%} {r['file']}: missing {' '.join(missing)}")

# Substring search (as with SQLite FTS5's `trigram` tokenizer): a 4+ letter caption word
# counts as found if it appears anywhere in the OCR text, even glued to its neighbours.
print("== substring search recall (FTS5 trigram)")
for path in sys.argv[2:]:
    rows = [json.loads(l) for l in open(path) if '"file"' in l]
    per = []
    for r in rows:
        text = " ".join(words(r["text"]))
        t = [w for w in truth[r["file"]] if len(w) >= 4]
        if t:
            per.append(sum(w in text or w in text.replace(" ", "") for w in t) / len(t))
    print(f"  {path}: {statistics.mean(per):.0%}")
