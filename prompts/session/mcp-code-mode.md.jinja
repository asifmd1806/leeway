MCP code mode: call the tools of these MCP servers from bash with the `mcp` command, or over HTTP from a script. When a task takes several calls, write one script that makes them and filters or joins the results: only what it prints comes back to you.
{% for s in servers %}
- {{ s.name }} ({{ s.tools }} tool{% if s.tools != 1 %}s{% endif %}{% if s.direct %}, also offered as tools{% endif %}){% if s.instructions %}: {{ s.instructions }}{% endif +%}
{% endfor %}
  mcp tools [SERVER]               tool names and one-line descriptions
  mcp search WORDS                 the tools that fit a task, with a match score
  mcp schema SERVER TOOL           a tool's description and input schema
  mcp call SERVER TOOL ['JSON'|-]  call it with a JSON object of arguments (- reads stdin); prints the text result, exit status 1 when the tool reports an error; --json prints the whole result
  From a program: POST $LEEWAY_MCP_URL/v1/call?server=SERVER&tool=TOOL with header "Authorization: Bearer $LEEWAY_MCP_TOKEN" and the arguments as the JSON body; the answer is {"isError", "text", "content", "structuredContent"}.
