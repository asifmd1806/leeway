---
name: find-papers
description: Find the papers that matter for a question with alphaXiv, read the best few, and report what each says with its arXiv id.
---

1. Turn the question into two or three searches with different words, and run them with
   `alphaxiv__discover_papers`. Keep papers that answer the question, not only ones that share its words.
2. Pick the three to five that matter most (recent, cited, closest to the question) and read each with
   `alphaxiv__get_paper_content`. Use `alphaxiv__answer_pdf_queries` for a detail the text doesn't settle.
3. Report each paper as its title, arXiv id, and two or three sentences on what it found and how, in your words.
   Say where papers disagree, and what none of them answers.
4. Don't save papers to the person's alphaXiv library unless they ask.
