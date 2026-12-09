"""Tests for the protein workbench's tools, against local stand-ins for the public services.

Run with `python3 -m unittest discover workbenches/tests` from the repository (the Rust tests run it too).
"""

import http.server
import json
import math
import os
import subprocess
import sys
import tempfile
import threading
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = os.path.join(HERE, "..", "protein", "tools", "protein.py")


def pdb(n=30, chain="A", plddt=lambda i: 90.0, scale=1.0):
    """A helix-ish chain of `n` alpha carbons with the given B-factors."""
    lines = []
    for i in range(1, n + 1):
        x, y, z = 2.3 * math.cos(i * 1.75), 2.3 * math.sin(i * 1.75), 1.5 * i
        b = plddt(i) * scale
        lines.append(f"ATOM  {i:5d}  CA  ALA {chain}{i:4d}    {x:8.3f}{y:8.3f}{z:8.3f}  1.00{b:6.2f}           C")
    return "\n".join(lines + ["END"]) + "\n"


CIF = """data_test
loop_
_atom_site.group_PDB
_atom_site.id
_atom_site.label_atom_id
_atom_site.label_comp_id
_atom_site.label_asym_id
_atom_site.label_seq_id
_atom_site.Cartn_x
_atom_site.Cartn_y
_atom_site.Cartn_z
_atom_site.B_iso_or_equiv
_atom_site.auth_seq_id
_atom_site.auth_asym_id
_atom_site.pdbx_PDB_model_num
ATOM 1 N GLY A 1 0.0 0.0 0.0 10.0 1 A 1
ATOM 2 CA GLY A 1 1.0 0.0 0.0 11.0 1 A 1
ATOM 3 CA ALA A 2 4.8 0.0 0.0 12.0 2 A 1
ATOM 4 CA SER A 3 8.6 0.0 0.0 13.0 3 A 1
ATOM 5 CA SER A 3 9.6 0.0 0.0 13.0 3 A 2
#
"""


class Services(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, code, body, ctype="text/plain"):
        data = body.encode()
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        seq = self.rfile.read(int(self.headers["Content-Length"])).decode()
        # ESMFold gives pLDDT on a 0-1 scale; the tail is unsure.
        self.send(200, pdb(len(seq), plddt=lambda i: 0.9 if i <= len(seq) - 6 else 0.4))

    def do_GET(self):
        p = self.path
        if p == "/rcsb/1ABC.pdb":
            return self.send(200, pdb(12, chain="B", plddt=lambda i: 25.0))
        if p == "/rcsb/9XYZ.pdb":
            return self.send(404, "not found")
        if p == "/rcsb/9XYZ.cif":
            return self.send(200, CIF)
        if p == "/afdb/P12345":
            return self.send(200, json.dumps([{"pdbUrl": f"http://{self.headers['Host']}/files/AF-P12345.pdb",
                                               "uniprotDescription": "Test protein"}]), "application/json")
        if p == "/afdb/Q00000":
            return self.send(200, "[]", "application/json")
        if p == "/files/AF-P12345.pdb":
            return self.send(200, pdb(40, plddt=lambda i: 95.0 if i < 30 else 50.0))
        if p == "/uniprot/P69905.json":
            return self.send(200, json.dumps({
                "proteinDescription": {"recommendedName": {"fullName": {"value": "Hemoglobin subunit alpha"}}},
                "organism": {"scientificName": "Homo sapiens"},
                "genes": [{"geneName": {"value": "HBA1"}}],
                "sequence": {"value": "MVLSPADKTNVKAAWGKVGAHAGEYGAEALERMFLSFPTTKTYFPHF"}}), "application/json")
        self.send(500, "unexpected " + p)


class ProteinTools(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Services)
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()
        cls.base = f"http://127.0.0.1:{cls.server.server_address[1]}"

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.work = os.path.join(self.tmp.name, "work")
        self.session = os.path.join(self.tmp.name, "session")
        os.makedirs(self.work)
        os.makedirs(self.session)

    def tearDown(self):
        self.tmp.cleanup()

    def run_tool(self, what, args=None):
        env = dict(os.environ, LEEWAY_SESSION=self.session, LEEWAY_ESMFOLD_URL=f"{self.base}/fold",
                   LEEWAY_RCSB_URL=f"{self.base}/rcsb/", LEEWAY_AFDB_URL=f"{self.base}/afdb/",
                   LEEWAY_UNIPROT_URL=f"{self.base}/uniprot/", NO_PROXY="127.0.0.1,localhost",
                   no_proxy="127.0.0.1,localhost")
        r = subprocess.run([sys.executable, TOOL, what], input=json.dumps(args or {}), capture_output=True,
                           text=True, cwd=self.work, env=env, timeout=60)
        return r.returncode, r.stdout.strip()

    def panel(self, what):
        code, out = self.run_tool(what)
        self.assertEqual(code, 0, out)
        return json.loads(out)

    def test_fold_writes_the_structure_and_a_job(self):
        code, out = self.run_tool("fold", {"sequence": ">x\nMKTAYIAKQR QISFVKSHFS\nRQLEERLGLI", "name": "demo"})
        self.assertEqual(code, 0, out)
        self.assertIn("structures/demo.pdb: 30 residues", out)
        self.assertIn("low-confidence stretches: A:25-30", out)
        self.assertTrue(os.path.isfile(os.path.join(self.work, "structures", "demo.pdb")))
        jobs = self.panel("panel-jobs")["items"]
        self.assertEqual(len(jobs), 1)
        self.assertEqual((jobs[0]["status"], jobs[0]["badge"]), ("ok", "fold"))
        self.assertIn("30 residues", jobs[0]["detail"])
        s = self.panel("panel-structures")["structures"][0]
        self.assertEqual((s["name"], s["source"], s["confidence"]), ("demo.pdb", "ESMFold", "plddt"))
        self.assertEqual(len(s["atoms"]), 30)
        self.assertEqual(s["atoms"][0][6], 90.0)  # 0-1 put on 0-100

    def test_bad_sequences_are_refused_without_a_call(self):
        self.assertEqual(self.run_tool("fold", {"sequence": "MKTAYXJ1"})[0], 1)
        code, out = self.run_tool("fold", {"sequence": "MKT"})
        self.assertIn("shorter than 10", out)
        code, out = self.run_tool("fold", {"sequence": "A" * 401})
        self.assertIn("up to 400", out)
        self.assertEqual(self.panel("panel-jobs")["items"], [])

    def test_fetch_pdb_and_cif_and_alphafold(self):
        code, out = self.run_tool("fetch", {"id": "1abc"})
        self.assertEqual(code, 0, out)
        self.assertIn("12 residues in chain B", out)
        self.assertIn("not confidence scores", out)
        code, out = self.run_tool("fetch", {"id": "9xyz"})
        self.assertEqual(code, 0, out)
        self.assertIn("structures/9XYZ.cif: 3 residues", out)
        code, out = self.run_tool("fetch", {"id": "P12345"})
        self.assertEqual(code, 0, out)
        self.assertIn("mean pLDDT", out)
        self.assertIn("A:30-40", out)
        code, out = self.run_tool("fetch", {"id": "Q00000"})
        self.assertEqual(code, 1)
        self.assertIn("no model", out)
        names = [s["name"] for s in self.panel("panel-structures")["structures"]]
        self.assertEqual(sorted(names), ["1ABC.pdb", "9XYZ.cif", "AF-P12345.pdb"])
        jobs = self.panel("panel-jobs")["items"]
        self.assertEqual([j["status"] for j in jobs], ["fail", "ok", "ok", "ok"])
        self.assertIn("no model", jobs[0]["body"])

    def test_info_and_analyze(self):
        code, out = self.run_tool("info", {"accession": "p69905"})
        self.assertEqual(code, 0, out)
        self.assertIn("Hemoglobin subunit alpha", out)
        self.assertIn("genes: HBA1", out)
        with open(os.path.join(self.work, "mine.pdb"), "w") as f:
            f.write(pdb(10))
        code, out = self.run_tool("analyze", {"path": "mine.pdb", "confidence": "plddt"})
        self.assertEqual(code, 0, out)
        self.assertIn("mean pLDDT 90.0", out)
        self.assertEqual(self.run_tool("analyze", {"path": "missing.pdb"})[0], 1)

    def test_unreachable_service_is_a_failed_job(self):
        env_base, self.base = self.base, "http://127.0.0.1:9"
        try:
            code, out = self.run_tool("fetch", {"id": "1CRN"})
        finally:
            self.base = env_base
        self.assertEqual(code, 1)
        self.assertIn("could not reach", out)
        self.assertEqual(self.panel("panel-jobs")["items"][0]["status"], "fail")

    def test_panels_with_nothing(self):
        self.assertEqual(self.panel("panel-structures")["structures"], [])
        self.assertIn("empty", self.panel("panel-jobs"))


if __name__ == "__main__":
    unittest.main()
