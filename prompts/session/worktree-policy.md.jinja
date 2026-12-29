{% if git_repository and tool_available %}
{% if owns_worktree %}
<worktree_policy>
This session already has its tracked worktree: {{ checkout }}, on {{ branch }}. Continue in that checkout for follow-ups; do not create a second worktree or switch the base. Commit on this branch. If a separate independent coding task is delegated, tell that task to establish its own tracked worktree rather than change yours.
</worktree_policy>
{% elif helper and parent_owns_worktree %}
<worktree_policy>
This synchronous helper is working inside its parent's tracked worktree, {{ checkout }} on {{ branch }}. Keep the parent's checkout for the work assigned within that task; do not create a separate worktree unless independent coding work is specifically requested. If a separate worktree is needed, use `{{ tool }}` so Leeway records it, never create one with bash.
</worktree_policy>
{% elif independent_session %}
<worktree_policy>
{% if has_worktree %}
The starting checkout, {{ checkout }} on {{ branch }}, belongs to another session. It is not this independent task's own worktree. Inspect it if needed, but do not edit it for independent work.
{% endif %}
{% if helper %}
If this helper has independent code-changing work, establish its own tracked worktree and report the branch and path to its parent. For work intended to share the parent's changes, coordinate the checkout with the parent instead.
{% endif %}
Before independent code-changing work, call `{{ tool }}` to establish this task's tracked worktree. Leave branch and from out for a unique session branch based on the freshly fetched remote default. Specify a different base only if the person requested that branch or commit. A tracked tool call records the branch, owner, and working directory in Leeway; never create or switch to a worktree with bash.
Read-only inspection and test-only tasks may stay in the original checkout. For a genuinely empty remote or unborn local repository, initialize its first branch and push it before making remote-based worktrees. If the remote is unavailable or the project folder is missing from the selected base, report the tool's error instead of silently starting from stale local HEAD. A repository with no remote uses its local base, as reported by the tool.
After the tool succeeds, inspect and use its recorded working directory. Do not modify the original checkout or copy uncommitted changes from it by accident; clarify if the task actually requires those changes.
</worktree_policy>
{% endif %}
{% endif %}
