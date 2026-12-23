"""Records what Twig on PHP does as regression vectors (format: tests/vectors/fuzz/README.md; needs Docker).

    python -I research/php-oracle/tools/record-vectors.py <batch.json> --out <vectors.json> [--description TEXT]
        Runs a batch of oracle cases (the protocol is at the top of runner.php; `"env": "plain"`) and writes one vector
        per case.
    python -I research/php-oracle/tools/record-vectors.py --refresh <vectors.json> [--id ID ...]
        Runs the cases of a vector file again (all of them, or the ones named) and replaces their results.

The tests that replay the file say which vectors twig-rs does not match. Fix them, or mark a vector by hand with
`"known_mismatch": {"reason": "..."}` until they are fixed.

Numbers keep the spelling they have in the file (`-0`, `1e400`, `1.0`): PHP tells them apart.
"""

import argparse
import json
import os
import re
import subprocess
import sys

IMAGE = os.environ.get("TWIG_ORACLE_IMAGE", "twig-oracle:3.31.1")
# what every recorded case is run with, unless it says otherwise
DEFAULTS = {"memory_limit": "512M", "time_limit": 30, "clock": True}
MARK = "\ue000"


def number(text):
    return MARK + text + MARK


def loads(text):
    return json.loads(text, parse_int=number, parse_float=number, parse_constant=number)


def dumps(value):
    text = json.dumps(value, ensure_ascii=False, separators=(",", ":"))
    return re.sub(f'"{MARK}([^{MARK}]*){MARK}"', r"\1", text)


def request(case):
    case = dict(case)
    if "data_php" in case:
        case.setdefault("typed_data", True)
    for key, value in DEFAULTS.items():
        case.setdefault(key, value)
    return case


def run(cases, isolation):
    batch = dumps({"cases": cases, "isolation": isolation}).encode()
    command = ["docker", "run", "--rm", "-i", IMAGE, "php", "runner.php"]
    results = loads(subprocess.run(command, input=batch, stdout=subprocess.PIPE, check=True).stdout.decode())
    if len(results) != len(cases):
        sys.exit(f"{len(results)} results for {len(cases)} cases")
    return results


def save(path, description, vectors):
    lines = ["{", f'  "description": {dumps(description)},', '  "vectors": [']
    for i, vector in enumerate(vectors):
        fields = ",\n".join(f"      {dumps(k)}: {dumps(v)}" for k, v in vector.items())
        lines.append("    {\n" + fields + "\n    }" + ("," if i + 1 < len(vectors) else ""))
    lines += ["  ]", "}", ""]
    with open(path, "w", encoding="utf-8", newline="\n") as file:
        file.write("\n".join(lines))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("file")
    parser.add_argument("--out")
    parser.add_argument("--description")
    parser.add_argument("--refresh", action="store_true")
    parser.add_argument("--id", action="append")
    args = parser.parse_args()
    with open(args.file, encoding="utf-8") as file:
        content = loads(file.read())

    if args.refresh:
        vectors = content["vectors"]
        chosen = [v for v in vectors if not args.id or v["id"] in args.id]
        if missing := set(args.id or []) - {v["id"] for v in chosen}:
            sys.exit(f"no vector {', '.join(sorted(missing))}")
        # each case in a PHP process of its own, as a file recorded on its own would have run it
        for vector, result in zip(chosen, run([v["case"] for v in chosen], "process")):
            vector["oracle"] = result
        save(args.file, content["description"], vectors)
        print(f"{len(chosen)} results replaced in {args.file}")
        return

    if not args.out:
        parser.error("--out is needed")
    batch = content if isinstance(content, dict) else {"cases": content}
    cases = [request(case) for case in batch["cases"]]
    vectors = [
        {"id": case.get("id", f"case-{i}"), "case": case, "oracle": result}
        for i, (case, result) in enumerate(zip(cases, run(cases, batch.get("isolation", "none"))))
    ]
    save(args.out, args.description or f"Recorded from {os.path.basename(args.file)}", vectors)
    print(f"{len(vectors)} vectors written to {args.out}")


main()
