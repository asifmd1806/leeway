Improve the instructions of the {{ agent }} agent from how it did in its recent runs.

Its file: {{ file }}

Runs to read (each folder is a session; read its task.md and transcript.json):
{% for r in runs %}
- {{ r.path }} ({{ r.status }})
{% endfor %}

Find where it went wrong or wasted steps, change the instructions in its file to prevent that, keep what worked, and keep the front matter as it is. Then say what you changed and why, run by run.
