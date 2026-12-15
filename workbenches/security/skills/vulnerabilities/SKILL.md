---
name: vulnerabilities
description: What a vulnerability database entry needs to include, and how to use the database during an assessment; read it before looking up or adding entries.
---

The vulnerability database lists known vulnerabilities and the public exploits that exist for them, by product and
version or by CVE. It is filled from NVD, GitHub's reviewed advisories, CISA's known exploited list and ExploitDB's
index, and from entries people add. Every security project shares it. It holds pointers to public sources, never exploit code or payloads, and it
runs nothing.

Looking things up:

- When you find a product's version on an in-scope target, search for it (`vuln_search`) and read the entries that
  matter (`vuln_get`). Note in the assessment what you looked up and what the database said.
- An entry is what its sources say, not proof the target is vulnerable. A version match is a lead to check within
  the rules of engagement; say how it was confirmed, or why it wasn't.
- No entry means nothing is known to the database, not that the version is safe.
- For a dependency list, import the CycloneDX SBOM (`sbom_import`) and read it with `sbom_get` rather than searching
  each package. A match is on product name and version, so check the package URL before you rely on it. The file's
  own word on a vulnerability (such as not affected) is the vendor's claim; say so where it matters.

An entry (`vuln_add`, `vuln_update`) needs to include:

1. The product, the affected version range, and the fixed version.
2. The vulnerability's identifier: the CVE where there is one, and GitHub's GHSA id where GitHub has one.
3. Its severity.
4. Whether it's known to be exploited.
5. Pointers to any public exploit (ExploitDB id, Metasploit module name) and the advisory links.
6. When it was last checked (a change records this).

Store pointers to public sources only. Never paste exploit code, payloads or step-by-step attack instructions into
an entry.
