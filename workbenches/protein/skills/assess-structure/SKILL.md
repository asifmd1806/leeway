---
name: assess-structure
description: Judge how far to trust a predicted or experimental protein structure, region by region, before drawing conclusions from it.
---

Use this before you answer a question that rests on a structure's shape: a binding site, a domain boundary, whether a
mutation sits in a structured region, how two models compare.

1. Know what the file is. `protein_analyze` says whether its B-factors are pLDDT (a prediction from ESMFold or
   AlphaFold DB) or temperature factors (an experimental structure). Never read a temperature factor as confidence.
2. For a prediction, read the confidence by region, not on average:
   - pLDDT 90 and above: backbone and most side chains are usually right.
   - 70 to 90: the fold is usually right; loops and side chains less so.
   - 50 to 70: low confidence; treat positions as rough.
   - below 50: usually disordered or wrong. Don't describe a shape there.
   A high mean can hide a low-confidence loop where the question lies, so check the stretches below 70 that
   `protein_analyze` lists against the residues the question is about.
3. ESMFold folds a single sequence without an alignment. It is fast and good on well-studied families, weaker on
   orphan sequences, designed proteins far from nature, and complexes (it predicts one chain). When it matters, compare
   with AlphaFold DB's model (`protein_fetch` with the UniProt accession) or an experimental structure.
4. For an experimental structure, mention how it was solved if the file says so, and that missing residues are
   missing from the model, not absent from the protein.
5. When you report, name the structure file, its source, the residues you relied on and their confidence, so the
   person can check them in the Structure panel.
