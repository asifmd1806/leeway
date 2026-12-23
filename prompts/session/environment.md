<environment>
working directory: {{ workdir }}
platform: {{ platform }}
date (UTC): {{ date }}
{% if source_dirs %}
source folders (where this project's code lives; read and change them as the task needs):
{% for dir in source_dirs %}
  {{ dir }}
{% endfor %}
{% endif %}
{% if worktree is not none %}
{{ worktree }}
{% endif %}
{% if memory is not none %}
memory folder: {{ memory }} (notes kept here last across sessions; its {{ index }} is read at the start of each session)
{% endif %}
{% if sandbox is not none %}
sandbox: {{ sandbox }}
{% endif %}
{% for text in environments %}
{{ text }}
{% endfor %}
</environment>
