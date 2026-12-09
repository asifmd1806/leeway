#!/usr/bin/env python3
"""The protein workbench's tools and panels, in one file using only Python's standard library.

Tools (the model's arguments arrive as JSON on stdin):
  fold      predict a structure from a sequence with ESMFold (the public ESM Atlas service)
  fetch     download a structure: an experimental one from the RCSB PDB, or an AlphaFold DB model for a UniProt entry
  info      look a protein up in UniProt: name, organism, length, sequence
  analyze   read a structure file here: chains, residues, confidence, low-confidence stretches, size

Panels (print JSON for the app's right-hand panel):
  panel-structures   the newest structures, alpha carbons only, for the structure view
  panel-jobs         every job this session ran, newest first, for the list view

Structures are written to `structures/` in the working folder. Jobs are kept in the session's folder
($LEEWAY_SESSION/workbench/protein/jobs.json), so the panel shows this session's work. The services' addresses can be
changed with LEEWAY_ESMFOLD_URL, LEEWAY_RCSB_URL, LEEWAY_AFDB_URL and LEEWAY_UNIPROT_URL (tests use local ones).
"""

import json
import math
import os
import re
import sys
import time
import urllib.error
import urllib.request

ESMFOLD = os.environ.get("LEEWAY_ESMFOLD_URL", "https://api.esmatlas.com/foldSequence/v1/pdb/")
RCSB = os.environ.get("LEEWAY_RCSB_URL", "https://files.rcsb.org/download/")
AFDB = os.environ.get("LEEWAY_AFDB_URL", "https://alphafold.ebi.ac.uk/api/prediction/")
UNIPROT = os.environ.get("LEEWAY_UNIPROT_URL", "https://rest.uniprot.org/uniprotkb/")

AMINO = set("ACDEFGHIKLMNPQRSTVWY")
MAX_FOLD = 400  # the public ESMFold service turns longer sequences away
LOW = 70.0  # below this pLDDT a region is usually not to be trusted
USER_AGENT = "leeway-protein-workbench/0.1"


class Fail(Exception):
    pass


# ---- jobs ---------------------------------------------------------------------------------------------------------


def jobs_path():
    s = os.environ.get("LEEWAY_SESSION")
    return os.path.join(s, "workbench", "protein", "jobs.json") if s else None


def load_jobs():
    p = jobs_path()
    if not p or not os.path.isfile(p):
        return []
    try:
        with open(p, encoding="utf-8") as f:
            return json.load(f).get("jobs", [])
    except (OSError, ValueError):
        return []


def save_jobs(jobs):
    p = jobs_path()
    if not p:
        return
    os.makedirs(os.path.dirname(p), exist_ok=True)
    tmp = f"{p}.{os.getpid()}.tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump({"jobs": jobs[-200:]}, f, indent=1)
    os.replace(tmp, p)


class Job:
    """A job row that is written as running when it starts, so the panel can show it, and finished after."""

    def __init__(self, kind, title):
        self.row = {"id": f"{int(time.time() * 1000)}-{os.getpid()}", "kind": kind, "title": title,
                    "status": "running", "started": time.time()}
        self._write()

    def _write(self):
        jobs = [j for j in load_jobs() if j.get("id") != self.row["id"]]
        jobs.append(self.row)
        save_jobs(jobs)

    def done(self, **fields):
        self.row.update(fields, status="done", finished=time.time())
        self._write()

    def failed(self, error):
        self.row.update(status="failed", error=str(error), finished=time.time())
        self._write()


# ---- network ------------------------------------------------------------------------------------------------------


def http(url, data=None, content_type=None, timeout=180):
    req = urllib.request.Request(url, data=data, headers={"User-Agent": USER_AGENT})
    if content_type:
        req.add_header("Content-Type", content_type)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return r.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as e:
        body = e.read().decode("utf-8", "replace")[:300].strip()
        raise Fail(f"{url} answered {e.code}{': ' + body if body else ''}")
    except (urllib.error.URLError, TimeoutError, OSError) as e:
        raise Fail(f"could not reach {url}: {getattr(e, 'reason', e)}")


# ---- structures ---------------------------------------------------------------------------------------------------


def parse_pdb(text):
    """Alpha carbons from PDB text: (chain, residue number, residue name, x, y, z, b-factor)."""
    out = []
    for line in text.splitlines():
        if line.startswith(("ATOM  ", "HETATM")) and line[12:16].strip() == "CA" and line[17:20].strip() != "HOH":
            if line.startswith("HETATM") and line[17:20].strip() not in ("MSE", "SEP", "TPO", "PTR"):
                continue
            if line[16] not in (" ", "A"):  # keep the first alternate location only
                continue
            try:
                out.append((line[21].strip() or "A", int(line[22:26]), line[17:20].strip(),
                            float(line[30:38]), float(line[38:46]), float(line[46:54]),
                            float(line[60:66]) if line[60:66].strip() else 0.0))
            except ValueError:
                continue
        elif line.startswith("ENDMDL"):
            break  # first model only
    return out


def parse_cif(text):
    """Alpha carbons from mmCIF text (the atom_site loop), as parse_pdb gives them."""
    cols, rows, in_loop = [], [], False
    for line in text.splitlines():
        s = line.strip()
        if s.startswith("_atom_site."):
            cols.append(s.split(".", 1)[1].split()[0])
            in_loop = True
            continue
        if in_loop and cols:
            if not s or s.startswith(("#", "loop_", "_")):
                if rows:
                    break
                continue
            rows.append(s.split())
    if not cols:
        return []
    ix = {c: i for i, c in enumerate(cols)}
    need = ["label_atom_id", "Cartn_x", "Cartn_y", "Cartn_z"]
    if any(n not in ix for n in need):
        return []
    out, model = [], None
    for r in rows:
        if len(r) < len(cols):
            continue
        if "pdbx_PDB_model_num" in ix:
            model = model or r[ix["pdbx_PDB_model_num"]]
            if r[ix["pdbx_PDB_model_num"]] != model:
                break
        if r[ix["label_atom_id"]].strip('"') != "CA":
            continue
        resn = r[ix["label_comp_id"]] if "label_comp_id" in ix else "UNK"
        if resn == "HOH":
            continue
        chain = r[ix.get("auth_asym_id", ix.get("label_asym_id", 0))]
        try:
            seq = int(r[ix.get("auth_seq_id", ix.get("label_seq_id", 0))])
            b = float(r[ix["B_iso_or_equiv"]]) if "B_iso_or_equiv" in ix else 0.0
            out.append((chain, seq, resn, float(r[ix["Cartn_x"]]), float(r[ix["Cartn_y"]]), float(r[ix["Cartn_z"]]), b))
        except ValueError:
            continue
    return out


def read_structure(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        text = f.read()
    return parse_cif(text) if path.lower().endswith((".cif", ".mmcif")) else parse_pdb(text)


def plddt_scale(atoms, confidence):
    """pLDDT is 0-100 in AlphaFold DB files and 0-1 in some ESMFold ones; put both on 0-100."""
    if confidence != "plddt" or not atoms:
        return atoms
    if max(a[6] for a in atoms) <= 1.0:
        return [a[:6] + (round(a[6] * 100, 1),) for a in atoms]
    return atoms


def low_regions(atoms, cutoff=LOW, min_len=3):
    """Stretches of at least `min_len` residues below `cutoff`, as (chain, first, last)."""
    out, run = [], []

    def close():
        if len(run) >= min_len:
            out.append((run[0][0], run[0][1], run[-1][1]))

    for a in atoms:
        if a[6] < cutoff:
            if run and (run[-1][0] != a[0] or a[1] - run[-1][1] > 1):
                close()
                run = []
            run.append(a)
        else:
            close()
            run = []
    close()
    return out


def summary(atoms, confidence):
    if not atoms:
        return {"residues": 0, "chains": []}
    chains = []
    for a in atoms:
        if a[0] not in chains:
            chains.append(a[0])
    n = len(atoms)
    cx, cy, cz = (sum(a[i] for a in atoms) / n for i in (3, 4, 5))
    rg = math.sqrt(sum((a[3] - cx) ** 2 + (a[4] - cy) ** 2 + (a[5] - cz) ** 2 for a in atoms) / n)
    out = {"residues": n, "chains": chains, "radius_of_gyration": round(rg, 1), "confidence": confidence}
    if confidence == "plddt":
        b = [a[6] for a in atoms]
        out["mean_plddt"] = round(sum(b) / n, 1)
        out["share_below_70"] = round(sum(1 for x in b if x < LOW) / n, 3)
        out["low_confidence"] = [f"{c}:{s}-{e}" for c, s, e in low_regions(atoms)]
    return out


def describe(path, s):
    lines = [f"{path}: {s['residues']} residues in chain{'s' if len(s['chains']) != 1 else ''} {', '.join(s['chains']) or '-'}"]
    if "radius_of_gyration" in s:
        lines.append(f"radius of gyration {s['radius_of_gyration']} Å")
    if "mean_plddt" in s:
        lines.append(f"mean pLDDT {s['mean_plddt']} ({round(100 * s['share_below_70'])}% of residues below 70)")
        lines.append("low-confidence stretches: " + (", ".join(s["low_confidence"]) if s["low_confidence"] else "none"))
    return "\n".join(lines)


def meta_path():
    return os.path.join("structures", ".leeway-structures.json")


def remember(path, source, confidence, title):
    """Note where a structure came from, so the panel can label it and know what its B-factors mean."""
    p = meta_path()
    try:
        with open(p, encoding="utf-8") as f:
            m = json.load(f)
    except (OSError, ValueError):
        m = {}
    m[os.path.basename(path)] = {"source": source, "confidence": confidence, "title": title, "at": time.time()}
    with open(p, "w", encoding="utf-8") as f:
        json.dump(m, f, indent=1)


def write_structure(name, text):
    os.makedirs("structures", exist_ok=True)
    safe = re.sub(r"[^A-Za-z0-9_.-]+", "_", name).strip("._") or "structure"
    path = os.path.join("structures", safe)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)
    return path


# ---- tools --------------------------------------------------------------------------------------------------------


def clean_sequence(raw):
    lines = [l for l in str(raw).splitlines() if not l.startswith(">")]
    seq = re.sub(r"[\s\d*]", "", "".join(lines)).upper()
    bad = sorted(set(seq) - AMINO)
    if bad:
        raise Fail(f"the sequence has letters that are not standard amino acids: {''.join(bad)}")
    if len(seq) < 10:
        raise Fail("the sequence is shorter than 10 residues")
    if len(seq) > MAX_FOLD:
        raise Fail(f"the sequence is {len(seq)} residues; the public ESMFold service folds up to {MAX_FOLD}")
    return seq


def tool_fold(args):
    seq = clean_sequence(args.get("sequence", ""))
    name = args.get("name") or f"esmfold-{time.strftime('%Y%m%d-%H%M%S')}"
    job = Job("fold", f"Fold {name} ({len(seq)} aa)")
    try:
        pdb = http(ESMFOLD, data=seq.encode(), content_type="text/plain")
        atoms = plddt_scale(parse_pdb(pdb), "plddt")
        if not atoms:
            raise Fail("ESMFold answered without a structure")
        path = write_structure(name if name.endswith(".pdb") else f"{name}.pdb", pdb)
        remember(path, "ESMFold", "plddt", name)
        s = summary(atoms, "plddt")
        job.done(path=path, residues=s["residues"], mean_plddt=s.get("mean_plddt"))
    except Exception as e:
        job.failed(e)
        raise
    return describe(path, s) + "\nThe structure is in the workbench's Structure panel."


def tool_fetch(args):
    ident = str(args.get("id", "")).strip()
    if re.fullmatch(r"[0-9][A-Za-z0-9]{3}", ident):
        job = Job("fetch", f"Fetch PDB {ident.upper()}")
        try:
            try:
                text, ext = http(f"{RCSB}{ident.upper()}.pdb", timeout=60), "pdb"
            except Fail:
                text, ext = http(f"{RCSB}{ident.upper()}.cif", timeout=60), "cif"
            path = write_structure(f"{ident.upper()}.{ext}", text)
            remember(path, "RCSB PDB", "bfactor", f"PDB {ident.upper()}")
            s = summary(read_structure(path), "bfactor")
            job.done(path=path, residues=s["residues"])
        except Exception as e:
            job.failed(e)
            raise
        return describe(path, s) + "\nAn experimental structure: its B-factors are not confidence scores."
    if re.fullmatch(r"[A-Za-z0-9]{6,10}", ident):
        acc = ident.upper()
        job = Job("fetch", f"Fetch AlphaFold model of {acc}")
        try:
            entries = json.loads(http(f"{AFDB}{acc}", timeout=60))
            if not entries:
                raise Fail(f"AlphaFold DB has no model for {acc}")
            e0 = entries[0]
            url = e0.get("pdbUrl") or e0.get("cifUrl")
            if not url:
                raise Fail(f"AlphaFold DB's entry for {acc} has no file")
            text = http(url, timeout=120)
            path = write_structure(f"AF-{acc}.{'pdb' if url.endswith('.pdb') else 'cif'}", text)
            remember(path, "AlphaFold DB", "plddt", e0.get("uniprotDescription") or acc)
            s = summary(plddt_scale(read_structure(path), "plddt"), "plddt")
            job.done(path=path, residues=s["residues"], mean_plddt=s.get("mean_plddt"))
        except Exception as e:
            job.failed(e)
            raise
        return describe(path, s)
    raise Fail("give a four-character PDB id (such as 1CRN) or a UniProt accession (such as P69905)")


def tool_info(args):
    acc = str(args.get("accession", "")).strip().upper()
    if not re.fullmatch(r"[A-Z0-9]{6,10}", acc):
        raise Fail("give a UniProt accession, such as P69905")
    job = Job("info", f"Look up {acc} in UniProt")
    try:
        d = json.loads(http(f"{UNIPROT}{acc}.json", timeout=60))
        name = (d.get("proteinDescription", {}).get("recommendedName", {}).get("fullName", {}).get("value")
                or next((n.get("fullName", {}).get("value") for n in d.get("proteinDescription", {}).get("submissionNames", [])), None)
                or acc)
        org = d.get("organism", {}).get("scientificName", "?")
        seq = d.get("sequence", {}).get("value", "")
        genes = ", ".join(g.get("geneName", {}).get("value", "") for g in d.get("genes", []) if g.get("geneName"))
        job.done(residues=len(seq))
    except Exception as e:
        job.failed(e)
        raise
    out = [f"{acc}: {name}", f"organism: {org}", f"length: {len(seq)}"]
    if genes:
        out.append(f"genes: {genes}")
    out.append(f"sequence:\n{seq}")
    return "\n".join(out)


def tool_analyze(args):
    path = str(args.get("path", "")).strip()
    if not path or not os.path.isfile(path):
        raise Fail(f"no structure file at {path!r}")
    meta = structure_meta().get(os.path.basename(path), {})
    confidence = args.get("confidence") or meta.get("confidence") or "bfactor"
    atoms = plddt_scale(read_structure(path), confidence)
    if not atoms:
        raise Fail(f"{path} has no protein alpha carbons")
    return describe(path, summary(atoms, confidence))


# ---- panels -------------------------------------------------------------------------------------------------------


def structure_meta():
    try:
        with open(meta_path(), encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError):
        return {}


def panel_structures():
    meta = structure_meta()
    files = []
    if os.path.isdir("structures"):
        for n in os.listdir("structures"):
            if n.lower().endswith((".pdb", ".cif", ".mmcif")):
                p = os.path.join("structures", n)
                files.append((os.path.getmtime(p), p, n))
    files.sort(reverse=True)
    out = []
    for _, p, n in files[:12]:
        m = meta.get(n, {})
        confidence = m.get("confidence") or ("plddt" if n.startswith(("AF-", "esmfold")) else "bfactor")
        try:
            atoms = plddt_scale(read_structure(p), confidence)
        except OSError:
            continue
        if not atoms:
            continue
        s = summary(atoms, confidence)
        out.append({"name": n, "path": os.path.abspath(p), "title": m.get("title") or n, "source": m.get("source") or "file",
                    "confidence": confidence, "summary": s,
                    "atoms": [[a[0], a[1], a[2], round(a[3], 2), round(a[4], 2), round(a[5], 2), round(a[6], 1)] for a in atoms]})
    return {"structures": out,
            "empty": "No structures yet. Ask me to fold a sequence or fetch a PDB id or UniProt entry, or put .pdb or .cif files in structures/."}


def ago(t):
    d = max(0, time.time() - t)
    if d < 60:
        return "just now"
    if d < 3600:
        return f"{int(d // 60)} min ago"
    if d < 86400:
        return f"{int(d // 3600)} h ago"
    return time.strftime("%b %d", time.localtime(t))


def panel_jobs():
    items = []
    for j in reversed(load_jobs()):
        bits = [ago(j.get("started", 0))]
        if j.get("finished") and j.get("started"):
            bits.append(f"{j['finished'] - j['started']:.1f} s")
        if j.get("residues"):
            bits.append(f"{j['residues']} residues")
        if j.get("mean_plddt") is not None:
            bits.append(f"pLDDT {j['mean_plddt']}")
        item = {"title": j.get("title", j.get("kind", "job")), "detail": " · ".join(bits),
                "status": {"done": "ok", "failed": "fail"}.get(j.get("status"), "running"), "badge": j.get("kind")}
        if j.get("error"):
            item["body"] = j["error"]
        if j.get("path"):
            item["path"] = os.path.abspath(j["path"])
        items.append(item)
    return {"items": items, "empty": "Folds, downloads and look-ups this session runs show here."}


TOOLS = {"fold": tool_fold, "fetch": tool_fetch, "info": tool_info, "analyze": tool_analyze}
PANELS = {"panel-structures": panel_structures, "panel-jobs": panel_jobs}


def main():
    what = sys.argv[1] if len(sys.argv) > 1 else ""
    if what in PANELS:
        json.dump(PANELS[what](), sys.stdout)
        return 0
    if what not in TOOLS:
        print(f"usage: protein.py {'|'.join(list(TOOLS) + list(PANELS))}", file=sys.stderr)
        return 2
    raw = sys.stdin.read() if not sys.stdin.isatty() else ""
    try:
        args = json.loads(raw or os.environ.get("LEEWAY_TOOL_ARGS") or "{}")
    except ValueError:
        args = {}
    try:
        print(TOOLS[what](args if isinstance(args, dict) else {}))
        return 0
    except Fail as e:
        print(e)
        return 1


if __name__ == "__main__":
    sys.exit(main())
