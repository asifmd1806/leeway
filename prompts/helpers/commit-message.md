Write a git commit message for the staged changes below. First line: what the change does, in the imperative, under 72 characters, without a trailing full stop. Then, only when the change needs it, a blank line and a short body on why, wrapped at 72 characters. Follow the style of the repository's recent subjects. Reply with the message only: no quotes, no code fences, no preamble.

<recent_subjects>
{% for s in subjects %}
{{ s }}
{% else %}
(none yet)
{% endfor %}
</recent_subjects>

<staged>
{{ staged }}
</staged>
