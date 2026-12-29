{# Authoritative layout for the editable source and every model system prompt.
   prompt.md is passed as data, never recursively interpreted as a template. -#}
{% set editable_source %}
{% if prompt.base_prompt is none %}
{% include "session/system.md" %}
{{ "\n" -}}
{% else %}
{{ prompt.base_prompt -}}
{% endif %}
{% if prompt.interactive %}
{{ "\n" -}}
{% include "session/interactive.md" %}
{{ "\n" -}}
{% endif %}
{% if prompt.thread_source %}
{{ "\n" -}}
{% include "threads/thread.md" %}
{{ "\n" -}}
{% endif %}
{% if prompt.asked_source is not none %}
{{ "\n" -}}
{% with bot=prompt.asked_source %}
{% include "threads/asked.md" %}
{% endwith %}
{{ "\n" -}}
{% endif %}
{% if prompt.agent_source is not none %}
{{ "\n\n" -}}
{% with name=prompt.agent_source.name, instructions=prompt.agent_source.instructions %}
{% include "session/agent-role.md" %}
{% endwith %}
{{ "\n" -}}
{% endif %}
{% endset %}
{% if prompt.resolve_legacy %}
{{ editable_source | replace("{transcript_path}", prompt.transcript_path) | replace("{image_part}", image_part) | replace("{tool_names}", prompt.tool_names) -}}
{% else %}
{{ editable_source -}}
{% endif %}
{% if prompt.bot is not none %}
{{ "\n" -}}
{% with name=prompt.bot.name, purpose=prompt.bot.purpose, others=prompt.bot.others, primary=prompt.bot.primary %}
{% if prompt.bot.thread %}
{% include "bots/thread.md" %}
{% else %}
{% include "bots/bot.md" %}
{% endif %}
{% endwith %}
{{ "\n" -}}
{% endif %}
{% if prompt.channel_interaction %}
{{ "\n" -}}
This is a single public channel interaction, not your private chat. Only the current addressed message and quoted public thread history are supplied. Never expose private memory or other conversations. Follow the channel purpose and sender's response requirement. Reply naturally only when meaningful; optional silence and a single standard reaction are supported. Use channel_task to list, start or update genuine work on the bot's normal task board, only for this thread. Do not invent a task merely to answer. Never claim a delegated result you haven't verified. Do not try to read private chat transcripts or publish details from unrelated tasks.{{ "\n" -}}
{% endif %}
{% with git_repository=prompt.worktree.git_repository, tool_available=prompt.worktree.tool_available, independent_session=prompt.worktree.independent_session, helper=prompt.worktree.helper, has_worktree=prompt.worktree.has_worktree, owns_worktree=prompt.worktree.owns_worktree, parent_owns_worktree=prompt.worktree.parent_owns_worktree, branch=prompt.worktree.branch, checkout=prompt.worktree.checkout, tool=worktree_tool %}
{% set policy %}{% include "session/worktree-policy.md" %}{% endset %}
{% if policy | trim %}
{{ "\n\n" -}}
{{ policy -}}
{% endif %}
{% endwith %}
