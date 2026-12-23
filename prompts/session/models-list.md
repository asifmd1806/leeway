{{ rule }}
{% if default is not none %}
default: {{ default }}{% if effort %}, effort {{ effort }}{% endif +%}
{% endif %}
model | effort | context | cost | speed
{% for m in models %}
{{ m.id }} | {{ m.efforts }} | {{ m.context }} | {{ m.cost }} | {{ m.speed }}
{% endfor %}
